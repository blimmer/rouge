use rouge_core::{
    AnyView, Color, Div, Painter, Point, Rect, Styled, TextStyle, View, canvas, overlay,
};
use rouge_reactive::{Signal, signal};

const ACCENT: Color = Color::new(0.96, 0.33, 0.45, 1.0);
const INK: Color = Color::new(1.0, 1.0, 1.0, 1.0);
const EDGE: f32 = 2.0;
const PILL_HEIGHT: f32 = 22.0;
const PILL_INSET: f32 = 8.0;
const GLYPH: f32 = 7.0;

#[derive(Clone, Copy)]
pub(crate) struct Overlay {
    pill: Signal<Option<&'static str>>,
    ring: Signal<Option<Rect>>,
    hidden: Signal<bool>,
}

impl Overlay {
    pub(crate) fn wrap(root: AnyView) -> (AnyView, Overlay) {
        let shown = Overlay {
            pill: signal(None),
            ring: signal(None),
            hidden: signal(false),
        };
        let mark = overlay(move || {
            canvas(move |painter| {
                if !shown.hidden.get() {
                    paint(painter, shown.pill.get(), shown.ring.get());
                }
            })
            .absolute()
            .left(0.0)
            .top(0.0)
            .right(0.0)
            .bottom(0.0)
            .element(|div| Div::pass_through(div).access_hidden(true))
        });
        (vec![root, mark.into_any()].into_any(), shown)
    }

    pub(crate) fn mark(self, pill: Option<&'static str>, ring: Option<Rect>) {
        self.pill.set_if_changed(pill);
        self.ring.set_if_changed(ring);
    }

    pub(crate) fn hide(self, hidden: bool) {
        self.hidden.set_if_changed(hidden);
    }
}

pub(crate) fn around(point: Point) -> Rect {
    Rect::new(point.x - 9.0, point.y - 9.0, 18.0, 18.0)
}

fn paint(painter: &mut Painter, pill: Option<&'static str>, ring: Option<Rect>) {
    if let Some(ring) = ring {
        let outer = ring.inflate(EDGE);
        let (width, height) = (outer.size.width, outer.size.height);
        let (left, top) = (outer.origin.x, outer.origin.y);
        for edge in [
            Rect::new(left, top, width, EDGE),
            Rect::new(left, top + height - EDGE, width, EDGE),
            Rect::new(left, top, EDGE, height),
            Rect::new(left + width - EDGE, top, EDGE, height),
        ] {
            painter.fill_rect(edge, ACCENT);
        }
    }
    if let Some(label) = pill {
        let size = painter.size();
        let width = GLYPH * label.chars().count() as f32 + 2.0 * PILL_INSET;
        let left = size.width - width - PILL_INSET;
        let top = size.height - PILL_HEIGHT - PILL_INSET;
        painter.fill_rect(Rect::new(left, top, width, PILL_HEIGHT), ACCENT);
        let style = TextStyle {
            size: 12.0,
            ..TextStyle::default()
        };
        let origin = Point::new(left + PILL_INSET, top + 3.0);
        painter.text(label, origin, &style, INK);
    }
}
