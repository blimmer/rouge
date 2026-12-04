use rouge_core::access::Role as AccessRole;
use rouge_core::testing::{TestResult, counter};
use rouge_core::view;
use rouge_core::{Styled, div};
use rouge_reactive::{Runtime, signal};
use rouge_widgets::testing::component_test;
use rouge_widgets::{Material, PickerItem, Trigger, composer};

#[test]
fn a_composer_sends_on_enter_or_its_button_and_turns_into_stop_while_busy() -> TestResult {
    let _entered = Runtime::new().enter();
    let (draft, busy, sent) = (signal(String::new()), signal(false), signal(Vec::new()));
    let (stops, stop) = counter();
    let mut ui = component_test().size(400.0, 200.0).build(move || {
        view! {
            <div p=10.0 pt=60.0>
                <composer draft=draft test_id="composer" placeholder="Message #design-system" busy=busy
                     on_send={move |said: String| sent.update(|sent| sent.push(said))}
                     on_stop=stop w=360.0/>
            </div>
        }
    });
    ui.click_on("composer-send")?;
    assert!(sent.get().is_empty(), "an empty draft is not sent");
    ui.click_on("composer-input")?;
    ui.type_text("  quiet piano ");
    ui.press("enter");
    assert_eq!(sent.get(), ["quiet piano"], "enter sends the trimmed draft");
    assert_eq!(draft.get(), "", "and clears it");
    ui.type_text("more");
    ui.click_on("composer-send")?;
    assert_eq!(sent.get().len(), 2);
    assert_eq!(
        ui.compositor_frames(1.0)?,
        0,
        "an idle composer draws nothing"
    );
    busy.set(true);
    ui.run(0.3);
    assert!(
        ui.bounds_of("composer-stop").is_some() && ui.bounds_of("composer-send").is_none(),
        "busy swaps send for stop"
    );
    ui.click_on("composer-input")?;
    ui.type_text("again");
    ui.press("enter");
    assert_eq!(sent.get().len(), 2, "nothing is sent while busy");
    assert_eq!(draft.get(), "again", "and the draft is kept");
    ui.click_on("composer-stop")?;
    assert_eq!(stops.get(), 1, "clicking stop fires on_stop");
    busy.set(false);
    ui.run(0.5);
    assert!(ui.bounds_of("composer-stop").is_none());
    ui.click_on("composer-input")?;
    ui.press("enter");
    assert_eq!(sent.get().len(), 3);
    Ok(())
}

#[test]
fn typing_a_trigger_opens_matching_completions_that_arrows_and_enter_choose_from() -> TestResult {
    let _entered = Runtime::new().enter();
    let (draft, sent) = (signal(String::new()), signal(Vec::<String>::new()));
    let mut ui = component_test().size(480.0, 400.0).build(move || {
        let people = Trigger::new('@', || {
            ["Priya Nair", "Tom Lindqvist", "Maya Okafor"]
                .map(|name| PickerItem::new(format!("@{name}"), name))
                .into()
        });
        view! {
            <div p=10.0 pt=300.0>
                <composer draft=draft test_id="composer" completions=[people, Trigger::emoji()]
                     on_send={move |said: String| sent.update(|sent| sent.push(said))} w=440.0/>
            </div>
        }
    });
    ui.click_on("composer-input")?;
    ui.type_text("ping @");
    ui.run(0.3);
    let menu = ui.rect_of("composer-completions")?;
    assert!(
        menu.max().y <= ui.rect_of("composer")?.origin.y,
        "the menu pops above the composer"
    );
    for name in ["Priya Nair", "Tom Lindqvist", "Maya Okafor"] {
        assert!(ui.text_bounds(name).is_some(), "{name} is offered");
    }
    ui.type_text("ma");
    ui.run(0.3);
    assert!(ui.text_bounds("Maya Okafor").is_some());
    assert!(
        ui.text_bounds("Tom Lindqvist").is_none(),
        "it filters as you type"
    );
    ui.press("enter");
    ui.run(0.3);
    assert_eq!(
        draft.get(),
        "ping @Maya Okafor ",
        "enter accepts instead of sending"
    );
    assert_eq!(sent.get(), Vec::<String>::new());
    assert!(
        ui.bounds_of("composer-completions").is_none(),
        "and closes the menu"
    );
    ui.type_text("@");
    ui.run(0.3);
    ui.press("down");
    ui.press("tab");
    ui.run(0.3);
    assert_eq!(
        draft.get(),
        "ping @Maya Okafor @Tom Lindqvist ",
        "arrows move and tab accepts"
    );
    ui.type_text(":tad");
    ui.run(0.3);
    ui.press("escape");
    ui.run(0.3);
    assert!(
        ui.bounds_of("composer-completions").is_none(),
        "escape dismisses the menu"
    );
    ui.type_text("a");
    ui.run(0.3);
    assert!(
        ui.bounds_of("composer-completions").is_none(),
        "and it stays away for that word"
    );
    ui.type_text(" :tad");
    ui.run(0.3);
    ui.press("enter");
    assert!(
        draft.get().ends_with("🎉 "),
        "emoji complete to the glyph: {}",
        draft.get()
    );
    ui.press("enter");
    assert_eq!(sent.get().len(), 1);
    Ok(())
}

