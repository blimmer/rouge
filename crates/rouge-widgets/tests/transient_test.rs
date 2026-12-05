use rouge_core::testing::{TestResult, counter};
use rouge_core::{Styled, div};
use rouge_reactive::signal;
use rouge_widgets::testing::component_test;
use rouge_widgets::tokens::Hold;
use rouge_widgets::transient;

#[rouge_core::test]
fn a_flash_shows_its_value_for_the_hold_and_a_new_flash_starts_it_over() -> TestResult {
    let (builds, bump) = counter();
    let flashes = signal(None);
    let mut ui = component_test().size(100.0, 100.0).build(move || {
        let toast = transient(Hold::seconds(0.5));
        flashes.set(Some(toast));
        let bump = bump.clone();
        div().size_full().child(toast.each(move |id: u32| {
            bump();
            div().test_id(format!("flash-{id}")).size(10.0)
        }))
    });
    let toast = flashes.get().ok_or("the transient was built")?;
    assert!(!toast.is_shown());

    toast.flash(1);
    ui.run(0.3);
    assert_eq!(toast.get(), Some(1));
    assert!(ui.bounds_of("flash-1").is_some());

    toast.flash(2);
    ui.run(0.3);
    assert!(
        ui.bounds_of("flash-2").is_some() && ui.bounds_of("flash-1").is_none(),
        "the newer flash replaces the older one"
    );
    assert_eq!(builds.get(), 2);

    ui.run(0.3);
    assert!(
        !toast.is_shown(),
        "and its hold counts from when it flashed"
    );
    assert!(ui.bounds_of("flash-2").is_none());
    Ok(())
}
