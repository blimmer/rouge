use rouge_core::access::Role as AccessRole;
use rouge_core::testing::TestResult;
use rouge_core::view;
use rouge_core::{Styled, View, div};
use rouge_reactive::Runtime;
use rouge_widgets::testing::component_test;
use rouge_widgets::{ButtonVariant, Presence, button, profile_card};

#[test]
fn a_profile_card_shows_a_large_avatar_with_presence_and_shares_its_width_between_actions()
-> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui = component_test().size(320.0, 200.0).build(|| {
        view! {
            <div p=10.0 flex>
                <profile_card name="Priya Nair" identity="priya" presence=Presence::Active
                     role="Design engineer" detail="14:20 local time" test_id="card"
                     actions={vec![
                         button("Message").variant(ButtonVariant::Primary).test_id("message").into_any(),
                         button("Huddle").variant(ButtonVariant::Secondary).test_id("huddle").into_any(),
                     ]}/>
            </div>
        }
    });
    ui.run(0.3);
    assert_eq!(ui.rect_of("card")?.size.width, 280.0);
    ui.access_node(AccessRole::Image, "Priya Nair, Active")?;
    assert!(ui.text_bounds("Design engineer").is_some());
    assert!(ui.text_bounds("Active · 14:20 local time").is_some());
    let (message, huddle) = (ui.rect_of("message")?, ui.rect_of("huddle")?);
    assert_eq!(
        message.size.width, huddle.size.width,
        "actions share the width"
    );
    Ok(())
}
