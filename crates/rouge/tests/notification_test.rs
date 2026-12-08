#![cfg(all(feature = "notifications", not(target_arch = "wasm32")))]

use rouge::core::testing::{TestResult, TestUi, TestUiBuilder};
use rouge::notification::{MemoryNotifier, Shown, provide_notifier};
use rouge::prelude::*;
use std::rc::Rc;

#[rouge::test]
fn a_notification_is_shown_with_its_title_and_body() -> TestResult {
    let notifier = MemoryNotifier::default();
    let (mut ui, _chat) = chat(Some(notifier.clone()));
    ui.click_on("mention")?;
    assert_eq!(
        notifier.shown(),
        vec![Shown {
            title: "Ada in #general".into(),
            body: "ship it".into(),
        }]
    );
    Ok(())
}

#[rouge::test]
fn clicking_a_notification_focuses_the_window_and_runs_its_handler() -> TestResult {
    let notifier = MemoryNotifier::default();
    let (mut ui, chat) = chat(Some(notifier.clone()));
    ui.click_on("mention")?;
    ui.set_focused(false);
    assert!(notifier.click(0));
    ui.advance(0.0);
    assert_eq!(chat.opened.get_untracked(), Some("general"));
    assert!(chat.focused.get_untracked());
    Ok(())
}

#[rouge::test]
fn a_notification_that_is_not_clicked_leaves_the_window_alone() -> TestResult {
    let notifier = MemoryNotifier::default();
    let (mut ui, chat) = chat(Some(notifier.clone()));
    ui.click_on("mention")?;
    ui.set_focused(false);
    ui.advance(1.0);
    assert_eq!(chat.opened.get_untracked(), None);
    assert!(!chat.focused.get_untracked());
    assert!(!notifier.click(1));
    Ok(())
}

#[rouge::test]
fn a_notification_without_a_notifier_is_dropped() -> TestResult {
    let (mut ui, chat) = chat(None);
    ui.click_on("mention")?;
    ui.advance(0.0);
    assert_eq!(chat.opened.get_untracked(), None);
    Ok(())
}

struct Chat {
    opened: Signal<Option<&'static str>>,
    focused: ReadSignal<bool>,
}

fn chat(notifier: Option<MemoryNotifier>) -> (TestUi, Chat) {
    let (mut ui, chat) = TestUiBuilder::default().build_with(move || {
        if let Some(notifier) = notifier {
            provide_notifier(Rc::new(notifier));
        }
        let opened = signal(None);
        let chat = Chat {
            opened,
            focused: window_focused(),
        };
        (mention(opened), chat)
    });
    ui.advance(0.0);
    (ui, chat)
}

fn mention(opened: Signal<Option<&'static str>>) -> impl View {
    button("Mention")
        .on_click(move || {
            notify(
                Notification::new("Ada in #general", "ship it")
                    .on_click(move || opened.set(Some("general"))),
            );
        })
        .test_id("mention")
}
