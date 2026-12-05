use crate::common::builder;
use rouge_core::{Styled, div};
use rouge_widgets::RovingFocus;

#[rouge_core::test]
fn arrow_home_and_end_keys_move_focus_between_items_and_wrap() {
    let (mut ui, focus) = builder().build_with(|| {
        let focus = RovingFocus::new(3);
        let rows = (0..3).map(|index| focus.item(index, div().h(10.0).focusable()));
        (div().size_full().children(rows.collect::<Vec<_>>()), focus)
    });
    ui.advance(0.0);
    let focused =
        |focus: &RovingFocus| (0..focus.len()).find(|index| focus.handle(*index).is_focused());
    assert_eq!(focused(&focus), Some(0), "the first item takes focus");
    ui.press("down");
    assert_eq!(focused(&focus), Some(1));
    ui.press("end");
    assert_eq!(focused(&focus), Some(2));
    ui.press("down");
    assert_eq!(focused(&focus), Some(0), "moving past the end wraps");
    ui.press("up");
    assert_eq!(focused(&focus), Some(2));
    ui.press("home");
    assert_eq!(focused(&focus), Some(0));
}
