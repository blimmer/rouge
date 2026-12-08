use crate::common::builder;
use rouge_core::testing::{TestError, TestResult, TestUi, WHITE, assert_near};
use rouge_core::view;
use rouge_core::{
    Color, InputKind, Point, PointerButton, Role, Scrollable, Styled, UiPalette, Wake, div, scroll,
    scroll_handle, text, virtual_list,
};
use rouge_reactive::{Runtime, keyed_list, signal};
use rouge_widgets::testing::component_test;
use rouge_widgets::tokens::{Hold, UNIT};
use rouge_widgets::{
    ButtonVariant, Fade, MenuItem, PickerItem, Slotted, button, context_menu, edge_fade,
    picker_list, popover, scroll_view, segment, segmented_control, sortable, tabs,
    vertical_scrollbar,
};

#[rouge_core::test]
fn two_axis_thumbs_capture_drags_and_tracks_jump_without_cross_axis_changes() -> TestResult {
    let handle = scroll_handle();
    let mut ui = builder().build(move || {
        scroll_view(scroll().child(div().w(400.0).h(400.0)))
            .scroll_handle(handle)
            .w(100.0)
            .h(100.0)
    });
    ui.advance(0.0);
    ui.drag_on("scroll-thumb-vertical", Point::new(95.0, 50.0))?;
    ui.advance(0.0);
    assert!((handle.offset().y - 150.0).abs() < 1.0);
    assert_eq!(handle.offset().x, 0.0);
    ui.drag_on("scroll-thumb-horizontal", Point::new(900.0, 180.0))?;
    ui.advance(0.0);
    assert_eq!(handle.offset().x, 300.0);
    assert!((handle.offset().y - 150.0).abs() < 1.0);
    ui.click(Point::new(95.0, 80.0));
    ui.advance(0.0);
    assert!((handle.offset().y - 282.35).abs() < 0.1);
    ui.pointer_moved(Point::new(95.0, 80.0));
    ui.pointer_down(PointerButton::Primary);
    ui.pointer_moved(Point::new(200.0, -300.0));
    ui.pointer_up(PointerButton::Primary);
    ui.advance(0.0);
    assert_eq!(handle.offset().y, 0.0);
    ui.pointer_moved(Point::new(20.0, 80.0));
    assert_eq!(handle.offset().y, 0.0);
    Ok(())
}

#[rouge_core::test]
fn a_thumb_scrolled_to_the_end_meets_the_bottom_of_its_track() -> TestResult {
    let handle = scroll_handle();
    let mut ui = builder().build(move || {
        scroll_view(scroll().child(div().h(700.0)))
            .scroll_handle(handle)
            .w(100.0)
            .h(150.0)
    });
    ui.advance(0.0);
    handle.scroll_to(Point::new(0.0, f32::MAX));
    ui.advance(0.0);
    let track = ui.rect_of("scroll-track-vertical")?;
    let thumb = ui.rect_of("scroll-thumb-vertical")?;
    assert_eq!(thumb.max().y, track.max().y);
    Ok(())
}

#[test]
fn a_thumb_is_a_whole_number_of_units_long_whatever_the_content() -> TestResult {
    for content in [321.0, 410.0, 450.0, 999.0] {
        let _entered = Runtime::new().enter();
        let mut ui = builder().build(move || {
            scroll_view(scroll().child(div().h(content)))
                .w(100.0)
                .h(150.0)
        });
        ui.advance(0.0);
        let thumb = ui.rect_of("scroll-thumb-vertical")?;
        assert_eq!(
            thumb.size.height % UNIT,
            0.0,
            "{content} of content gives {thumb:?}"
        );
    }
    Ok(())
}

#[rouge_core::test]
fn scroll_view_shows_a_thumb_that_tracks_the_offset_only_when_content_overflows() -> TestResult {
    let mut ui = builder().build(|| {
        div()
            .size_full()
            .flex()
            .child(
                scroll_view(scroll().child(div().h(400.0)))
                    .w(100.0)
                    .h(100.0),
            )
            .child(scroll_view(scroll().child(div().h(50.0))).w(100.0).h(100.0))
    });
    ui.run(0.6);
    let rows = thumb(&mut ui)?;
    assert_eq!(
        (rows.first(), rows.len()),
        (Some(&0), 32),
        "the minimum thumb, at the top"
    );
    let image = ui.render()?;
    assert!(
        (0..100).all(|y| image.pixel(195, y) == WHITE),
        "no thumb without overflow"
    );
    let passes = ui.stats();
    ui.pointer_moved(Point::new(50.0, 50.0));
    ui.scroll(Point::new(0.0, -300.0));
    ui.run(0.6);
    let rows = thumb(&mut ui)?;
    assert_eq!(
        (rows.first(), rows.len()),
        (Some(&68), 32),
        "at the end of its travel"
    );
    assert_eq!(
        ui.stats().layouts,
        passes.layouts,
        "scrolling moves the thumb without layout"
    );
    Ok(())
}

