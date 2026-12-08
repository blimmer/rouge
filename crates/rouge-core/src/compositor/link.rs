use super::model::LayerId;
use crate::anchor::Anchor;
use crate::prop::PropFrom;
use crate::scroll::ScrollHandle;
use rouge_render::{Point, Rect, Size};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Link {
    Sticky {
        top: f32,
    },
    Linear {
        factor: f32,
        max: f32,
        horizontal: bool,
    },
    Fixed {
        x: bool,
        y: bool,
    },
    Align {
        x: f32,
        y: f32,
    },
    Offset {
        x: f32,
        y: f32,
        within: Option<Rect>,
    },
}

impl Link {
    pub(crate) fn is_spatial(self) -> bool {
        matches!(self, Link::Align { .. } | Link::Offset { .. })
    }

    pub(crate) fn scrolled(self, scroll: Point, span: Rect, size: Size) -> Point {
        match self {
            Link::Sticky { top } => {
                let lo = span.origin.y - top;
                let hi = lo + (span.size.height - size.height).max(0.0);
                Point::new(0.0, scroll.y.clamp(lo, hi) - lo)
            }
            Link::Linear {
                factor,
                max,
                horizontal,
            } => {
                let along = |offset: f32| (offset * factor).clamp(0.0, max.max(0.0));
                if horizontal {
                    Point::new(along(scroll.x), 0.0)
                } else {
                    Point::new(0.0, along(scroll.y))
                }
            }
            Link::Fixed { x, y } => Point::new(
                if x { scroll.x } else { 0.0 },
                if y { scroll.y } else { 0.0 },
            ),
            Link::Align { .. } | Link::Offset { .. } => Point::ZERO,
        }
    }

    pub(crate) fn origin(self, target: Rect, size: Size) -> Point {
        match self {
            Link::Align { x, y } => Point::new(
                target.origin.x + (target.size.width - size.width) * x,
                target.origin.y + (target.size.height - size.height) * y,
            ),
            Link::Offset { x, y, within } => {
                let origin = target.origin + Point::new(x, y);
                within.map_or(origin, |within| {
                    Point::new(
                        origin.x.clamp(within.origin.x, within.max().x),
                        origin.y.clamp(within.origin.y, within.max().y),
                    )
                })
            }
            Link::Sticky { .. } | Link::Linear { .. } | Link::Fixed { .. } => target.origin,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lead(pub(crate) LayerId, pub(crate) Rect);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Leader {
    Scroll(ScrollHandle),
    Scroller,
    Anchor(Anchor),
    Rect(Rect),
}

impl PropFrom<ScrollHandle> for Leader {
    fn prop_from(handle: ScrollHandle) -> Self {
        Leader::Scroll(handle)
    }
}

impl PropFrom<Anchor> for Leader {
    fn prop_from(anchor: Anchor) -> Self {
        Leader::Anchor(anchor)
    }
}

impl PropFrom<Rect> for Leader {
    fn prop_from(rect: Rect) -> Self {
        Leader::Rect(rect)
    }
}
