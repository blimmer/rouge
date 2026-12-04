use crate::common::{counter, field, lifting, press, settle};
use rouge_core::inspect::{Actor, Journal};
use rouge_core::testing::{TestResult, TestUi, TestUiBuilder};
use rouge_core::{Point, PointerButton, Styled, Ui, div, text};
use rouge_reactive::{Runtime, Signal, signal};

#[test]
fn each_thing_the_user_does_becomes_a_turn_with_what_it_changed() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = lifting(counter());
    assert!(!settle(&mut ui, false));
    click(&mut ui, "add")?;
    assert!(!settle(&mut ui, false));
    ui.advance(1.0);
    click(&mut ui, "add")?;
    assert!(settle(&mut ui, true));
    assert_eq!(
        shown(&ui),
        [
            "#1 [user] click add\n  ~ text#count \"Count: 1\": label \"Count: 0\" -> \"Count: 1\"",
            "#2 [user] click add\n  + text#lots \"That is a lot.\" 0,50 200x20\n  ~ text#count \
             \"Count: 2\": label \"Count: 1\" -> \"Count: 2\"",
        ]
    );
    assert_eq!(ui.journal().map(Journal::head), Some(2));
    Ok(())
}

#[test]
fn a_change_nobody_made_becomes_an_app_turn_unless_input_is_still_being_lifted() -> TestResult {
    let _rt = Runtime::new().enter();
    let (mut ui, label) = labelled();
    settle(&mut ui, false);
    label.set("Saved".to_owned());
    ui.advance(0.0);
    assert!(settle(&mut ui, false));
    assert!(!settle(&mut ui, false));
    let status = ui.center_of("status")?;
    ui.pointer_moved(status);
    ui.pointer_down(PointerButton::Primary);
    label.set("Done".to_owned());
    ui.advance(0.0);
    assert!(!settle(&mut ui, false));
    ui.pointer_up(PointerButton::Primary);
    settle(&mut ui, true);
    let turns = shown(&ui);
    assert!(turns[0].starts_with("#1 [app] async\n") && turns[0].contains("-> \"Saved\""));
    assert!(turns[1].starts_with("#2 [user] click status\n") && turns[1].contains("-> \"Done\""));
    Ok(())
}

#[test]
fn focus_that_a_press_moves_lands_on_that_press() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = lifting(field());
    settle(&mut ui, false);
    click(&mut ui, "field")?;
    settle(&mut ui, true);
    ui.advance(1.0);
    press(&mut ui, Point::new(100.0, 80.0));
    ui.advance(0.0);
    settle(&mut ui, true);
    let turns = shown(&ui);
    assert_eq!(turns.len(), 2);
    assert!(turns[0].starts_with("#1 [user]") && turns[0].contains("+focused"));
    assert!(turns[1].starts_with("#2 [user]") && turns[1].contains("-focused"));
    Ok(())
}

#[test]
fn a_press_held_while_a_turn_settles_starts_its_turn_where_that_turn_ended() -> TestResult {
    let _rt = Runtime::new().enter();
    let (mut ui, label) = labelled();
    settle(&mut ui, false);
    ui.journaled(|journal, ui| journal.open(ui, Actor::Agent, "idle".to_owned()));
    let status = ui.center_of("status")?;
    ui.pointer_moved(status);
    ui.pointer_down(PointerButton::Primary);
    label.set("Done".to_owned());
    ui.advance(1.0);
    settle(&mut ui, false);
    ui.pointer_up(PointerButton::Primary);
    settle(&mut ui, true);
    let turns = shown(&ui);
    assert_eq!(turns.len(), 2);
    assert!(turns[0].starts_with("#1 [agent] idle"));
    assert!(turns[1].starts_with("#2 [user] click status\n") && turns[1].contains("-> \"Done\""));
    Ok(())
}

#[test]
fn an_agent_turn_opened_during_a_press_keeps_the_journal_in_order() -> TestResult {
    let _rt = Runtime::new().enter();
    let (mut ui, label) = labelled();
    settle(&mut ui, false);
    let status = ui.center_of("status")?;
    ui.pointer_moved(status);
    ui.pointer_down(PointerButton::Primary);
    label.set("Done".to_owned());
    ui.advance(0.0);
    ui.journaled(|journal, ui| journal.open(ui, Actor::Agent, "idle".to_owned()));
    ui.pointer_up(PointerButton::Primary);
    settle(&mut ui, true);
    let turns = shown(&ui);
    assert_eq!(turns.len(), 2);
    assert!(turns[0].starts_with("#1 [agent] idle"));
    assert!(turns[1].starts_with("#2 [user] click status"));
    Ok(())
}

#[test]
fn an_element_that_only_moves_makes_no_app_turn_and_a_small_move_no_change() {
    let _rt = Runtime::new().enter();
    let top = signal(0.0);
    let mut ui = TestUiBuilder::default().size(200.0, 100.0).build(move || {
        let marker = text("Here").h(20.0).mt(move || top.get()).test_id("marker");
        div().size_full().child(marker)
    });
    Ui::record(&mut ui, Journal::default().slack(0.5));
    settle(&mut ui, false);
    top.set(30.0);
    ui.advance(0.0);
    assert!(!settle(&mut ui, false));
    ui.journaled(|journal, ui| journal.open(ui, Actor::Agent, "idle".to_owned()));
    top.set(30.25);
    ui.advance(0.0);
    ui.journaled(Journal::close);
    assert_eq!(shown(&ui), ["#1 [agent] idle"]);
}

#[test]
fn the_journal_keeps_its_newest_turns_and_numbers_never_restart() {
    let _rt = Runtime::new().enter();
    let mut ui = counter();
    Ui::record(&mut ui, Journal::new(2));
    for step in ["one", "two", "three"] {
        ui.journaled(|journal, ui| journal.open(ui, Actor::Agent, step.to_owned()));
    }
    if let Some(journal) = ui.journal_mut() {
        journal.note("stale read (src/app.rs:4)");
    }
    let seqs: Vec<u64> = ui
        .journal()
        .into_iter()
        .flat_map(Journal::turns)
        .map(|turn| turn.seq)
        .collect();
    assert_eq!(seqs, [2, 3]);
    let after = ui.journal().map(|journal| {
        journal
            .since(2)
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    });
    assert_eq!(
        after,
        Some(vec![
            "#3 [agent] three\n  ! stale read (src/app.rs:4)".to_owned()
        ])
    );
}

fn labelled() -> (TestUi, Signal<String>) {
    let (ui, label) = TestUiBuilder::default().size(200.0, 100.0).build_with(|| {
        let label = signal("Saving".to_owned());
        let status = text(move || label.get()).h(20.0).test_id("status");
        (div().size_full().child(status), label)
    });
    (lifting(ui), label)
}

fn shown(ui: &TestUi) -> Vec<String> {
    let turns = ui.journal().into_iter().flat_map(Journal::turns);
    turns.map(ToString::to_string).collect()
}

fn click(ui: &mut TestUi, name: &str) -> TestResult {
    let at = ui.center_of(name)?;
    press(ui, at);
    ui.advance(0.0);
    Ok(())
}
