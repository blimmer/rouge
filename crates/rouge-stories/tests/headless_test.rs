use crate::common::sample;
use rouge::core::testing::TestResult;
use rouge::core::{Styled, div, text};
use rouge::reactive::signal;
use rouge::widgets::button;
use rouge_stories::{Frame, Stories, StoriesError};
use tempfile::tempdir;

#[test]
fn each_story_is_drawn_light_and_dark_at_the_size_of_the_frame() -> TestResult {
    let dir = tempdir()?;
    let stories = sample().only("Buttons/Plain")?.frame(Frame::Phone);
    let shots = stories.shots(dir.path())?;
    let names: Vec<&str> = shots.iter().map(|shot| shot.name.as_str()).collect();
    assert_eq!(names, ["buttons-plain-light", "buttons-plain-dark"]);
    assert!(
        shots
            .iter()
            .all(|shot| (shot.width, shot.height) == (390, 844)
                && shot.path.as_ref().is_some_and(|path| path.exists()))
    );
    assert_ne!(shots[0].digest, shots[1].digest);
    Ok(())
}

#[test]
fn stories_that_build_and_play_pass_the_check() -> TestResult {
    Ok(sample().check()?)
}

#[test]
fn every_problem_of_every_story_is_reported_at_once() {
    let stories = Stories::new()
        .story("Broken/Play", |_| button("Go").test_id("go"))
        .play("click go\nclick stop")
        .story("Broken/Unnamed", |_| div().size(20.0).on_activate(|| {}))
        .story("Broken/Stale", |_| text(signal(String::from("once")).get()));
    let Err(StoriesError::Failed(failures)) = stories.check() else {
        panic!("three broken stories passed");
    };
    for (story, problem) in [
        ("Broken/Play: ", "the step `click stop` failed"),
        ("Broken/Unnamed: ", "no role or no name"),
        ("Broken/Stale: ", "will not update that view"),
    ] {
        let has = |failure: &String| failure.starts_with(story) && failure.contains(problem);
        assert!(failures.iter().any(has), "{failures:#?}");
    }
}
