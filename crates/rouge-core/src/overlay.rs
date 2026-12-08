use crate::animation::{RectFence, SpanFence};
use crate::compositor::Link;
use rouge_render::{Point, Rect, Size};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Placement {
    #[default]
    Below,
    Above,
    Right,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub side: Placement,
    pub offset: Point,
    pub within: Rect,
    pub max_size: Size,
    pub safe: RectFence,
}

impl Placed {
    pub fn origin(&self, target: Rect) -> Point {
        self.link().origin(target, Size::ZERO)
    }

    pub fn link(&self) -> Link {
        Link::Offset {
            x: self.offset.x,
            y: self.offset.y,
            within: Some(self.within),
        }
    }
}

impl Placement {
    pub fn solve(
        self,
        target: Rect,
        measured: Size,
        within: Size,
        gap: f32,
        avoid: &[Rect],
    ) -> Placed {
        let place = |side: Placement, forced| side.place(forced, target, measured, within, gap);
        let preferred = place(self, false);
        let clear = |placed: &Placed| {
            let panel = Rect {
                origin: placed.origin(target),
                size: measured,
            };
            avoid.iter().all(|page| panel.intersect(page).is_empty())
        };
        if clear(&preferred) {
            let panel = preferred.origin(target);
            let safe = avoid.iter().fold(preferred.safe, |safe, page| {
                keep_clear(safe, target.origin, panel, measured, page)
            });
            return Placed { safe, ..preferred };
        }
        let inside = |placed: &Placed| {
            let origin = placed.origin(target);
            origin.x >= 0.0
                && origin.y >= 0.0
                && origin.x + measured.width <= within.width
                && origin.y + measured.height <= within.height
        };
        let sides = [self, self.flip(), self.turn(), self.turn().flip()];
        let mut placed = sides.into_iter().map(|side| place(side, true));
        let stepped = placed.find(|placed| inside(placed) && clear(placed));
        Placed {
            max_size: preferred.max_size,
            safe: RectFence::at(target.origin),
            ..stepped.unwrap_or(preferred)
        }
    }

    fn vertical(self) -> bool {
        matches!(self, Placement::Below | Placement::Above)
    }

    fn after(self) -> bool {
        matches!(self, Placement::Below | Placement::Right)
    }

    fn flip(self) -> Self {
        match self {
            Placement::Below => Placement::Above,
            Placement::Above => Placement::Below,
            Placement::Right => Placement::Left,
            Placement::Left => Placement::Right,
        }
    }

    fn turn(self) -> Self {
        if self.vertical() {
            Placement::Right
        } else {
            Placement::Below
        }
    }

    fn place(self, forced: bool, target: Rect, measured: Size, within: Size, gap: f32) -> Placed {
        let (vertical, first) = (self.vertical(), self.after());
        let (start, _) = axes(vertical, (target.origin.x, target.origin.y));
        let (length, _) = axes(vertical, (target.size.width, target.size.height));
        let (main, cross) = axes(vertical, (measured.width, measured.height));
        let (extent, across) = axes(vertical, (within.width, within.height));
        let before = (start - gap).clamp(0.0, extent);
        let room = extent - (start + length + gap).clamp(0.0, extent);
        let limit = before.max(room).floor();
        let after = if forced {
            first
        } else if first {
            main <= room || room >= before
        } else {
            main > before && room > before
        };
        let (shift, low) = if after {
            (length + gap, 0.0)
        } else {
            (-gap - main, -main)
        };
        let (fits, free) = (main.ceil(), extent - length - gap);
        let span = match (after, first) {
            (true, true) => SpanFence::below(free - fits),
            (true, false) => SpanFence::below((free - fits).min((main + gap).next_down())),
            (false, false) => SpanFence::above(fits + gap),
            (false, true) => SpanFence::above((fits + gap).max((free - main).next_up())),
        };
        let settled = if main < limit && span.contains(start) {
            span
        } else {
            SpanFence::between(start, start)
        };
        let (x, y) = axes(vertical, (shift, 0.0));
        let (left, top) = axes(vertical, (low, 0.0));
        let (width, height) = axes(vertical, (extent, (across - cross).max(0.0)));
        let (max_width, max_height) = axes(vertical, (limit, across.floor()));
        let (safe_x, safe_y) = axes(vertical, (settled, SpanFence::OPEN));
        Placed {
            side: if after == first { self } else { self.flip() },
            offset: Point::new(x, y),
            within: Rect::new(left, top, width, height),
            max_size: Size::new(max_width, max_height),
            safe: RectFence {
                x: safe_x,
                y: safe_y,
            },
        }
    }
}

fn axes<T>(vertical: bool, (a, b): (T, T)) -> (T, T) {
    if vertical { (b, a) } else { (a, b) }
}

fn keep_clear(safe: RectFence, target: Point, panel: Point, size: Size, page: &Rect) -> RectFence {
    let gaps = [
        page.origin.x - (panel.x + size.width),
        panel.x - page.max().x,
        page.origin.y - (panel.y + size.height),
        panel.y - page.max().y,
    ];
    let widest = (0..4).fold(0, |widest, side| {
        if gaps[side] > gaps[widest] {
            side
        } else {
            widest
        }
    });
    let room = gaps[widest].max(0.0);
    let limit = match widest {
        0 => RectFence::horizontal(SpanFence::below(target.x + room)),
        1 => RectFence::horizontal(SpanFence::above(target.x - room)),
        2 => RectFence::vertical(SpanFence::below(target.y + room)),
        _ => RectFence::vertical(SpanFence::above(target.y - room)),
    };
    safe.intersect(limit)
}
