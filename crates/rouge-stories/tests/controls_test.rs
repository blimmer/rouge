use crate::common::{open, plays, sample};
use rouge::core::testing::TestResult;
use rouge::reactive::Runtime;

#[test]
fn a_control_read_in_a_closure_changes_the_story_without_building_it_again() -> TestResult {
    let _entered = Runtime::new().enter();
    let script = r#"
        click count
        expect text count "Count 1"
        double-click control-label
        type Taps
        run 1
        expect text count "Taps 1"
    "#;
    plays(&mut open(sample()), script)
}

#[test]
fn a_control_read_in_a_dynamic_view_builds_only_that_view_again() -> TestResult {
    let _entered = Runtime::new().enter();
    let script = r#"
        click count
        expect text variant "Primary"
        click control-variant-secondary
        run 1
        expect text variant "Secondary"
        expect text count "Count 1"
    "#;
    plays(&mut open(sample()), script)
}

#[test]
fn a_control_keeps_its_value_while_another_story_is_shown() -> TestResult {
    let _entered = Runtime::new().enter();
    let script = r#"
        click control-disabled
        click story-buttons-plain
        run 1
        expect missing control-disabled
        click story-buttons-counter
        run 1
        click count
        run 1
        expect text count "Count 0"
    "#;
    plays(&mut open(sample()), script)
}

#[test]
fn an_action_is_listed_each_time_the_story_reports_it() -> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui = open(sample());
    plays(&mut ui, "click count\nclick count\nclick \"Events\"\nrun 1")?;
    let listed = ui.outline().within("events").to_string();
    assert!(
        listed.contains("1 pressed") && listed.contains("2 pressed"),
        "{listed}"
    );
    plays(&mut ui, "click clear-events\nrun 1\nexpect missing events")
}
