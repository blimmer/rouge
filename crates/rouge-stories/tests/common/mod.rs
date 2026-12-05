use rouge::core::testing::{TestResult, TestUi};
use rouge::core::{Fill, Role, Styled, Theme, View, div, dynamic, input, is_compact, text};
use rouge::reactive::signal;
use rouge::widgets::testing::component_test;
use rouge::widgets::{ButtonVariant, button};
use rouge_stories::{Controls, Stories, Workbench};

pub(crate) fn sample() -> Stories {
    Stories::new()
        .title("Sample")
        .story("Buttons/Counter", counter)
        .play("click count\nexpect text count \"Count 1\"")
        .story("Buttons/Plain", |_| button("Plain").test_id("plain"))
        .story("Layout/Presentation", presented)
        .story("Canvas", canvas)
}

pub(crate) fn open(stories: Stories) -> TestUi {
    show(stories.workbench(), (1280.0, 832.0))
}

pub(crate) fn show(view: Workbench, (width, height): (f32, f32)) -> TestUi {
    let mut ui = component_test().size(width, height).build(move || view);
    ui.run(1.0);
    ui
}

pub(crate) fn plays(ui: &mut TestUi, script: &str) -> TestResult {
    let transcript = ui.run_script(script);
    let failed = transcript.entries.iter().find_map(|entry| {
        let error = entry.error.as_ref()?;
        Some(format!("`{}`: {error}", entry.step))
    });
    failed.map_or(Ok(()), |failed| Err(failed.into()))
}

fn counter(controls: Controls) -> impl View {
    let count = signal(0);
    let label = controls.text("label", "Count");
    let variants = [ButtonVariant::Primary, ButtonVariant::Secondary];
    let variant = controls.choice("variant", variants, ButtonVariant::Primary);
    let disabled = controls.bool("disabled", false);
    let pressed = controls.action("pressed");
    let counter = button(move || format!("{} {}", label.get(), count.get()))
        .disabled(disabled)
        .test_id("count")
        .on_click(move || {
            count.update(|count| *count += 1);
            pressed.call();
        });
    let chosen = dynamic(move || text(format!("{:?}", variant.get())).test_id("variant"));
    div()
        .flex()
        .col()
        .items_center()
        .child(counter)
        .child(chosen)
}

fn presented(_: Controls) -> impl View {
    let (input, compact) = (input(), is_compact());
    text(move || {
        let width = if compact.get() { "Compact" } else { "Regular" };
        format!("{:?} {}", input.get(), width)
    })
    .test_id("presentation")
}

fn canvas(_: Controls) -> impl View {
    let theme = Theme::current();
    text(move || format!("{:?}", theme.resolve(Fill::Role(Role::Canvas)))).test_id("canvas")
}
