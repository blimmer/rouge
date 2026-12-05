use rouge_core::access::Role as AccessRole;
use rouge_core::testing::{TestResult, counter};
use rouge_core::view;
use rouge_core::{Point, Styled, View, div};
use rouge_markdown::{MentionSyntax, RichText};
use rouge_reactive::{Signal, signal};
use rouge_widgets::testing::component_test;
use rouge_widgets::tokens::MotionScale;
use rouge_widgets::{ComposerDraft, ComposerMessage, Material, PickerItem, Trigger, composer};
use std::ops::Range;

#[rouge_core::test]
fn a_composer_sends_on_enter_or_its_button_and_turns_into_stop_while_busy() -> TestResult {
    let (draft, busy, sent) = (
        ComposerDraft::new(RichText::new()),
        signal(false),
        signal(Vec::new()),
    );
    let (stops, stop) = counter();
    let mut ui = component_test().size(400.0, 200.0).build(move || {
        view! {
            <div p=10.0 pt=60.0>
                <composer draft=draft test_id="composer" placeholder="Message #design-system" busy=busy
                     on_send={recorder(sent)}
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
    assert_eq!(draft.markdown(), "", "and clears it");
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
    assert_eq!(draft.markdown(), "again", "and the draft is kept");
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

#[rouge_core::test]
fn typing_a_trigger_opens_matching_completions_that_arrows_and_enter_choose_from() -> TestResult {
    let (draft, sent) = (
        ComposerDraft::new(RichText::new()),
        signal(Vec::<String>::new()),
    );
    let mut ui = component_test().size(480.0, 400.0).build(move || {
        let people = Trigger::new('@', || {
            ["Priya Nair", "Tom Lindqvist", "Maya Okafor"]
                .map(|name| PickerItem::new(format!("@{name}"), name))
                .into()
        });
        view! {
            <div p=10.0 pt=300.0>
                <composer draft=draft test_id="composer" completions=[people, Trigger::emoji()]
                     on_send={recorder(sent)} w=440.0/>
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
        draft.markdown(),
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
        draft.markdown(),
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
        draft.markdown().ends_with("🎉 "),
        "emoji complete to the glyph: {}",
        draft.markdown()
    );
    ui.press("enter");
    assert_eq!(sent.get().len(), 1);
    Ok(())
}

#[rouge_core::test]
fn the_formatting_toolbar_opens_on_demand_and_formats_the_selection() -> TestResult {
    let draft = ComposerDraft::new(RichText::new());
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
    assert_eq!(draft.markdown(), "ship **it**");
    assert!(
        ui.text_bounds("ship **it**").is_none(),
        "the field shows formatting, not markdown"
    );
    ui.click_on("composer-tool-quote")?;
    assert_eq!(draft.markdown(), "> ship **it**");
    ui.click_on("composer-tool-bold")?;
    assert_eq!(
        draft.markdown(),
        "> ship it",
        "a second click takes the style off"
    );
    ui.access_node(AccessRole::Button, "Strikethrough")?;
    Ok(())
}

#[rouge_core::test]
fn typed_markdown_and_shortcuts_become_formatting_that_sends_as_markdown() -> TestResult {
    let (draft, sent) = (
        ComposerDraft::new(RichText::new()),
        signal(Vec::<String>::new()),
    );
    let mut ui = component_test().size(480.0, 200.0).build(move || {
        view! {
            <div p=10.0 pt=40.0>
                <composer draft=draft test_id="composer" w=440.0
                     on_send={recorder(sent)}/>
            </div>
        }
    });
    ui.click_on("composer-input")?;
    ui.type_text("say **hi** to 2*3*4 ");
    assert_eq!(draft.markdown(), "say **hi** to 2\\*3\\*4 ");
    ui.press("cmd-i");
    ui.type_text("now");
    ui.press("cmd-i");
    ui.type_text(" ok");
    assert_eq!(draft.markdown(), "say **hi** to 2\\*3\\*4 _now_ ok");
    ui.press("cmd-z");
    assert_eq!(
        draft.markdown(),
        "say **hi**",
        "undo takes back the last words"
    );
    ui.press("cmd-z");
    assert_eq!(
        draft.markdown(),
        "say \\*\\*hi\\*\\*",
        "and then the conversion, leaving the typed markdown"
    );
    ui.press("enter");
    assert_eq!(sent.get(), ["say \\*\\*hi\\*\\*"]);
    Ok(())
}

#[rouge_core::test]
fn a_chosen_mention_is_one_styled_token_that_sends_as_the_hosts_syntax() -> TestResult {
    let rich = RichText::new().mentions(Tokens);
    let (draft, sent) = (ComposerDraft::new(rich), signal(Vec::<String>::new()));
    let mut ui = component_test().size(480.0, 400.0).build(move || {
        let people = Trigger::mentions('@', || {
            [("U1", "Priya Nair"), ("U2", "Maya Okafor")]
                .map(|(id, name)| PickerItem::new(id, name))
                .into()
        });
        view! {
            <div p=10.0 pt=300.0>
                <composer draft=draft test_id="composer" completions=[people]
                     on_send={recorder(sent)} w=440.0/>
            </div>
        }
    });
    ui.click_on("composer-input")?;
    ui.type_text("hi @may");
    ui.run(0.3);
    ui.press("enter");
    ui.run(0.3);
    assert_eq!(draft.markdown(), "hi <@U2> ");
    ui.press("backspace backspace");
    assert_eq!(
        draft.markdown(),
        "hi ",
        "backspace into a mention removes all of it"
    );
    ui.type_text("@pri");
    ui.run(0.3);
    ui.press("tab");
    ui.run(0.3);
    ui.press("enter");
    assert_eq!(sent.get(), ["hi <@U1>"]);
    Ok(())
}

#[rouge_core::test]
fn a_draft_loads_from_markdown_and_links_wrap_the_selection() -> TestResult {
    let draft = ComposerDraft::from_markdown(RichText::new(), "- first\n- second")?;
    let mut ui = component_test().size(480.0, 240.0).build(move || {
        view! {
            <div p=10.0 pt=40.0>
                <composer draft=draft test_id="composer" w=440.0/>
            </div>
        }
    });
    ui.run(0.3);
    assert!(ui.text_bounds("first").is_some() && ui.text_bounds("•").is_some());
    ui.click_on("composer-input")?;
    draft.set_markdown("see docs")?;
    ui.run(0.1);
    ui.press("cmd-a");
    ui.press("cmd-k");
    ui.run(0.3);
    ui.type_text("https://example.com");
    ui.press("enter");
    ui.run(0.3);
    assert_eq!(draft.markdown(), "[see docs](https://example.com)");
    Ok(())
}

#[rouge_core::test]
fn a_docked_composer_keeps_its_extras_in_the_bar_and_a_read_only_one_explains_itself() -> TestResult
{
    let draft = ComposerDraft::new(RichText::new());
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

#[rouge_core::test]
fn a_sent_draft_lifts_off_the_field_and_then_is_gone() -> TestResult {
    let draft = ComposerDraft::new(RichText::new());
    let mut ui = component_test()
        .size(400.0, 200.0)
        .build(move || bare_composer(draft));
    ui.click_on("composer-input")?;
    ui.type_text("lifting off");
    ui.press("enter");
    assert_eq!(draft.markdown(), "", "the draft clears at once");
    assert!(
        ui.text_bounds("lifting off").is_some(),
        "the sent text lifts off the field"
    );
    ui.run(0.5);
    assert!(
        ui.text_bounds("lifting off").is_none(),
        "and is gone once it has risen"
    );
    Ok(())
}

#[rouge_core::test]
fn without_motion_a_sent_draft_leaves_at_once() -> TestResult {
    let draft = ComposerDraft::new(RichText::new());
    let mut ui = component_test().size(400.0, 200.0).build(move || {
        MotionScale::None.provide();
        bare_composer(draft)
    });
    ui.click_on("composer-input")?;
    ui.type_text("lifting off");
    ui.press("enter");
    assert!(ui.text_bounds("lifting off").is_none());
    Ok(())
}

#[rouge_core::test]
fn the_send_button_is_a_ghost_until_there_is_something_to_send_and_stays_lit_while_it_sends()
-> TestResult {
    let draft = ComposerDraft::new(RichText::new());
    let mut ui = component_test()
        .size(400.0, 200.0)
        .build(move || bare_composer(draft));
    ui.run(0.5);
    let send = ui
        .outline()
        .find("composer-send")
        .cloned()
        .ok_or("a send button")?;
    assert!(send.disabled, "an empty draft has nothing to send");
    assert_eq!(send.label.as_deref(), Some("Send"));
    let rim = Point::new(
        send.bounds.center().x + send.bounds.size.width * 0.36,
        send.bounds.center().y,
    );
    let ghost = ui.pixel(rim.x as u32, rim.y as u32)?;

    ui.click_on("composer-input")?;
    ui.type_text("hello");
    ui.run(0.5);
    let ready = ui
        .outline()
        .find("composer-send")
        .cloned()
        .ok_or("a send button")?;
    assert!(!ready.disabled);
    let lit = ui.pixel(rim.x as u32, rim.y as u32)?;
    assert_ne!(lit, ghost, "a draft fills the button");

    ui.press("enter");
    ui.advance(0.1);
    assert_eq!(draft.markdown(), "");
    assert_ne!(
        ui.pixel(rim.x as u32, rim.y as u32)?,
        ghost,
        "it stays lit as the message leaves"
    );
    ui.run(1.0);
    assert_eq!(
        ui.pixel(rim.x as u32, rim.y as u32)?,
        ghost,
        "and settles back to a ghost"
    );
    Ok(())
}

#[rouge_core::test]
fn a_busy_composer_without_a_stop_handler_shows_a_stop_button_it_cannot_press() -> TestResult {
    let (draft, busy) = (ComposerDraft::new(RichText::new()), signal(false));
    let mut ui = component_test().size(400.0, 200.0).build(move || {
        view! {
            <div p=10.0 pt=60.0>
                <composer draft=draft test_id="composer" busy=busy w=360.0/>
            </div>
        }
    });
    busy.set(true);
    ui.run(0.5);
    let stop = ui
        .outline()
        .find("composer-stop")
        .cloned()
        .ok_or("a stop button")?;
    assert!(stop.disabled);
    assert_eq!(stop.label.as_deref(), Some("Stop"));
    ui.hover_on("composer-stop")?;
    assert!(
        ui.wait_until(|ui| ui.text_bounds("Stop").is_some()),
        "its tooltip names what it does"
    );
    Ok(())
}

#[rouge_core::test]
fn a_draft_takes_a_whole_document_from_another() -> TestResult {
    let source = ComposerDraft::from_markdown(RichText::new(), "- one\n- **two**")?;
    let copy = ComposerDraft::new(RichText::new());
    let document = source
        .editor()
        .with_untracked(|model| model.document().clone());
    copy.set_document(&document)?;
    assert_eq!(copy.markdown(), source.markdown());
    Ok(())
}

fn recorder(sent: Signal<Vec<String>>) -> impl Fn(ComposerMessage) + 'static {
    move |said: ComposerMessage| sent.update(|sent| sent.push(said.markdown()))
}

#[derive(Debug)]
struct Tokens;

impl MentionSyntax for Tokens {
    fn write(&self, id: &str, _label: &str) -> String {
        format!("<@{id}>")
    }

    fn find(&self, text: &str) -> Option<(Range<usize>, String)> {
        let start = text.find("<@")?;
        let end = start + text[start..].find('>')? + 1;
        Some((start..end, text[start + 2..end - 1].to_owned()))
    }
}

fn bare_composer(draft: ComposerDraft) -> impl View {
    view! {
        <div p=10.0 pt=60.0>
            <composer draft=draft test_id="composer" placeholder="Message" w=360.0/>
        </div>
    }
}
