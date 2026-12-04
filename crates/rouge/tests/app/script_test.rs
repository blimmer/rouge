use crate::shared::counter_view::counter;
use rouge::core::testing::TestResult;
use rouge::{App, AppError, WindowOptions};
use std::assert_matches;
use tempfile::tempdir;

#[test]
fn an_app_runs_a_script_against_its_first_window_without_opening_it() -> TestResult {
    let dir = tempdir()?;
    let script = "
        click increment
        click increment
        outline --interactive
        shot counted
    ";
    let transcript = app().run_script(script, Some(dir.path().to_owned()))?;
    assert!(transcript.passed(), "{transcript}");
    assert!(
        transcript
            .environment
            .contains(&("window", "320x240".to_owned()))
    );
    let shown = transcript.to_string();
    assert!(shown.contains("button#increment \"+ 1\""), "{shown}");
    assert!(transcript.outline.contains("text \"2\""), "{shown}");
    assert!(dir.path().join("counted.png").exists());
    Ok(())
}

#[test]
fn a_script_that_fails_keeps_what_ran_and_why_it_stopped() -> TestResult {
    let transcript = app().run_script("click incremnt\nclick increment", None)?;
    assert!(!transcript.passed());
    assert_eq!(transcript.skipped, 1);
    let error = transcript.entries[0].error.as_deref().unwrap_or_default();
    assert!(error.contains("closest of 3: \"increment\""), "{error}");
    assert_matches!(
        App::new().run_script("idle", None),
        Err(AppError::Script(_))
    );
    Ok(())
}

fn app() -> App {
    App::new().window(WindowOptions::default().size(320.0, 240.0), counter)
}
