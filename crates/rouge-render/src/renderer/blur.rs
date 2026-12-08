use super::Attachment;
use super::records::{Mapping, Record, Records, RegionRecord, texel_bounds, texels};
use crate::{Point, Rect};
use std::ops::Range;

pub(super) const MAX_BLUR_LEVELS: u32 = 6;
pub(super) const BLUR_TEXTURE_STEP: u32 = 32;
pub(super) const SCRATCH_PADDING: u32 = 512;

pub fn blur_reach(radius: f32) -> f32 {
    Kernel::new(radius).reach()
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Kernel {
    pub(super) levels: u32,
    pub(super) spread: f32,
}

impl Kernel {
    pub(super) fn new(radius: f32) -> Kernel {
        if radius < 0.05 {
            return Kernel::default();
        }
        let levels = (radius.log2().ceil().max(1.0) as u32).min(MAX_BLUR_LEVELS);
        Kernel {
            levels,
            spread: (radius / (1u32 << levels) as f32).min(1.0),
        }
    }

    pub(super) fn reach(self) -> f32 {
        if self.levels == 0 {
            0.0
        } else {
            (3u32 << self.levels) as f32
        }
    }

    pub(super) fn result_level(self) -> u32 {
        u32::from(self.levels >= 4)
    }

    pub(super) fn shift(self) -> u32 {
        if self.levels == 0 {
            0
        } else {
            self.result_level() + 1
        }
    }

    pub(super) fn state(self) -> (u32, u32) {
        (self.levels, self.spread.to_bits())
    }
}

#[derive(Clone, Copy)]
pub(super) struct Source {
    pub(super) origin: (f32, f32),
    pub(super) dims: (u32, u32),
    pub(super) valid: Rect,
    pub(super) zero_outside: bool,
}

pub(super) struct BlurGeometry {
    pub(super) origin: (f32, f32),
    pub(super) size: (u32, u32),
    pub(super) dims: (u32, u32),
    pub(super) mapping: Mapping,
}

impl BlurGeometry {
    pub(super) fn new(source: &Source, area: Rect, kernel: Kernel) -> Option<BlurGeometry> {
        let step = (1u32 << kernel.levels) as f32;
        let area = area.intersect(&source.valid.inflate(kernel.reach()));
        if area.is_empty() {
            return None;
        }
        let max = area.max();
        let origin = (
            (area.origin.x / step).floor() * step,
            (area.origin.y / step).floor() * step,
        );
        let size = (
            (((max.x - origin.0) / step).ceil() * step) as u32,
            (((max.y - origin.1) / step).ceil() * step) as u32,
        );
        let shift = kernel.shift();
        let used = ((size.0 >> shift).max(1), (size.1 >> shift).max(1));
        let dims = (
            used.0.next_multiple_of(BLUR_TEXTURE_STEP),
            used.1.next_multiple_of(BLUR_TEXTURE_STEP),
        );
        Some(BlurGeometry {
            origin,
            size,
            dims,
            mapping: Mapping::new(origin, size, used, dims),
        })
    }

    pub(super) fn rect(&self) -> Rect {
        Rect::new(
            self.origin.0,
            self.origin.1,
            self.size.0 as f32,
            self.size.1 as f32,
        )
    }

    pub(super) fn passes(
        &self,
        source: &Source,
        kernel: Kernel,
        (from, to): (Attachment, Attachment),
        records: &mut Records,
        scratch: (u32, u32),
        out: &mut Vec<BlurPass>,
    ) -> Range<u32> {
        let start = out.len() as u32;
        let offset = (
            self.origin.0 - source.origin.0,
            self.origin.1 - source.origin.1,
        );
        let valid = source
            .valid
            .translate(Point::new(-source.origin.0, -source.origin.1));
        let mut region = RegionRecord {
            rect: texels(
                offset,
                (self.size.0 as f32, self.size.1 as f32),
                source.dims,
            ),
            bounds: texel_bounds(
                (valid.origin.x, valid.origin.y),
                (valid.size.width, valid.size.height),
                source.dims,
                0.5,
            ),
            options: [
                kernel.spread,
                f32::from(u8::from(source.zero_outside)),
                0.0,
                0.0,
            ],
        };
        if kernel.levels == 0 {
            out.push(BlurPass {
                kind: BlurKind::Copy,
                record: records.push(&region),
                size: self.size,
                source: from,
                destination: to,
                kept: None,
            });
            return start..start + 1;
        }
        let down = (0..kernel.levels).map(|level| (BlurKind::Down, level));
        let up = (kernel.result_level()..kernel.levels - 1)
            .rev()
            .map(|level| (BlurKind::Up, level));
        let count = kernel.levels + (kernel.levels - 1 - kernel.result_level());
        let mut source = from;
        for (index, (kind, level)) in (0..).zip(down.chain(up)) {
            let size = (
                (self.size.0 >> (level + 1)).max(1),
                (self.size.1 >> (level + 1)).max(1),
            );
            let destination = if index + 1 < count {
                Attachment::Scratch(level)
            } else {
                to
            };
            out.push(BlurPass {
                kind,
                record: records.push(&region),
                size,
                source,
                destination,
                kept: None,
            });
            source = destination;
            let used = (size.0 as f32, size.1 as f32);
            let dims = scratch_dims(scratch, level);
            region = RegionRecord {
                rect: texels((0.0, 0.0), used, dims),
                bounds: texel_bounds((0.0, 0.0), used, dims, 0.5),
                options: [kernel.spread, 0.0, 0.0, 0.0],
            };
        }
        start..out.len() as u32
    }
}

pub(super) fn fit(kept: u32, needed: u32, slack: u32) -> u32 {
    if (needed..=needed + 2 * slack).contains(&kept) {
        kept
    } else if kept > 0 && kept < needed {
        needed + slack
    } else {
        needed
    }
}

pub(super) fn scratch_dims(scratch: (u32, u32), level: u32) -> (u32, u32) {
    (
        (scratch.0 >> (level + 1)).max(1),
        (scratch.1 >> (level + 1)).max(1),
    )
}

#[derive(Clone, Copy)]
pub(super) enum BlurKind {
    Copy,
    Down,
    Up,
}

pub(super) struct BlurPass {
    pub(super) kind: BlurKind,
    pub(super) record: Record,
    pub(super) size: (u32, u32),
    pub(super) source: Attachment,
    pub(super) destination: Attachment,
    pub(super) kept: Option<(f32, f32)>,
}
