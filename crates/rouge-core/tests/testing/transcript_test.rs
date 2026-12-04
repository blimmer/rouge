use crate::common::counter;
use rouge_core::testing::TestResult;
use rouge_reactive::Runtime;

const SCRIPT: &str = "
    # a comment
    click add
    expect text count \"Count: 1\"
    click add
    shot after count
";

#[test]
fn a_script_runs_into_a_transcript_of_steps_and_what_each_changed() {
    let _rt = Runtime::new().enter();
    let transcript = counter().run_script(SCRIPT);
    assert!(transcript.passed());
    let steps: Vec<&str> = transcript
        .entries
        .iter()
        .map(|entry| entry.step.as_str())
        .collect();
    assert_eq!(
        steps,
        [
            "click add",
            "expect text count \"Count: 1\"",
            "click add",
            "shot after count"
        ]
    );
    assert_eq!(
        transcript.entries[0].changes,
        "~ text#count \"Count: 1\": label \"Count: 0\" -> \"Count: 1\""
    );
    assert!(
        transcript.entries[0]
            .work
            .starts_with("layouts 1, paints 1")
    );
    assert_eq!(transcript.entries[1].changes, "");
    assert_eq!(transcript.entries[3].shots.len(), 1);
    assert!(transcript.outline.contains("text#lots \"That is a lot.\""));
    let shown = transcript.to_string();
    assert!(shown.starts_with("# rouge "), "{shown}");
    assert!(shown.contains("1. click add\n   ~ text#count"), "{shown}");
    assert!(shown.contains("\npassed; structure "), "{shown}");
    assert!(!shown.contains("work:") && format!("{transcript:#}").contains("   work: layouts 1"));
}

#[test]
fn the_same_script_gives_the_same_digests_on_every_run() {
    let _rt = Runtime::new().enter();
    let (first, second) = (counter().run_script(SCRIPT), counter().run_script(SCRIPT));
    assert_eq!(first.digest(), second.digest());
    assert_eq!(first.pixel_digest(), second.pixel_digest());
    assert!(first.pixel_digest().is_some());
    let other = counter().run_script("click add");
    assert_ne!(first.digest(), other.digest());
    assert_eq!(other.pixel_digest(), None);
}

#[test]
fn a_failing_step_stops_the_script_and_is_recorded() {
    let _rt = Runtime::new().enter();
    let transcript = counter().run_script("click add\nclick ad\nclick add\noutline");
    assert!(!transcript.passed());
    assert_eq!((transcript.entries.len(), transcript.skipped), (2, 2));
    assert_eq!(
        transcript.entries[1].error.as_deref(),
        Some("no element with test id \"ad\"; closest of 3: \"add\"")
    );
    let shown = transcript.to_string();
    assert!(
        shown.contains("   FAILED: no element with test id"),
        "{shown}"
    );
    assert!(
        shown.contains("2 later steps were skipped\nFAILED; structure "),
        "{shown}"
    );
}

#[test]
fn calls_made_from_a_test_are_recorded_like_played_steps() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = counter();
    ui.record();
    ui.click_on("add")?;
    ui.type_text("a");
    assert!(ui.click_text("nowhere").is_err());
    let transcript = ui.transcript();
    let steps: Vec<&str> = transcript
        .entries
        .iter()
        .map(|entry| entry.step.as_str())
        .collect();
    assert_eq!(steps, ["click add", "type \"a\"", "click \"nowhere\""]);
    assert!(transcript.entries[2].error.is_some());
    assert_eq!(counter().transcript().entries.len(), 0);
    Ok(())
}

#[test]
fn a_transcript_is_also_one_json_object() {
    let _rt = Runtime::new().enter();
    let transcript = counter().run_script("click add\nexpect text count \"Count: 1\"");
    let json = transcript.to_json();
    assert!(json.starts_with("{\"environment\":{\"rouge\":\""), "{json}");
    assert!(
        json.contains("{\"step\":\"expect text count \\\"Count: 1\\\"\",\"work\":\"none\"}"),
        "{json}"
    );
    assert!(json.contains("\"passed\":true,\"structure\":\""), "{json}");
    assert!(json.ends_with('}') && !json.contains('\n'));
}
