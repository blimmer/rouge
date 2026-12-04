use crate::shared::counter_view::counter;
use rouge::core::testing::TestResult;
#[cfg(feature = "emoji-font")]
use rouge::core::{decode_image, text};
use rouge::{App, AppError, WindowOptions};
use std::assert_matches;
#[cfg(feature = "emoji-font")]
use std::fs::read;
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

#[cfg(feature = "emoji-font")]
#[test]
fn a_script_draws_emoji_from_the_bundled_font_without_system_fonts() -> TestResult {
    let dir = tempdir()?;
    let party = || text("🎉").text_size(48.0);
    let app = App::new().window(WindowOptions::default().size(120.0, 80.0), party);
    let transcript = app.run_script("shot party", Some(dir.path().to_owned()))?;
    assert!(transcript.passed(), "{transcript}");
    let shot = decode_image(&read(dir.path().join("party.png"))?)?;
    let colourful = shot
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .any(|&[r, g, b, a]| a > 128 && r.max(g).max(b) - r.min(g).min(b) > 96);
    assert!(colourful);
    Ok(())
}

fn app() -> App {
    App::new().window(WindowOptions::default().size(320.0, 240.0), counter)
}
