use crate::common::counter;
use rouge_core::access::Role;
use rouge_core::testing::{TestResult, TestUi, TestUiBuilder};
use rouge_core::{Outline, Point, Styled, div, each, scroll, text};
use rouge_reactive::{ReadSignal, Runtime, signal};

#[test]
fn an_outline_lists_roles_names_text_bounds_and_states_without_repeating_a_label() -> TestResult {
    let _rt = Runtime::new().enter();
    let ui = counter();
    assert_eq!(
        ui.outline().to_string(),
        "window 0,0 200x100\n  \
           div#page 0,0 200x100\n    \
             text#count \"Count: 0\" 0,0 200x20\n    \
             button#add \"+ 1\" 0,20 200x30"
    );
    assert_eq!(ui.outline().within("add").nodes.len(), 1);
    let focusable = TestUi::new(|| div().size(10.0).focusable().test_id("field"));
    assert_eq!(
        focusable.outline().find("field").map(ToString::to_string),
        Some("focusable#field 0,0 10x10".to_owned())
    );
    Ok(())
}

#[test]
fn an_outline_narrows_to_a_subtree_a_depth_the_interactive_or_the_visible() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = list(6);
    let outline = ui.outline();
    let ids = |outline: &Outline| outline.test_ids().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(outline.depth(1).nodes.len(), 2);
    assert_eq!(ids(&outline.within("row-1")), ["row-1", "row-1-open"]);
    assert_eq!(outline.within("row-1").nodes[0].depth, 0);
    assert_eq!(outline.interactive().nodes.len(), 6);
    assert!(outline.find("row-5").is_some_and(|row| !row.visible));
    assert!(outline.visible().find("row-5").is_none());
    assert_eq!(outline.within("missing"), Outline::default());
    ui.scroll_on("list", Point::new(0.0, -40.0))?;
    let scrolled = ui.outline();
    assert_eq!(
        scrolled.find("list").and_then(|list| list.scroll),
        Some(Point::new(0.0, 40.0))
    );
    Ok(())
}

#[test]
fn a_diff_reports_only_what_was_added_removed_or_changed() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = counter();
    let before = ui.outline();
    assert_eq!(before.diff(&before).to_string(), "no change");
    ui.click_on("add")?;
    let once = ui.outline();
    assert_eq!(
        before.diff(&once).to_string(),
        "~ text#count \"Count: 1\": label \"Count: 0\" -> \"Count: 1\""
    );
    ui.click_on("add")?;
    let twice = ui.outline();
    assert_eq!(
        once.diff(&twice).to_string(),
        "+ text#lots \"That is a lot.\" 0,50 200x20\n\
         ~ text#count \"Count: 2\": label \"Count: 1\" -> \"Count: 2\""
    );
    assert_eq!(
        twice
            .diff(&once)
            .removed
            .first()
            .and_then(|node| node.test_id.clone()),
        Some("lots".to_owned())
    );
    assert_ne!(once.digest(), twice.digest());
    assert_eq!(twice.digest(), ui.outline().digest());
    Ok(())
}

#[test]
fn nodes_that_move_together_are_reported_as_one_line() -> TestResult {
    let _rt = Runtime::new().enter();
    let (mut ui, top) = TestUiBuilder::default().size(200.0, 400.0).build_with(|| {
        let top = signal(0.0);
        let rows = (0..4).map(|row| text(format!("row {row}")).h(20.0));
        let view = div()
            .size_full()
            .flex()
            .col()
            .child(div().h(move || top.get()))
            .children(rows);
        (view, top)
    });
    let before = ui.outline();
    top.set(32.0);
    ui.advance(0.0);
    assert_eq!(
        before.diff(&ui.outline()).to_string(),
        "~ 4 nodes moved by +0,+32"
    );
    Ok(())
}

#[test]
fn long_text_is_cut_to_keep_one_short_line_per_node() {
    let _rt = Runtime::new().enter();
    let long = "word ".repeat(40);
    let ui = TestUi::new(move || text(long.clone()).test_id("long"));
    let shown = ui.outline().to_string();
    assert_eq!(shown.lines().count(), 2);
    assert!(shown.contains("word …\""), "{shown}");
    assert!(format!("{:#}", ui.outline()).contains(&"word ".repeat(40)));
}

fn list(rows: usize) -> TestUi {
    TestUiBuilder::default().size(200.0, 100.0).build(move || {
        let items = signal((0..rows).collect::<Vec<_>>());
        let row = |index: ReadSignal<usize>| {
            let index = index.get_untracked();
            div().h(40.0).test_scope(format!("row-{index}")).child(
                div()
                    .role(Role::Button)
                    .size(20.0)
                    .test_id("open")
                    .on_click(|_| {})
                    .child(text(format!("Open {index}"))),
            )
        };
        scroll()
            .size_full()
            .test_id("list")
            .child(each(items, |index| *index, row))
    })
}
