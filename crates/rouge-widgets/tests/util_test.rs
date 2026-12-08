use rouge_core::Styled;
use rouge_core::testing::TestResult;
use rouge_widgets::testing::component_test;
use rouge_widgets::{Slotted, segment, segmented_control};

#[rouge_core::test]
fn a_slotted_widget_keeps_its_children_in_the_order_they_were_added() -> TestResult {
    let ui = component_test().size(300.0, 100.0).build(|| {
        segmented_control()
            .test_id("modes")
            .child(segment("Day".to_owned()).test_id("day"))
            .children(["week", "month"].map(|id| segment(id.to_owned()).test_id(id)))
    });
    let outline = ui.outline().within("modes");
    let ids: Vec<_> = outline.test_ids().collect();
    assert_eq!(ids, ["modes", "day", "week", "month"]);
    Ok(())
}
