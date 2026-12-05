#![allow(dead_code)]

use rouge_core::testing::{TestResult, TestUi, TestUiBuilder};
use rouge_core::{Color, Div, InputKind, Styled, View, div};
use rouge_widgets::testing::component_test;

pub(crate) fn builder() -> TestUiBuilder {
    TestUiBuilder::default()
        .size(300.0, 200.0)
        .clear(Color::WHITE)
}

pub(crate) fn handheld_test() -> TestUiBuilder {
    component_test().size(390.0, 700.0).input(InputKind::Touch)
}

pub(crate) fn viewport() -> Div {
    desktop().test_id("viewport")
}

pub(crate) fn desktop() -> Div {
    div().size_full().frame().compact_below(0.0)
}

pub(crate) fn on_desktop(root: impl View) -> Div {
    desktop().child(root)
}

pub(crate) fn click_over(ui: &mut TestUi, name: &str) -> TestResult {
    ui.wait_for_idle()?;
    let over = ui.center_of(name)?;
    ui.click_at(over.x, over.y);
    Ok(())
}

pub(crate) fn line_widths(pixels: impl IntoIterator<Item = [u8; 4]>, color: [u8; 4]) -> Vec<usize> {
    let mut widths = Vec::new();
    let mut width = 0;
    for pixel in pixels {
        if pixel.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 2) {
            width += 1;
        } else if width > 0 {
            widths.push(width);
            width = 0;
        }
    }
    widths
}