#[rouge_core::test]
fn scroll_view_wraps_a_virtual_list_and_shares_its_scroll_state() -> TestResult {
    let handle = scroll_handle();
    let mut ui = builder().build(move || {
        let rows = virtual_list(|| 100, 20.0, |_| div().size_full());
        scroll_view(rows).scroll_handle(handle).w(100.0).h(100.0)
    });
    ui.run(0.6);
    let rows = thumb(&mut ui)?;
    assert_eq!(
        (rows.first(), rows.len()),
        (Some(&0), 32),
        "the minimum thumb, at the top"
    );
    assert_eq!(handle.extent().content.height, 2000.0);
    handle.scroll_to(Point::new(0.0, 1900.0));
    ui.run(0.6);
    let rows = thumb(&mut ui)?;
    assert_eq!(
        (rows.first(), rows.len()),
        (Some(&68), 32),
        "writing the shared state scrolls the list and moves the thumb"
    );
    Ok(())
}

#[rouge_core::test]
fn overflow_shows_a_thumb_that_tracks_only_its_own_list() -> TestResult {
    let (handle, other) = (scroll_handle(), scroll_handle());
    let mut ui = component_test().size(360.0, 200.0).build(move || {
        let panel = |handle, height| {
            div()
                .relative()
                .w(160.0)
                .h(160.0)
                .child(
                    scroll()
                        .size_full()
                        .scroll_handle(handle)
                        .child(div().h(height)),
                )
                .child(vertical_scrollbar(handle))
        };
        div()
            .flex()
            .child(panel(handle, 900.0))
            .child(panel(other, 60.0))
    });
    assert_eq!(ui.bounds_of_all("scroll-thumb-vertical").len(), 1);
    let thumb = ui.center_of("scroll-thumb-vertical")?;
    ui.click_at(thumb.x, 90.0);
    assert!(handle.offset().y > 0.0);
    ui.drag_on("scroll-thumb-vertical", Point::new(thumb.x, 180.0))?;
    assert!((handle.offset().y - 740.0).abs() < 1.0);
    assert!(other.offset().y.abs() < 0.01);
    Ok(())
}

#[rouge_core::test]
fn pulling_past_the_top_starts_a_refresh_that_the_caller_ends() -> TestResult {
    let refreshing = signal(false);
    let mut ui = component_test()
        .size(300.0, 400.0)
        .input(InputKind::Touch)
        .build(move || {
            view! {
                <scroll_view refresh=refreshing size_full>
                    <scroll>
                        <div h=2000.0/>
                    </scroll>
                </scroll_view>
            }
        });
    ui.swipe(Point::new(150.0, 100.0), Point::new(150.0, 120.0));
    ui.run(2.0);
    assert!(!refreshing.get(), "a short pull springs back");
    assert_eq!(ui.bounds_of("refresh-indicator"), None);
    ui.swipe(Point::new(150.0, 100.0), Point::new(150.0, 300.0));
    assert!(refreshing.get(), "pulled past the threshold");
    ui.run(2.0);
    assert!(
        ui.bounds_of("refresh-spinner").is_some(),
        "the spinner stays while refreshing"
    );
    refreshing.set(false);
    ui.run(2.0);
    assert_eq!(ui.bounds_of("refresh-indicator"), None);
    assert_eq!(ui.compositor_frames(1.0)?, 0, "nothing animates at rest");
    Ok(())
}

#[rouge_core::test]
fn flinging_a_refreshable_scroll_view_leaves_the_ui_thread_asleep() -> TestResult {
    let (refreshing, handle) = (signal(false), scroll_handle());
    let mut ui = component_test()
        .size(300.0, 400.0)
        .input(InputKind::Touch)
        .build(move || {
            view! {
                <scroll_view refresh=refreshing scroll_handle=handle size_full>
                    <scroll>
                        <div h=4000.0/>
                    </scroll>
                </scroll_view>
            }
        });
    ui.swipe_over(Point::new(150.0, 300.0), Point::new(150.0, 100.0), 0.04);
    ui.advance(0.0);
    let start = handle.offset().y;
    let coast = ui.coast(20)?;
    assert_eq!(coast.quiet, 20);
    assert!(handle.offset().y > start + 100.0, "the fling still coasted");
    assert!(!refreshing.get());
    Ok(())
}

