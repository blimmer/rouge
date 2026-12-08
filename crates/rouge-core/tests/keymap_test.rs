use rouge_core::testing::{TestResult, TestUiBuilder};
use rouge_core::{Chord, Key, Modifiers, Styled, div, set_apple, text, use_binding};
use rouge_reactive::signal;

#[rouge_core::test]
fn binding_queries_follow_focus_and_ignore_shadowed_chords() -> TestResult {
    let save = Chord::parse("cmd-s")?;
    let local = Chord::parse("cmd-p")?;
    let (mut ui, (binding, close)) = TestUiBuilder::default().build_with(|| {
        let binding = use_binding::<Save>();
        let close = use_binding::<Close>();
        let label = text(move || binding.get().map_or(String::new(), |chord| chord.display()));
        let view = div()
            .size_full()
            .bind_key(save.clone(), Save)
            .on_action(|_: &Save| {})
            .on_action(|_: &Close| {})
            .child(
                div()
                    .test_id("local")
                    .h(25.0)
                    .focusable()
                    .bind_key(local.clone(), Save),
            )
            .child(
                div()
                    .test_id("shadow")
                    .h(25.0)
                    .focusable()
                    .bind_key(save.clone(), Close),
            )
            .child(label);
        (view, (binding, close))
    });
    assert_eq!(binding.get(), Some(save));
    ui.click_on("local")?;
    assert_eq!(binding.get(), Some(local));
    ui.click_on("shadow")?;
    assert_eq!(binding.get(), None);
    assert!(close.get().is_some());
    Ok(())
}

#[rouge_core::test]
fn dispatch_action_uses_the_deepest_handler_without_requiring_a_binding() -> TestResult {
    let seen = signal(0);
    let (mut ui, missing) = TestUiBuilder::default().build_with(|| {
        let binding = use_binding::<Save>();
        (
            div()
                .size_full()
                .on_action(move |_: &Save| seen.set(1))
                .child(
                    div()
                        .test_id("local")
                        .size(30.0)
                        .focusable()
                        .on_action(move |_: &Save| seen.set(2)),
                ),
            binding,
        )
    });
    assert_eq!(missing.get(), None);
    assert!(ui.dispatch_action(Save));
    assert_eq!(seen.get(), 1);
    ui.click_on("local")?;
    assert!(ui.dispatch_action(Save));
    assert_eq!(seen.get(), 2);
    assert!(!ui.dispatch_action(Close));
    Ok(())
}

#[test]
fn command_aliases_and_labels_follow_the_apple_flag() -> TestResult {
    for (apple, command, label, shifted) in [
        (true, Modifiers::META, "⌘S", "⇧⌘S"),
        (false, Modifiers::CTRL, "Ctrl+S", "Ctrl+Shift+S"),
    ] {
        set_apple(apple);
        let chord = Chord::parse("secondary-s")?;
        assert_eq!(chord, Chord::new(Key::character("s"), command));
        assert_eq!(chord, Chord::parse("cmd-s")?);
        assert_eq!(chord.display(), label);
        assert_eq!(Chord::parse("secondary-shift-s")?.display(), shifted);
    }
    Ok(())
}

struct Save;
struct Close;
