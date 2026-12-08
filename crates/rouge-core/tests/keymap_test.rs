use rouge_core::testing::{TestResult, TestUiBuilder};
use rouge_core::{
    Chord, Key, KeyConvention, Modifiers, Styled, div, key_convention, text, use_binding,
};
use rouge_reactive::signal;

#[rouge_core::test]
fn binding_queries_follow_focus_and_ignore_shadowed_chords() -> TestResult {
    let save = Chord::parse("cmd-s")?;
    let local = Chord::parse("cmd-p")?;
    let (mut ui, (binding, close)) = TestUiBuilder::default().build_with(|| {
        let binding = use_binding::<Save>();
        let close = use_binding::<Close>();
        let convention = key_convention();
        let label = text(move || {
            binding
                .get()
                .map_or(String::new(), |chord| chord.display(convention))
        });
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
fn command_aliases_and_labels_follow_the_key_convention() -> TestResult {
    let command = Chord::parse("secondary-s")?;
    assert_eq!(command, Chord::new(Key::character("s"), Modifiers::COMMAND));
    assert_eq!(command, Chord::parse("cmd-s")?);
    let shifted = Chord::parse("secondary-shift-s")?;
    for (convention, label, shifted_label) in [
        (KeyConvention::Apple, "⌘S", "⇧⌘S"),
        (KeyConvention::Standard, "Ctrl+S", "Ctrl+Shift+S"),
    ] {
        assert_eq!(command.display(convention), label);
        assert_eq!(shifted.display(convention), shifted_label);
    }
    Ok(())
}

#[rouge_core::test]
fn command_bindings_fire_on_the_key_the_convention_names() -> TestResult {
    for (convention, fires, ignored) in [
        (KeyConvention::Apple, "meta-s", "ctrl-s"),
        (KeyConvention::Standard, "ctrl-s", "meta-s"),
    ] {
        let saved = signal(0);
        let mut ui = TestUiBuilder::default()
            .convention(convention)
            .build(move || {
                div()
                    .size_full()
                    .bind_key("cmd-s", Save)
                    .on_action(move |_: &Save| saved.update(|count| *count += 1))
            });
        ui.press(ignored);
        assert_eq!(saved.get(), 0, "`{ignored}` with {convention:?}");
        ui.press(fires);
        assert_eq!(saved.get(), 1, "`{fires}` with {convention:?}");
    }
    Ok(())
}

struct Save;
struct Close;
