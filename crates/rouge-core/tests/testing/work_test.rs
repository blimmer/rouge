use crate::common::counter;
use rouge_core::testing::{TestResult, Work, WorkError};
use rouge_reactive::Runtime;
use std::assert_matches;

#[test]
fn measuring_an_action_counts_the_ui_and_the_render_work_it_caused() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = counter();
    let (clicked, work) = ui.measure(|ui| ui.click_on("add"))?;
    clicked?;
    assert_eq!((work.frame.layouts, work.frame.paints), (1, 1));
    assert_eq!(work.get("reactive.effects_run"), Some(1));
    assert!(work.render.draw_calls > 0 && work.memory.total() > 0);
    let ((), idle) = ui.measure(|_| ())?;
    assert_eq!(
        (
            idle.frame.layouts,
            idle.frame.paints,
            idle.render.draw_calls
        ),
        (0, 0, 0)
    );
    Ok(())
}

#[test]
fn a_budget_reports_every_counter_that_went_over_at_once() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = counter();
    let (_, work) = ui.measure(|ui| ui.click_on("add"))?;
    work.at_most(&[("layouts", 1), ("paints", 1), ("relayouts", 0)])?;
    let over = work.at_most(&[("layouts", 0), ("paints", 0), ("relayouts", 0)]);
    let message = over.as_ref().map_err(ToString::to_string);
    let message = message.err().ok_or("the budget held")?;
    assert!(
        message.starts_with(
            "work over budget: layouts 1 > 0, paints 1 > 0; all work: layouts 1, paints 1"
        ),
        "{message}"
    );
    assert_matches!(over, Err(WorkError::Over { over, .. }) if over.len() == 2);
    Ok(())
}

#[test]
fn a_misspelt_counter_lists_the_real_ones() {
    let unknown = Work::default().at_most(&[("layout", 0)]);
    assert_matches!(
        unknown,
        Err(WorkError::Unknown { name, known })
            if name == "layout" && known.contains(&"layouts".to_owned())
                && known.contains(&"render.draw_calls".to_owned())
    );
}

#[test]
fn work_prints_only_the_counters_that_moved() {
    let mut work = Work::default();
    assert_eq!(work.to_string(), "none");
    work.frame.layouts = 2;
    work.render.draw_calls = 3;
    assert_eq!(work.to_string(), "layouts 2, render.draw_calls 3");
    assert_eq!(work.frame.to_string(), "layouts 2");
    assert_eq!(work.render.to_string(), "draw_calls 3");
}
