use crate::image::{ImageData, ImageFormat};
use std::mem::take;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AtlasRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub format: ImageFormat,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum AtlasError {
    #[error("a {width}x{height} image is too large for the atlas")]
    TooLarge { width: u32, height: u32 },
    #[error("the {0:?} atlas is full")]
    Full(ImageFormat),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PerFormat<T> {
    alpha: T,
    color: T,
}

impl<T> PerFormat<T> {
    pub(crate) fn get(&self, format: ImageFormat) -> &T {
        match format {
            ImageFormat::Alpha8 => &self.alpha,
            ImageFormat::Rgba8 => &self.color,
        }
    }

    pub(crate) fn get_mut(&mut self, format: ImageFormat) -> &mut T {
        match format {
            ImageFormat::Alpha8 => &mut self.alpha,
            ImageFormat::Rgba8 => &mut self.color,
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        [&self.alpha, &self.color].into_iter()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AtlasWrite {
    pub rect: AtlasRect,
    pub image: ImageData,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AtlasUploads {
    pub cleared: bool,
    pub writes: Vec<AtlasWrite>,
    rows: PerFormat<u32>,
}

impl AtlasUploads {
    pub fn is_empty(&self) -> bool {
        !self.cleared && self.writes.is_empty()
    }

    pub fn size(&self, format: ImageFormat) -> (u32, u32) {
        (Atlas::width(format), *self.rows.get(format))
    }
}

struct Shelf {
    y: u32,
    height: u32,
    cursor: u32,
}

#[derive(Default)]
struct Sheet {
    doublings: u32,
    full: bool,
    shelves: Vec<Shelf>,
}

impl Sheet {
    fn allocate(
        &mut self,
        (width, height): (u32, u32),
        (across, down): (u32, u32),
    ) -> Option<(u32, u32)> {
        let best = self
            .shelves
            .iter_mut()
            .filter(|s| {
                s.height >= height
                    && s.height <= height + height / 4 + 2
                    && s.cursor + width <= across
            })
            .min_by_key(|s| s.height);
        if let Some(shelf) = best {
            let x = shelf.cursor;
            shelf.cursor += width + PADDING;
            return Some((x, shelf.y));
        }
        let y = self.shelves.last().map_or(0, |s| s.y + s.height + PADDING);
        if y + height > down {
            return None;
        }
        self.shelves.push(Shelf {
            y,
            height,
            cursor: width + PADDING,
        });
        Some((0, y))
    }
}

pub struct Atlas {
    sheets: PerFormat<Sheet>,
    unsent: bool,
    cleared: bool,
    writes: Vec<AtlasWrite>,
}

const PADDING: u32 = 1;
const INITIAL_BYTES: u32 = 1 << 20;
const DOUBLINGS: u32 = 4;

impl Default for Atlas {
    fn default() -> Self {
        Self::new()
    }
}

impl Atlas {
    pub const MAX_IMAGE: u32 = 256;
    pub const MAX_BYTES: u64 = 2 * ((INITIAL_BYTES as u64) << DOUBLINGS);

    pub fn new() -> Self {
        Atlas {
            sheets: PerFormat::default(),
            unsent: true,
            cleared: false,
            writes: Vec::new(),
        }
    }

    pub fn width(format: ImageFormat) -> u32 {
        match format {
            ImageFormat::Alpha8 => 2048,
            ImageFormat::Rgba8 => 1024,
        }
    }

    pub fn size(&self, format: ImageFormat) -> (u32, u32) {
        let width = Self::width(format);
        let bytes = INITIAL_BYTES << self.sheets.get(format).doublings;
        (width, bytes / (width * format.bytes_per_pixel()))
    }

    pub fn insert(&mut self, image: &ImageData) -> Result<AtlasRect, AtlasError> {
        let (width, height, format) = (image.width(), image.height(), image.format());
        if width.max(height) > Self::MAX_IMAGE {
            return Err(AtlasError::TooLarge { width, height });
        }
        let (x, y) = loop {
            let size = self.size(format);
            let sheet = self.sheets.get_mut(format);
            if let Some(at) = sheet.allocate((width, height), size) {
                break at;
            }
            if !self.unsent || sheet.doublings == DOUBLINGS {
                sheet.full = true;
                return Err(AtlasError::Full(format));
            }
            sheet.doublings += 1;
        };
        let rect = AtlasRect {
            x,
            y,
            width,
            height,
            format,
        };
        self.writes.push(AtlasWrite {
            rect,
            image: image.clone(),
        });
        Ok(rect)
    }

    pub fn reset(&mut self) {
        for format in [ImageFormat::Alpha8, ImageFormat::Rgba8] {
            let sheet = self.sheets.get_mut(format);
            sheet.doublings = (sheet.doublings + u32::from(sheet.full)).min(DOUBLINGS);
            sheet.full = false;
            sheet.shelves.clear();
        }
        self.writes.clear();
        self.unsent = true;
        self.cleared = true;
    }

    pub fn take_uploads(&mut self) -> AtlasUploads {
        self.unsent = false;
        AtlasUploads {
            cleared: take(&mut self.cleared),
            writes: strips(take(&mut self.writes)),
            rows: PerFormat {
                alpha: self.size(ImageFormat::Alpha8).1,
                color: self.size(ImageFormat::Rgba8).1,
            },
        }
    }
}

fn strips(mut writes: Vec<AtlasWrite>) -> Vec<AtlasWrite> {
    let shelf = |write: &AtlasWrite| (write.rect.format.bytes_per_pixel(), write.rect.y);
    writes.sort_unstable_by_key(|write| (shelf(write), write.rect.x));
    let runs = writes.chunk_by(|a, b| shelf(a) == shelf(b));
    runs.flat_map(|run| match strip(run) {
        Some(strip) => vec![strip],
        None => run.to_vec(),
    })
    .collect()
}

fn strip(run: &[AtlasWrite]) -> Option<AtlasWrite> {
    let [first, .., last] = run else {
        return None;
    };
    let format = first.rect.format;
    let texel = format.bytes_per_pixel() as usize;
    let width = last.rect.x + last.rect.width - first.rect.x;
    let height = run.iter().map(|write| write.rect.height).max()?;
    let mut pixels = vec![0; width as usize * height as usize * texel];
    for AtlasWrite { rect, image } in run {
        let line = rect.width as usize * texel;
        let column = (rect.x - first.rect.x) as usize * texel;
        for (row, texels) in image.pixels().chunks_exact(line).enumerate() {
            let start = row * width as usize * texel + column;
            pixels[start..start + line].copy_from_slice(texels);
        }
    }
    let image = match format {
        ImageFormat::Alpha8 => ImageData::alpha8(width, height, pixels),
        ImageFormat::Rgba8 => ImageData::premultiplied_rgba8(width, height, pixels),
    };
    Some(AtlasWrite {
        rect: AtlasRect {
            width,
            height,
            ..first.rect
        },
        image: image.ok()?,
    })
}
