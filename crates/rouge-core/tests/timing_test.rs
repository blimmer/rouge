use rouge_core::testing::{TestResult, TestUi};
use rouge_core::{FrameTiming, Styled, div, on_frame_timing, show, text};
use rouge_reactive::{Runtime, signal};
use std::time::Duration;

#[test]
fn presented_frames_report_how_long_each_phase_took() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = TestUi::new(|| div().size_full().child(text("timed")));
    assert_eq!(
        ui.frame_timing(),
        FrameTiming::default(),
        "nothing is reported before a frame is presented"
    );

    ui.draw()?;

    let timing = ui.frame_timing();
    assert!(timing.layout > Duration::ZERO, "{timing:?}");
    assert!(timing.paint > Duration::ZERO, "{timing:?}");
    assert!(timing.composite.encode > Duration::ZERO, "{timing:?}");
    assert_eq!(timing.total(), timing.ui() + timing.composite.total());
    Ok(())
}

#[test]
fn ui_work_is_reported_once_with_the_frame_that_presents_it() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = TestUi::new(|| div().size_full().child(text("timed")));
    ui.draw()?;
    let first = ui.frame_timing();

    ui.draw()?;

    let second = ui.frame_timing();
    assert!(first.layout > Duration::ZERO);
    assert_eq!(
        second.layout,
        Duration::ZERO,
        "the layout was already reported"
    );
    Ok(())
}

#[test]
fn frame_observers_hear_presented_frames_until_their_scope_ends() -> TestResult {
    let _rt = Runtime::new().enter();
    let heard = signal(0);
    let listening = signal(true);
    let mut ui = TestUi::new(move || {
        div().size_full().child(show(
            move || listening.get(),
            move || {
                on_frame_timing(move |_| heard.update(|frames| *frames += 1));
                div().size(10.0)
            },
        ))
    });

    ui.draw()?;
    ui.draw()?;
    assert_eq!(heard.get_untracked(), 2);

    listening.set(false);
    ui.advance(0.0);
    ui.draw()?;
    assert_eq!(
        heard.get_untracked(),
        2,
        "the observer left with its branch"
    );
    Ok(())
}
