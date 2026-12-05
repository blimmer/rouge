use crate::common::{open, plays, sample, show};
use rouge::core::testing::TestResult;
use rouge::core::{InputKind, Point, Styled, div};
use rouge::persist::MemoryStorage;
use rouge::widgets::testing::component_test;
use rouge_stories::Frame;
use std::rc::Rc;

#[rouge::test]
fn the_first_story_is_shown_and_choosing_another_replaces_it() -> TestResult {
    let script = r#"
        expect text title "Buttons/Counter"
        expect exists count
        click story-buttons-plain
        run 1
        expect text title "Buttons/Plain"
        expect exists plain
        expect missing count
    "#;
    plays(&mut open(sample()), script)
}

#[rouge::test]
fn stories_are_listed_under_their_group_and_a_group_folds_away() -> TestResult {
    let mut ui = open(sample());
    let (group, story) = (
        ui.rect_of("group-buttons")?,
        ui.rect_of("story-buttons-plain")?,
    );
    assert!(story.origin.y > group.origin.y);
    let script = r"
        expect exists story-canvas
        click group-buttons
        run 1
        expect missing story-buttons-plain
        expect exists story-layout-presentation
        click group-buttons
        run 1
        expect exists story-buttons-plain
    ";
    plays(&mut ui, script)
}

#[rouge::test]
fn typing_in_the_search_field_keeps_only_the_stories_that_match() -> TestResult {
    let script = r"
        click search
        type presen
        run 1
        expect exists story-layout-presentation
        expect missing story-buttons-plain
        expect missing story-canvas
    ";
    plays(&mut open(sample()), script)
}

#[rouge::test]
fn a_phone_frame_with_touch_input_gives_the_story_a_compact_touch_presentation() -> TestResult {
    let mut ui = open(sample());
    let script = r#"
        click story-layout-presentation
        run 1
        expect text presentation "Pointer Regular"
        click frame-phone
        run 1
        expect text presentation "Pointer Compact"
        click input-touch
        run 1
        expect text presentation "Touch Compact"
    "#;
    plays(&mut ui, script)?;
    let stage = ui.rect_of("stage")?;
    assert_eq!((stage.size.width, stage.size.height), (390.0, 844.0));
    plays(
        &mut ui,
        "click frame-fit\nrun 1\nexpect text presentation \"Touch Regular\"",
    )
}

#[rouge::test]
fn the_appearance_switch_changes_the_palette_the_story_draws_with() -> TestResult {
    let mut ui = open(sample());
    let mut seen = Vec::new();
    for step in ["story-canvas", "appearance-dark", "appearance-light"] {
        plays(&mut ui, &format!("click {step}\nrun 1"))?;
        seen.push(ui.text_of("canvas").ok_or("canvas")?);
    }
    assert_ne!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2]);
    Ok(())
}

#[rouge::test]
fn a_saved_story_and_its_saved_settings_are_restored_unless_code_sets_them() -> TestResult {
    let storage = MemoryStorage::default();
    storage.insert("story", "\"layout-presentation\"");
    storage.insert("frame", "\"Desktop\"");
    storage.insert("touch", "true");
    let saved = || sample().storage(Rc::new(storage.clone()));
    let script = r#"
        expect text title "Layout/Presentation"
        expect text presentation "Touch Regular"
    "#;
    plays(&mut open(saved()), script)?;
    let script = "expect text presentation \"Touch Compact\"";
    plays(&mut open(saved().frame(Frame::Phone)), script)
}

#[rouge::test]
fn choosing_a_story_and_changing_a_control_are_saved() -> TestResult {
    let storage = MemoryStorage::default();
    let mut ui = open(sample().storage(Rc::new(storage.clone())));
    plays(
        &mut ui,
        "click control-disabled\nclick story-buttons-plain\nrun 1",
    )?;
    drop(ui);
    assert_eq!(storage.get("story").as_deref(), Some("\"buttons-plain\""));
    assert_eq!(
        storage.get("control-buttons-counter-disabled").as_deref(),
        Some("true")
    );
    Ok(())
}

#[rouge::test]
fn a_saved_story_that_no_longer_exists_falls_back_to_the_first() -> TestResult {
    let storage = MemoryStorage::default();
    storage.insert("story", "\"removed\"");
    let mut ui = open(sample().storage(Rc::new(storage)));
    plays(&mut ui, "expect text title \"Buttons/Counter\"")
}

#[rouge::test]
fn the_sidebar_and_the_panel_fold_away_and_give_the_stage_their_room() -> TestResult {
    let mut ui = open(sample());
    let before = ui.rect_of("stage")?;
    plays(&mut ui, "click hide-sidebar\nclick toggle-panel\nrun 1")?;
    let after = ui.rect_of("stage")?;
    assert_eq!(ui.bounds_of("sidebar"), None);
    assert_eq!(ui.rect_of("panel")?.size.height, 0.0);
    let grown = (
        after.size.width - before.size.width,
        after.size.height - before.size.height,
    );
    assert_eq!(grown, (264.0, 240.0));
    plays(&mut ui, "click show-sidebar\nclick toggle-panel\nrun 1")?;
    assert_eq!(ui.rect_of("stage")?, before);
    Ok(())
}

