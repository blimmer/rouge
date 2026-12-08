use rouge_core::testing::{TestResult, TestUiBuilder};
use rouge_core::{
    Appearance, EditAction, KeyConvention, Menu, MenuItem, Point, Styled, WindowCommand,
    appearance, div, editable, route, window_focused, window_handle,
};
use rouge_reactive::signal;

#[rouge_core::test]
fn appearance_and_title_are_reactive_and_window_commands_are_owned_by_each_ui() {
    let (mut ui, (window, appearance)) =
        TestUiBuilder::default().build_with(|| (div(), (window_handle(), appearance())));
    assert_eq!(appearance.get(), Appearance::Light);
    ui.set_appearance(Appearance::Dark);
    assert_eq!(appearance.get(), Appearance::Dark);
    window.set_title("Diff");
    window.minimize();
    window.zoom();
    assert_eq!(window.title().get(), "Diff");
    assert!(
        matches!(&ui.take_window_commands()[..], [WindowCommand::SetTitle(title), WindowCommand::Minimize, WindowCommand::Zoom] if title == "Diff")
    );
    assert!(ui.take_window_commands().is_empty());
    drop(ui);
    window.set_title("disposed");
    window.close();
}

#[rouge_core::test]
fn the_root_view_reads_the_system_appearance_while_it_is_built() {
    let (_ui, seen) = TestUiBuilder::default()
        .appearance(Appearance::Dark)
        .build_with(|| (div(), appearance().get_untracked()));
    assert_eq!(seen, Appearance::Dark);
}

#[rouge_core::test]
fn shared_menu_actions_reach_the_focused_editor() -> TestResult {
    let value = signal("selected".to_owned());
    let mut ui = TestUiBuilder::default().build(|| editable(value).w(180.0));
    ui.click(Point::new(15.0, 10.0));
    assert!(MenuItem::action("Select All", EditAction::SelectAll).dispatch(&mut ui));
    ui.type_text("replacement");
    assert_eq!(value.get(), "replacement");
    assert!(!MenuItem::Separator.dispatch(&mut ui));
    assert!(!MenuItem::label("Edit").dispatch(&mut ui));
    Ok(())
}

#[rouge_core::test]
fn menu_callbacks_run_in_the_dispatching_windows_scope() -> TestResult {
    let mut ui = TestUiBuilder::default().build(div);
    let mut other = TestUiBuilder::default().build(div);
    let callback = MenuItem::callback("Rename", || window_handle().set_title("callback"));
    assert!(callback.dispatch(&mut ui));
    assert!(
        matches!(&ui.take_window_commands()[..], [WindowCommand::SetTitle(title)] if title == "callback")
    );
    assert!(other.take_window_commands().is_empty());
    assert!(callback.dispatch(&mut other));
    assert!(
        matches!(&other.take_window_commands()[..], [WindowCommand::SetTitle(title)] if title == "callback")
    );
    assert!(ui.take_window_commands().is_empty());
    Ok(())
}

#[rouge_core::test]
fn app_menu_shortcuts_built_before_a_window_follow_that_windows_convention() -> TestResult {
    let menus = vec![Menu::app("Demo", Vec::new())];
    let Some(MenuItem::Item {
        shortcut: Some(quit),
        ..
    }) = menus[0].items.last()
    else {
        return Err("the app menu has no quit shortcut".into());
    };
    for (convention, quits, ignored, label) in [
        (KeyConvention::Apple, "meta-q", "ctrl-q", "⌘Q"),
        (KeyConvention::Standard, "ctrl-q", "meta-q", "Ctrl+Q"),
    ] {
        let mut ui = TestUiBuilder::default()
            .convention(convention)
            .menus(menus.clone())
            .build(div);
        assert_eq!(quit.display(ui.convention()), label);
        ui.press(ignored);
        assert!(
            ui.take_window_commands().is_empty(),
            "`{ignored}` with {convention:?}"
        );
        ui.press(quits);
        assert!(
            matches!(&ui.take_window_commands()[..], [WindowCommand::Quit]),
            "`{quits}` with {convention:?}"
        );
    }
    Ok(())
}

#[rouge_core::test]
fn window_focus_is_reactive_and_focusing_is_a_window_command() {
    let (mut ui, (window, focused)) =
        TestUiBuilder::default().build_with(|| (div(), (window_handle(), window_focused())));
    assert!(focused.get());
    ui.set_focused(false);
    assert!(!focused.get());
    window.focus();
    assert!(matches!(
        &ui.take_window_commands()[..],
        [WindowCommand::Focus]
    ));
    ui.set_focused(true);
    assert!(focused.get());
}

#[rouge_core::test]
fn dispatching_an_action_reaches_the_focused_handlers_through_the_window() {
    let pings = signal(0);
    let (mut ui, window) = TestUiBuilder::default().build_with(move || {
        let root = div().on_action(move |_: &Ping| pings.update(|pings| *pings += 1));
        (root, window_handle())
    });
    window.dispatch_action(Ping);
    ui.advance(0.0);
    assert_eq!(pings.get(), 1);
}

#[derive(Clone, Copy)]
struct Ping;

#[rouge_core::test]
fn the_route_follows_the_host_and_navigation_is_sent_to_it() {
    let (mut ui, (route, handle)) =
        TestUiBuilder::default().build_with(|| (div(), (route(), window_handle())));
    assert_eq!(route.get_untracked(), "");
    ui.set_route("/active");
    assert_eq!(route.get_untracked(), "/active");
    assert!(
        ui.take_window_commands().is_empty(),
        "a host route is not echoed back"
    );
    handle.navigate("/completed");
    assert_eq!(route.get_untracked(), "/completed");
    assert!(
        matches!(&ui.take_window_commands()[..], [WindowCommand::Navigate(path)] if path == "/completed")
    );
    handle.navigate("/completed");
    assert!(ui.take_window_commands().is_empty());
}