#[test]
fn the_formatting_toolbar_opens_on_demand_and_marks_up_the_selection() -> TestResult {
    let _entered = Runtime::new().enter();
    let draft = signal(String::new());
    let mut ui = component_test().size(480.0, 200.0).build(move || {
        view! {
            <div p=10.0>
                <composer draft=draft toolbar test_id="composer" w=440.0/>
            </div>
        }
    });
    ui.run(0.3);
    assert!(
        ui.bounds_of("composer-tool-bold").is_none(),
        "formatting stays out of the way until asked for"
    );
    ui.click_on("composer-format")?;
    ui.run(0.3);
    ui.click_on("composer-input")?;
    ui.type_text("ship it");
    ui.press("shift-left shift-left");
    ui.click_on("composer-tool-bold")?;
    assert_eq!(draft.get(), "ship **it**");
    ui.click_on("composer-tool-quote")?;
    assert_eq!(draft.get(), "> ship **it**");
    ui.access_node(AccessRole::Button, "Strikethrough")?;
    Ok(())
}

#[test]
fn a_docked_composer_keeps_its_extras_in_the_bar_and_a_read_only_one_explains_itself() -> TestResult
{
    let _entered = Runtime::new().enter();
    let draft = signal(String::new());
    let mut ui = component_test().size(400.0, 300.0).build(move || {
        view! {
            <div p=10.0 flex col gap=12.0>
                {composer(draft).material(Material::Surface).placeholder("Reply…").test_id("docked")
                    .leading(view! { <div test_id="attach" size=24.0/> })
                    .leading(view! { <div test_id="also" h=20.0 w=120.0/> })}
                <composer draft=draft read_only="Only admins can post in #releases" test_id="locked"/>
            </div>
        }
    });
    ui.run(0.3);
    let (input, also, attach) = (
        ui.rect_of("docked-input")?,
        ui.rect_of("also")?,
        ui.rect_of("attach")?,
    );
    assert!(
        attach.origin.y >= input.max().y && also.origin.x >= attach.max().x,
        "extras line up in the bar beneath the text"
    );
    let (docked, locked) = (ui.rect_of("docked")?, ui.rect_of("locked")?);
    assert!(
        (docked.size.height - locked.size.height).abs() <= 2.0,
        "a read-only composer is as tall as an idle one: {} and {}",
        docked.size.height,
        locked.size.height
    );
    assert!(
        ui.text_bounds("Only admins can post in #releases")
            .is_some()
    );
    assert!(
        ui.bounds_of("locked-input").is_none(),
        "a read-only composer has no input"
    );
    Ok(())
}
