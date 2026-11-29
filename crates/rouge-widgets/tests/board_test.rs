use rouge_core::testing::{TestResult, TestUi};
use rouge_core::{Point, Rect, Styled, view};
use rouge_reactive::{Runtime, Signal, signal};
use rouge_webview::testing::FakeEngine;
use rouge_webview::{PageCommand, WebContent, web_page};
use rouge_widgets::testing::component_test;
use rouge_widgets::{Artboard, board};

#[test]
fn artboards_flow_in_a_row_and_pan_zoom_and_fit() -> TestResult {
    let _rt = Runtime::new().enter();
    let (mut ui, engine, _) = stage(&["a", "b", "c"]);
    let a = ui.rect_of(A)?;
    let b = ui.rect_of(B)?;
    let c = ui.rect_of("board-card-c")?;
    assert!(a.origin.y == b.origin.y && b.origin.y == c.origin.y);
    assert!(a.max().x < b.origin.x && b.max().x < c.origin.x);
    for rect in [a, b, c] {
        assert_eq!(rect.intersect(&Rect::new(0.0, 0.0, 800.0, 600.0)), rect);
    }
    let at = a.center();
    let delta = Point::new(-16.0, 8.0);
    ui.scroll_on(A, delta)?;
    assert_eq!(ui.rect_of(A)?.origin, a.origin + delta);
    ui.hover_on(A)?;
    assert!(ui.pinch(2.0));
    let zoomed = ui.rect_of(A)?;
    let drift = zoomed.center() - (at + delta);
    assert!(drift.x.abs() <= 1.0 && drift.y.abs() <= 1.0);
    assert!((zoomed.size.width - 2.0 * a.size.width).abs() <= 1.0);
    ui.click_on("board-fit")?;
    assert_eq!(ui.rect_of(A)?, a);
    assert_eq!(engine.opened(), 3);
    Ok(())
}

#[test]
fn pages_start_noninteractive_and_keep_their_session_when_reordered() -> TestResult {
    let _rt = Runtime::new().enter();
    let (mut ui, engine, items) = stage(&["a", "b"]);
    ui.wait_for_idle()?;
    for index in 0..2 {
        let page = engine.placement(index).ok_or("live on launch")?;
        assert!(page.visible() && !page.interactive);
    }
    ui.click_on(A)?;
    ui.wait_for_idle()?;
    assert!(engine.placement(0).ok_or("first page")?.interactive);
    ui.click_on(B)?;
    ui.wait_for_idle()?;
    let asleep = engine.placement(0).ok_or("inactive page")?;
    assert!(asleep.visible() && !asleep.interactive);
    assert!(engine.placement(1).ok_or("second page")?.interactive);
    ui.hover_on(A)?;
    assert!(ui.pinch(1.25));
    ui.wait_for_idle()?;
    let zoomed = engine.placement(0).ok_or("zoomed page")?;
    assert!(zoomed.page_zoom > asleep.page_zoom);
    assert_eq!(
        zoomed.layout(1.0).ok_or("visible layout")?.unzoomed.width,
        1440.0
    );
    items.update(|cards| cards.swap(0, 1));
    ui.click_on(A)?;
    ui.wait_for_idle()?;
    assert!(engine.placement(0).ok_or("reactivated page")?.interactive);
    assert_eq!(engine.opened(), 2);
    let mut calls = engine.calls(0);
    calls.retain(|call| !matches!(call, PageCommand::Place(_)));
    assert_eq!(calls, [PageCommand::Load(content("a"))]);
    Ok(())
}

#[test]
fn renaming_a_keyed_artboard_relabels_it_in_place() -> TestResult {
    let _rt = Runtime::new().enter();
    let (mut ui, engine, items) = stage(&["a"]);
    items.update(|cards| cards[0].name = "Phone".into());
    ui.wait_for_idle()?;
    assert_eq!(ui.text_of("board-card-a-label").as_deref(), Some("Phone"));
    assert_eq!(engine.opened(), 1);
    Ok(())
}

const A: &str = "board-card-a";
const B: &str = "board-card-b";

fn content(key: &str) -> WebContent {
    WebContent::html(format!("<input value='{key}'>"))
}

fn stage(keys: &'static [&'static str]) -> (TestUi, FakeEngine, Signal<Vec<Artboard>>) {
    let engine = FakeEngine::new();
    let (ui, items) = component_test()
        .size(800.0, 600.0)
        .setup(engine.install())
        .build_with(move || {
            let cards = keys
                .iter()
                .map(|key| Artboard::new(*key, *key, web_page(content(key))))
                .collect();
            let items = signal(cards);
            let board = view! { <board artboards=items size_full test_id="board"/> };
            (board, items)
        });
    (ui, engine, items)
}
