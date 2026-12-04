use crate::common::{counter, field, lifting, press, settle};
use rouge_core::access::Role;
use rouge_core::inspect::{Actor, Journal, immediate, perform};
use rouge_core::testing::{TestResult, TestUi, TestUiBuilder};
use rouge_core::{Key, KeyEvent, Point, Styled, div, scroll, text};
use rouge_reactive::Runtime;

#[test]
fn each_step_done_by_hand_lifts_back_to_that_step() -> TestResult {
    let _rt = Runtime::new().enter();
    let cases: [Case; 4] = [
        (
            counter,
            &[
                "click add",
                "double-click add",
                "right-click add",
                "tap add",
                "drag add 150 80",
                "press Ctrl-S Down",
            ],
        ),
        (
            field,
            &["click field", "type \"hi x\"", "press Enter Shift-Tab"],
        ),
        (list, &["scroll list 0 -40"]),
        (
            buttons,
            &["click \"Save\"", "click row@4,5", "click @150,90"],
        ),
    ];
    for (build, steps) in cases {
        let mut ui = lifting(build());
        for step in steps {
            immediate(perform(&mut ui, &step.parse()?))?;
        }
        assert_eq!(lifted(&mut ui), steps);
    }
    Ok(())
}

#[test]
fn a_click_beside_a_named_element_replays_where_it_landed() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = lifting(counter());
    let add = ui.center_of("add")?;
    press(&mut ui, Point::new(add.x - 40.0, add.y + 3.0));
    assert_eq!(lifted(&mut ui), ["click add"]);
    assert_eq!(ui.text_of("count").as_deref(), Some("Count: 1"));
    Ok(())
}

#[test]
fn typing_gathers_until_it_pauses_and_backspace_takes_back_a_letter() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = lifting(field());
    let field = ui.center_of("field")?;
    press(&mut ui, field);
    lifted(&mut ui);
    for key in ["h", "i", "p"] {
        ui.key_down(KeyEvent::typed(key));
    }
    ui.key_down(KeyEvent::new(Key::Backspace));
    ui.advance(0.2);
    settle(&mut ui, false);
    assert!(ui.journal().is_some_and(Journal::lifting));
    ui.advance(0.3);
    settle(&mut ui, false);
    assert_eq!(lifted(&mut ui), ["type \"hi\""]);
    Ok(())
}

#[test]
fn wheeling_one_scroller_is_one_step_as_rows_pass_and_the_pointer_drifts() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = lifting(rows());
    for drift in [0.0, 7.0, 13.0] {
        ui.pointer_moved(Point::new(100.0 + drift, 10.0 + drift));
        ui.scroll(Point::new(0.0, -20.0));
        ui.advance(0.1);
    }
    assert_eq!(lifted(&mut ui), ["scroll row 0 -60"]);
    assert_eq!(ui.target_at(Point::new(100.0, 10.0)).to_string(), "row#3");
    Ok(())
}

#[test]
fn wheeling_past_the_end_stays_one_step() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = lifting(rows());
    ui.pointer_moved(Point::new(100.0, 10.0));
    for _ in 0..30 {
        ui.scroll(Point::new(0.0, -20.0));
        ui.advance(0.1);
    }
    assert_eq!(
        lifted(&mut ui),
        ["scroll row 0 -300", "scroll row#15 0 -300"]
    );
    Ok(())
}

#[test]
fn input_made_while_lifting_is_off_is_not_lifted() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = lifting(counter());
    ui.lift_input(false);
    let add = ui.center_of("add")?;
    press(&mut ui, add);
    assert_eq!(lifted(&mut ui), [] as [&str; 0]);
    Ok(())
}

type Case = (fn() -> TestUi, &'static [&'static str]);

fn list() -> TestUi {
    TestUiBuilder::default().size(200.0, 100.0).build(|| {
        let rows = (0..20).map(|row| text(format!("Row {row}")).h(20.0));
        scroll().size_full().test_id("list").children(rows)
    })
}

fn rows() -> TestUi {
    TestUiBuilder::default().size(200.0, 100.0).build(|| {
        let rows = (0..20).map(|row| text(format!("Row {row}")).h(20.0).test_id("row"));
        scroll().size_full().test_id("list").children(rows)
    })
}

fn buttons() -> TestUi {
    TestUiBuilder::default().size(200.0, 100.0).build(|| {
        let save = div()
            .role(Role::Button)
            .h(30.0)
            .on_click(|_| {})
            .child(text("Save").h(20.0));
        let edit = div().role(Role::Button).size_full().on_click(|_| {});
        let row = div()
            .w(200.0)
            .h(40.0)
            .p(10.0)
            .test_id("row")
            .on_click(|_| {})
            .child(edit);
        div().size_full().flex().col().child(save).child(row)
    })
}

fn lifted(ui: &mut TestUi) -> Vec<String> {
    settle(ui, true);
    let journal = ui
        .journal()
        .map(|journal| journal.turns().cloned().collect());
    let turns: Vec<_> = journal.unwrap_or_default();
    ui.record();
    ui.lift_input(true);
    let users = turns.into_iter().filter(|turn| turn.actor == Actor::User);
    users.map(|turn| turn.entry.step).collect()
}