#[rouge::test]
fn dragging_a_divider_resizes_the_sidebar_and_the_panel_within_their_limits() -> TestResult {
    let mut ui = open(sample());
    let (sidebar, panel) = (ui.rect_of("sidebar")?, ui.rect_of("panel")?);
    let edge = Point::new(sidebar.max().x - 2.0, sidebar.center().y);
    ui.drag(edge, Point::new(edge.x + 100.0, edge.y));
    assert_eq!(ui.rect_of("sidebar")?.size.width, 364.0);
    let top = Point::new(panel.center().x, panel.origin.y + 2.0);
    ui.drag(top, Point::new(top.x, top.y - 160.0));
    let taller = ui.rect_of("panel")?;
    assert_eq!(taller.size.height, 400.0);
    let top = Point::new(taller.center().x, taller.origin.y + 2.0);
    ui.drag(top, Point::new(top.x, taller.max().y));
    assert_eq!(ui.rect_of("panel")?.size.height, 96.0);
    Ok(())
}

#[rouge::test]
fn the_layout_of_the_workbench_is_saved_and_restored() -> TestResult {
    let storage = MemoryStorage::default();
    storage.insert("sidebar", "false");
    storage.insert("panel-height", "320.0");
    let mut ui = open(sample().storage(Rc::new(storage.clone())));
    assert_eq!(ui.bounds_of("sidebar"), None);
    assert_eq!(ui.rect_of("panel")?.size.height, 320.0);
    plays(&mut ui, "click show-sidebar\nclick toggle-panel\nrun 1")?;
    drop(ui);
    assert_eq!(storage.get("sidebar").as_deref(), Some("true"));
    assert_eq!(storage.get("panel").as_deref(), Some("false"));
    Ok(())
}

#[rouge::test]
fn in_a_narrow_window_the_sidebar_is_a_drawer_that_closes_on_a_choice() -> TestResult {
    let mut ui = show(sample().workbench(), (610.0, 800.0));
    assert_eq!(ui.bounds_of("sidebar"), None);
    let stage = ui.rect_of("stage")?;
    let script = r#"
        click show-sidebar
        run 1
        expect exists story-canvas
        click story-buttons-plain
        run 1
        expect text title "Buttons/Plain"
        expect missing story-canvas
        expect fit
    "#;
    plays(&mut ui, script)?;
    assert_eq!(ui.rect_of("stage")?.size.width, stage.size.width);
    Ok(())
}

#[rouge::test]
fn on_a_phone_the_stories_are_the_first_page_and_back_returns_to_them() -> TestResult {
    let mut ui = component_test()
        .size(390.0, 844.0)
        .input(InputKind::Touch)
        .build(move || sample().workbench());
    ui.run(1.0);
    let script = r#"
        expect exists search
        expect fit
        click story-layout-presentation
        run 1
        expect missing search
        expect text title "Layout/Presentation"
        expect fit
        click show-sidebar
        run 1
        expect exists search
    "#;
    plays(&mut ui, script)
}

#[rouge::test]
fn a_narrow_toolbar_keeps_the_display_settings_behind_a_button() -> TestResult {
    let script = r"
        expect missing frame-phone
        click display
        run 1
        click frame-phone
        run 1
        expect exists frame-phone
    ";
    let mut ui = show(sample().workbench(), (700.0, 800.0));
    plays(&mut ui, script)?;
    assert_eq!(ui.rect_of("stage")?.size.width, 390.0);
    Ok(())
}

#[rouge::test]
fn a_story_alone_fills_the_window_and_reads_the_windows_own_presentation() -> TestResult {
    let solo = sample().solo("Layout/Presentation")?;
    let mut ui = component_test()
        .size(390.0, 844.0)
        .input(InputKind::Touch)
        .build(move || solo);
    ui.run(1.0);
    let stage = ui.rect_of("stage")?;
    assert_eq!((stage.size.width, stage.size.height), (390.0, 844.0));
    assert_eq!(ui.text_of("presentation").as_deref(), Some("Touch Compact"));
    Ok(())
}

#[rouge::test]
fn a_story_alone_takes_touch_and_the_appearance_from_the_stories() -> TestResult {
    let solo = sample().touch(true).solo("Layout/Presentation")?;
    let script = "expect text presentation \"Touch Regular\"";
    plays(&mut show(solo, (800.0, 600.0)), script)?;
    let mut seen = Vec::new();
    for dark in [false, true] {
        let ui = show(sample().dark(dark).solo("Canvas")?, (800.0, 600.0));
        seen.push(ui.text_of("canvas").ok_or("canvas")?);
    }
    assert_ne!(seen[0], seen[1]);
    Ok(())
}

#[rouge::test]
fn the_wrapper_surrounds_every_story() -> TestResult {
    let stories = sample().wrap(|story| div().p(16.0).test_id("wrapper").child(story));
    let mut ui = show(stories.solo("Buttons/Plain")?, (800.0, 600.0));
    let (wrapper, plain) = (ui.rect_of("wrapper")?, ui.rect_of("plain")?);
    assert!(wrapper.contains(plain.center()), "{wrapper} holds {plain}");
    Ok(())
}
