use rouge_core::{AnyView, Color, Div, Painter, Rect, Styled, View, canvas, device_scale, overlay};

const EDGE: f32 = 4.0;
const LEVERS: (f32, f32) = (1024.0, 512.0);

pub(crate) fn with_proof_mark(root: AnyView) -> AnyView {
    let mark = overlay(|| {
        let scale = device_scale();
        canvas(move |painter| paint(painter, scale.get()))
            .absolute()
            .left(0.0)
            .top(0.0)
            .right(0.0)
            .bottom(0.0)
            .element(Div::pass_through)
    });
    vec![root, mark.into_any()].into_any()
}

fn paint(painter: &mut Painter, scale: f32) {
    let size = painter.size();
    let pixel = 1.0 / scale;
    let (across, down) = (LEVERS.0 * pixel, LEVERS.1 * pixel);
    let column = |width: f32| {
        let left = size.width - across - (width - pixel) / 2.0;
        Rect::new(left, size.height - 3.0 * EDGE, width, EDGE)
    };
    let row = |height: f32| {
        let top = size.height - down - (height - pixel) / 2.0;
        Rect::new(size.width - 3.0 * EDGE, top, EDGE, height)
    };
    for (span, color) in [(9.0 * pixel, Color::BLACK), (pixel, Color::WHITE)] {
        painter.fill_rect(column(span), color);
        painter.fill_rect(row(span), color);
    }
    for (inset, color) in [(2.0 * EDGE, Color::BLACK), (EDGE, Color::GREEN)] {
        let right = Rect::new(size.width - inset, 0.0, EDGE, size.height);
        let bottom = Rect::new(0.0, size.height - inset, size.width, EDGE);
        painter.fill_rect(right, color);
        painter.fill_rect(bottom, color);
    }
}
