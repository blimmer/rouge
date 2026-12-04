use crate::common::counter;
use rouge_core::testing::{TestResult, TestUi};
use rouge_core::{Invalidated, Styled, div, show, text};
use rouge_reactive::{Runtime, TraceKind, signal, untrack};

#[test]
fn an_explanation_links_a_write_to_the_effect_and_the_element_it_patched() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = counter();
    let (clicked, why) = ui.explain(|ui| ui.click_on("add"));
    clicked?;
    let kinds: Vec<TraceKind> = why.reactive.iter().map(|event| event.kind).collect();
    assert_eq!(
        kinds,
        [TraceKind::Wrote, TraceKind::Memo, TraceKind::Effect]
    );
    let (wrote, effect) = (why.reactive[0], why.reactive[2]);
    assert_eq!(effect.cause, Some(wrote.node));
    let patches: Vec<_> = why.patched("#count").collect();
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].origin, Some(effect.node));
    assert_eq!(
        (patches[0].change, patches[0].invalidated),
        ("content", Invalidated::Layout)
    );
    assert_eq!((why.work.layouts, why.work.paints), (1, 1));
    let shown = why.to_string();
    assert!(
        shown.contains("text#count \"Count: 1\": content -> layout"),
        "{shown}"
    );
    assert!(shown.ends_with(&format!("work: {}", why.work)), "{shown}");
    if cfg!(debug_assertions) {
        let wrote = wrote.at.ok_or("the signal has no site")?;
        assert!(wrote.file().ends_with("common/mod.rs"), "{wrote}");
        assert!(shown.starts_with("signal written ("), "{shown}");
    }
    Ok(())
}

#[test]
fn building_views_through_a_patch_reports_how_many_elements_it_made() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = counter();
    ui.click_on("add")?;
    let (clicked, why) = ui.explain(|ui| ui.click_on("add"));
    clicked?;
    let built: Vec<_> = why
        .patches
        .iter()
        .filter(|patch| patch.change == "built views")
        .collect();
    assert_eq!(built.len(), 1);
    assert_eq!(built[0].created, 1);
    assert!(
        why.to_string()
            .contains("built views (+1 elements) -> layout")
    );
    Ok(())
}

#[test]
fn nothing_is_traced_outside_an_explanation() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = counter();
    ui.click_on("add")?;
    let ((), why) = ui.explain(|_| ());
    assert!(why.reactive.is_empty() && why.patches.is_empty());
    assert_eq!(why.to_string(), "work: none");
    Ok(())
}

#[test]
fn reading_a_signal_while_a_view_is_built_is_reported_as_a_stale_read() {
    let _rt = Runtime::new().enter();
    let line = line!() + 4;
    let mut ui = TestUi::new(|| {
        let count = signal(1);
        let tracked = text(move || count.get().to_string());
        let stale = text(count.get().to_string());
        div().child(tracked).child(stale)
    });
    let stale = ui.stale_reads();
    assert_eq!(stale.len(), 1);
    assert_eq!((stale[0].file(), stale[0].line()), (file!(), line));
    assert!(ui.stale_reads().is_empty(), "each read is reported once");
}

#[test]
fn views_built_later_by_control_flow_are_checked_too() {
    let _rt = Runtime::new().enter();
    let open = signal(false);
    let mut ui = TestUi::new(move || {
        let label = signal("late");
        show(move || open.get(), move || text(label.get()))
    });
    assert_eq!(ui.stale_reads().len(), 0);
    let ((), why) = ui.explain(|_| open.set(true));
    assert_eq!(why.stale_reads.len(), 1);
    assert!(why.to_string().contains("stale read ("), "{why}");
}

#[test]
fn untracked_reads_and_reads_in_handlers_are_not_stale() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = TestUi::new(|| {
        let count = signal(1);
        let first = count.get_untracked();
        let second = untrack(|| count.get());
        div()
            .size(20.0)
            .test_id("add")
            .on_click(move |_| count.set(count.get() + first + second))
    });
    ui.click_on("add")?;
    assert_eq!(ui.stale_reads().len(), 0);
    Ok(())
}
