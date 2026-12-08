use rouge::core::{Role, Styled, View, div, dynamic, input, is_compact, text, view};
use rouge::reactive::signal;
use rouge::widgets::tokens::Space;
use rouge::widgets::{
    ButtonVariant, ControlSize, IconName, NoticeTone, Slotted, UiStyles, badge, button, checkbox,
    icon_button, list_row, nav_bar, notification, pane, popover, progress, slider, spinner,
    split_view, tabs, text_input, toggle,
};
use rouge_stories::{Controls, Stories, StoriesError};

fn main() -> Result<(), StoriesError> {
    stories().run()
}

fn stories() -> Stories {
    Stories::new()
        .title("Rouge widgets")
        .story("Buttons/Button", a_button)
        .play("click save\nexpect text save \"Save\"")
        .story("Buttons/Sizes", sizes)
        .story("Inputs/Toggle", a_toggle)
        .story("Inputs/Checkbox", a_checkbox)
        .story("Inputs/Text input", an_input)
        .story("Inputs/Slider", a_slider)
        .story("Feedback/Badge", a_badge)
        .story("Feedback/Notification", a_notification)
        .story("Feedback/Progress", a_progress)
        .story("Feedback/Spinner", |_| spinner())
        .story("Overlays/Popover", a_popover)
        .play("click open\nexpect text popover-body \"Opens beside its trigger.\"")
        .story("Navigation/Tabs", some_tabs)
        .story("Layout/Presentation", a_presentation)
        .story("Layout/Split view", a_split_view)
}

fn a_button(controls: Controls) -> impl View {
    let label = controls.text("label", "Save");
    let variant = controls.choice(
        "variant",
        [
            ButtonVariant::Primary,
            ButtonVariant::Secondary,
            ButtonVariant::Ghost,
            ButtonVariant::Destructive,
        ],
        ButtonVariant::Primary,
    );
    let disabled = controls.bool("disabled", false);
    let loading = controls.bool("loading", false);
    let click = controls.action("click");
    dynamic(move || {
        button(label)
            .variant(variant.get())
            .disabled(disabled)
            .loading(loading)
            .test_id("save")
            .on_click(click)
    })
}

fn sizes(controls: Controls) -> impl View {
    let label = controls.text("label", "Publish");
    let sizes = [ControlSize::Small, ControlSize::Medium, ControlSize::Large];
    let buttons = sizes.map(|size| button(label).control_size(size));
    div().flex().items_center().gap(Space::X3).children(buttons)
}

fn a_toggle(controls: Controls) -> impl View {
    let checked = controls.bool("checked", true);
    let disabled = controls.bool("disabled", false);
    toggle(checked)
        .disabled(disabled)
        .access_label("Notifications")
        .test_id("toggle")
}

fn a_checkbox(controls: Controls) -> impl View {
    let checked = controls.bool("checked", false);
    let disabled = controls.bool("disabled", false);
    checkbox(checked)
        .disabled(disabled)
        .access_label("Accept the terms")
        .test_id("checkbox")
}

fn an_input(controls: Controls) -> impl View {
    let value = controls.text("value", "");
    let placeholder = controls.text("placeholder", "Search the docs");
    dynamic(move || {
        text_input(value)
            .placeholder(placeholder.get())
            .access_label("Search")
            .test_id("input")
            .w(280.0)
    })
}

fn a_slider(controls: Controls) -> impl View {
    let value = controls.number("value", 0.4, 0.0..=1.0);
    slider(value)
        .access_label("Volume")
        .test_id("slider")
        .w(280.0)
}

fn a_badge(controls: Controls) -> impl View {
    let label = controls.text("label", "Beta");
    let tone = controls.choice(
        "tone",
        [
            NoticeTone::Neutral,
            NoticeTone::Info,
            NoticeTone::Positive,
            NoticeTone::Warning,
            NoticeTone::Error,
        ],
        NoticeTone::Info,
    );
    dynamic(move || badge(label.get(), tone.get()))
}

fn a_notification(controls: Controls) -> impl View {
    let message = controls.text("message", "Your changes are saved.");
    let titled = controls.bool("titled", true);
    dynamic(move || {
        let title = titled.get().then(|| "Saved".to_owned());
        notification(message.get(), NoticeTone::Positive, title).w(320.0)
    })
}

fn a_progress(controls: Controls) -> impl View {
    let value = controls.number("value", 0.6, 0.0..=1.0);
    progress(value).w(280.0)
}

fn a_popover(_: Controls) -> impl View {
    let trigger = button("Open")
        .variant(ButtonVariant::Secondary)
        .test_id("open");
    popover(signal(false), trigger, || {
        text("Opens beside its trigger.")
            .body()
            .primary()
            .p(Space::X4)
            .test_id("popover-body")
    })
}

fn some_tabs(_: Controls) -> impl View {
    tabs(signal(0))
        .tab("Overview", || {
            text("An overview.").body().primary().p(Space::X4)
        })
        .tab("Activity", || {
            text("Recent activity.").body().primary().p(Space::X4)
        })
        .w(360.0)
        .h(160.0)
}

fn a_split_view(_: Controls) -> impl View {
    let (channels, thread) = (signal(false), signal(false));
    let sidebar = move || {
        let rows = ["general", "design", "releases"].map(|name| {
            view! {
                <list_row on_click={move || channels.set(false)}>
                    <text body primary truncate>{format!("# {name}")}</text>
                </list_row>
            }
        });
        view! {
            <div size_full flex col bg=Role::Chrome>
                <nav_bar title="Channels"/>
                <div flex col p=Space::X2 compact:p=Space::X1>{..rows}</div>
            </div>
        }
    };
    let feed = move || {
        view! {
            <div size_full flex col>
                <nav_bar title="# general"/>
                <div flex col flex_1 gap=Space::X3 p=Space::X6 compact:p=Space::X3>
                    <text body primary>"The panes sit side by side while they fit, and take turns when they do not."</text>
                    <button label="Open thread" test_id="open-thread" on_click={move || thread.set(true)}/>
                </div>
            </div>
        }
    };
    let replies = move || {
        let close =
            icon_button(IconName::X, "Close thread".to_owned()).on_click(move || thread.set(false));
        view! {
            <div size_full flex col bg=Role::Chrome>
                <nav_bar title="Thread" trailing=close/>
                <div p=Space::X4 compact:p=Space::X3><text body secondary>"Two replies"</text></div>
            </div>
        }
    };
    split_view(feed)
        .leading(
            pane(signal(240.0), sidebar)
                .min_size(200.0)
                .max_size(320.0)
                .presented(channels)
                .test_id("channels"),
        )
        .trailing(
            pane(signal(320.0), replies)
                .min_size(280.0)
                .open(thread)
                .test_id("thread"),
        )
        .test_id("split")
}

fn a_presentation(_: Controls) -> impl View {
    let (input, compact) = (input(), is_compact());
    text(move || {
        let width = if compact.get() { "Compact" } else { "Regular" };
        format!("{:?}, {}", input.get(), width)
    })
    .title()
    .primary()
    .test_id("presentation")
}
