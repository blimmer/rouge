use rouge_core::testing::{TestResult, assert_near};
use rouge_core::view;
use rouge_core::{Color, Styled, Theme, UiPalette, div};
use rouge_reactive::{Runtime, signal};
use rouge_widgets::testing::component_test;
use rouge_widgets::{NoticeTone, badge, count_badge, unread_dot};

#[test]
fn a_badge_tints_its_tone_and_follows_the_theme_without_remounting() -> TestResult {
    let _entered = Runtime::new().enter();
    let (mut ui, theme) = component_test()
        .size(200.0, 60.0)
        .clear(Color::WHITE)
        .build_with(|| {
            let root = view! {
                <div p=10.0 flex>
                    <div test_id="badge">
                        <badge tone=NoticeTone::Positive>{"Synced".to_owned()}</badge>
                    </div>
                </div>
            };
            (root, Theme::current())
        });
    let at = ui.rect_of("badge")?;
    assert_eq!(at.size.height, 20.0);
    let (x, y) = (at.origin.x as u32 + 10, at.center().y as u32);
    let dot = |palette: UiPalette| palette.map(Color::from).positive.to_rgba8();
    assert_near(
        ui.pixel(x, y)?,
        dot(UiPalette::light()),
        "the dot is the tone",
    );
    let [red, green, blue, _] = ui.pixel(x + 6, y - 6)?;
    assert!(
        green > red && green > blue,
        "the fill is a tint of the tone"
    );
    assert!(ui.text_bounds("Synced").is_some());
    let created = ui.stats().elements_created;
    theme.set(UiPalette::dark());
    ui.run(0.5);
    assert_near(ui.pixel(x, y)?, dot(UiPalette::dark()), "dark tone");
    assert_eq!(ui.stats().elements_created, created, "no remount");
    assert_eq!(ui.compositor_frames(1.0)?, 0, "a badge never animates");
    Ok(())
}

#[test]
fn an_unread_dot_is_a_small_accent_disc() -> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui = component_test().size(60.0, 40.0).build(|| {
        view! { <div p=10.0 flex><div test_id="dot"><unread_dot/></div></div> }
    });
    let at = ui.rect_of("dot")?;
    assert_eq!((at.size.width, at.size.height), (8.0, 8.0));
    let accent = UiPalette::light().map(Color::from).accent.to_rgba8();
    assert_near(
        ui.pixel(at.center().x as u32, at.center().y as u32)?,
        accent,
        "accent",
    );
    Ok(())
}

#[test]
fn a_count_badge_grows_with_its_count_caps_at_99_and_hides_at_zero() -> TestResult {
    let _entered = Runtime::new().enter();
    let count = signal(3usize);
    let mut ui = component_test().size(120.0, 40.0).build(move || {
        view! {
            <div p=10.0 flex gap=8.0>
                <count_badge count=count test_id="count"/>
                <count_badge count=5usize test_id="quiet" quiet/>
            </div>
        }
    });
    let one = ui.rect_of("count")?;
    assert_eq!(
        (one.size.width, one.size.height),
        (16.0, 16.0),
        "one digit is a circle"
    );
    let accent = UiPalette::light().map(Color::from).accent.to_rgba8();
    assert_near(
        ui.pixel(one.origin.x as u32 + 2, one.center().y as u32)?,
        accent,
        "accent fill",
    );
    let quiet = ui.rect_of("quiet")?;
    let [r, g, b, _] = ui.pixel(quiet.origin.x as u32 + 2, quiet.center().y as u32)?;
    assert!(
        r.abs_diff(g) < 8 && g.abs_diff(b) < 8,
        "a quiet count is neutral"
    );
    count.set(12);
    ui.run(0.2);
    assert!(
        ui.rect_of("count")?.size.width > 16.0,
        "two digits widen it"
    );
    count.set(250);
    ui.run(0.2);
    assert!(ui.text_bounds("99+").is_some());
    let at = ui.rect_of("count")?;
    count.set(0);
    ui.run(0.2);
    assert_eq!(
        ui.pixel(at.origin.x as u32 + 2, at.center().y as u32)?,
        ui.pixel(1, 1)?,
        "zero draws nothing"
    );
    Ok(())
}