#[rouge_core::test]
fn an_edge_fade_veils_its_content_in_the_ground_it_sits_on() -> TestResult {
    let mut ui = component_test().size(100.0, 100.0).build(|| {
        view! {
            <edge_fade top={Fade::new(10.0, 30.0)} bottom={Fade::new(0.0, 20.0)} ground=Role::Chrome size_full>
                <div size_full bg=0x000000/>
            </edge_fade>
        }
    });
    let chrome = UiPalette::light().map(Color::from).chrome.to_rgba8();
    assert_near(ui.pixel(50, 4)?, chrome, "solid inside its clear band");
    assert_eq!(ui.pixel(50, 50)?, [0, 0, 0, 255], "clear past its reach");
    let [red, ..] = ui.pixel(50, 97)?;
    assert!(red > 150, "the bottom edge fades toward the ground too");
    Ok(())
}

#[rouge_core::test]
fn flinging_a_scroll_view_with_controls_and_closed_overlays_runs_in_the_compositor() -> TestResult {
    let (spacer, tab, open, handle) = (
        signal(0.0_f32),
        signal(0usize),
        signal(false),
        scroll_handle(),
    );
    let list = keyed_list(|name: &&'static str| *name);
    list.extend(["A", "B", "C"]);
    let mut ui = component_test()
        .size(320.0, 240.0)
        .input(InputKind::Touch)
        .build(move || {
            let items = vec![PickerItem::new("a", "Alpha"), PickerItem::new("b", "Beta")];
            let menu = vec![MenuItem::action("Copy", || {})];
            let content = view! {
                <div flex col gap=8.0 p=8.0 h=1200.0>
                    <div h={move || spacer.get()}/>
                    <segmented_control test_id="segments">
                        <segment test_id="first" label="First" w=80.0 selected=true on_click={|| {}}/>
                        <segment label="Second" w=80.0 on_click={|| {}}/>
                    </segmented_control>
                    <tabs selected=tab test_id="tabs" tab=("One", || div()) tab=("Two", || div())/>
                    <popover open=open trigger={button("Details").tooltip("More")}>
                        <text>"Inside"</text>
                    </popover>
                    <context_menu items=menu dropdown>
                        <button label="Actions" on_click={|| {}}/>
                    </context_menu>
                    <button label="Delete" variant=ButtonVariant::Destructive confirm=Hold::seconds(1.0) on_click={|| {}}/>
                    <picker_list items=items highlighted=Some(0) on_choose={|_| {}}/>
                    <sortable list=list row={|label, _| view! { <text>{(*label).to_owned()}</text> }}/>
                </div>
            };
            scroll_view(scroll().child(content))
                .scroll_handle(handle)
                .size_full()
        });
    ui.run(0.5);
    let ((), shift) = ui.measure(|_| spacer.set(48.0))?;
    shift.at_most(&[("relayouts", 0), ("patches", 1)])?;
    ui.run(1.5);
    assert_eq!(ui.rect_of("segments-indicator")?, ui.rect_of("first")?);
    assert_eq!(ui.next_frame(), Wake::Idle);
    let ((), fling) =
        ui.measure(|ui| ui.swipe_over(Point::new(100.0, 52.0), Point::new(100.0, 8.0), 0.04))?;
    fling.at_most(&[("relayouts", 0), ("patches", 0)])?;
    assert_eq!(ui.next_frame(), Wake::Idle);
    assert_eq!(ui.rect_of("segments-indicator")?, ui.rect_of("first")?);
    let first_before = ui.rect_of("first")?.origin.y;
    ui.advance(0.5);
    let first_after = ui.rect_of("first")?.origin.y;
    assert!(
        first_after < first_before - 20.0,
        "the fling still coasted in the compositor: {first_before} -> {first_after}"
    );
    assert!(
        handle.offset().y > 20.0,
        "attached handle reads live fling offset without waking the UI"
    );
    let track = ui.rect_of("scroll-track-vertical")?;
    ui.click_at(track.center().x, track.max().y - 10.0);
    ui.advance(0.0);
    assert!(
        ui.rect_of("first")?.origin.y < first_after - 100.0,
        "clicking the scrollbar track still jumps after a compositor-only fling"
    );
    handle.scroll_to(Point::ZERO);
    ui.advance(0.0);
    assert_eq!(handle.offset().y, 0.0, "jump to top via handle");
    Ok(())
}

fn thumb(ui: &mut TestUi) -> Result<Vec<u32>, TestError> {
    let image = ui.render()?;
    Ok((0..100).filter(|y| image.pixel(95, *y) != WHITE).collect())
}
