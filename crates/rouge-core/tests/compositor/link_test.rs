use crate::common::below;
use rouge_core::testing::{RED, TestResult, TestUi, TestUiBuilder, WHITE, counter};
use rouge_core::{
    Color, Leader, Link, Point, Pose, Rect, ScrollHandle, Scrollable, Size, Styled, Tween, anchor,
    div, scroll, scroll_handle, show,
};
use rouge_reactive::signal;

#[rouge_core::test]
fn a_follower_rides_its_leaders_fling_in_lockstep_on_the_replica() -> TestResult {
    let leader = anchor();
    let mut ui = TestUiBuilder::default()
        .size(WINDOW.width, WINDOW.height)
        .clear(Color::WHITE)
        .build(move || {
            let target = div()
                .test_id("leader")
                .absolute()
                .left(LEADER.origin.x)
                .top(LEADER.origin.y)
                .w(LEADER.size.width)
                .h(LEADER.size.height)
                .anchor(leader);
            let scroller = scroll()
                .size_full()
                .child(div().w_full().h(2000.0).child(target));
            let follower = div()
                .test_id("follower")
                .absolute()
                .left(0.0)
                .top(0.0)
                .w(PANEL.width)
                .h(PANEL.height)
                .bg(Color::RED)
                .linked(leader, below(LEADER).link());
            div().size_full().child(scroller).child(follower)
        });
    ui.pointer_moved(Point::new(100.0, 150.0));
    ui.flick(Point::new(0.0, -30.0), 0.02);
    let start = ui.rect_of("follower")?.origin.y;
    for step in 0..5 {
        if step > 0 {
            ui.advance(0.05);
        }
        let expected = below(LEADER).origin(ui.rect_of("leader")?);
        let follower = ui.rect_of("follower")?;
        assert!(
            (follower.origin.x - expected.x).abs() < 0.01
                && (follower.origin.y - expected.y).abs() < 0.01,
            "step {step}: {follower:?} vs {expected:?}"
        );
        let img = ui.render()?;
        let x = (follower.origin.x + 10.0) as u32;
        let top = follower.origin.y.round() as i32;
        if top > 1 && top + 2 < WINDOW.height as i32 {
            assert_eq!(
                img.pixel(x, (top - 2) as u32),
                WHITE,
                "above at step {step}"
            );
            assert_eq!(img.pixel(x, (top + 2) as u32), RED, "inside at step {step}");
        }
    }
    assert!(
        ui.rect_of("follower")?.origin.y < start,
        "the follower rode the fling"
    );
    Ok(())
}

#[rouge_core::test]
fn a_link_that_leads_into_its_own_subtree_stays_finite() -> TestResult {
    let child = anchor();
    let mut ui = TestUiBuilder::default()
        .size(WINDOW.width, WINDOW.height)
        .build(move || {
            let inner = div()
                .absolute()
                .left(10.0)
                .top(10.0)
                .w(20.0)
                .h(20.0)
                .anchor(child);
            let follower = div()
                .test_id("follower")
                .absolute()
                .left(0.0)
                .top(0.0)
                .w(80.0)
                .h(60.0)
                .linked(child, below(Rect::new(10.0, 10.0, 20.0, 20.0)).link())
                .child(inner);
            div().size_full().child(follower)
        });
    let rect = ui.rect_of("follower")?;
    assert!(rect.origin.x.is_finite() && rect.origin.y.is_finite());
    ui.render()?;
    Ok(())
}

#[rouge_core::test]
fn a_follower_falls_back_to_the_window_while_its_leader_is_hidden_or_removed() -> TestResult {
    let (shown, mounted, leader) = (signal(true), signal(true), anchor());
    let mut ui = TestUiBuilder::default()
        .size(WINDOW.width, WINDOW.height)
        .build(move || {
            let target = show(
                move || mounted.get(),
                move || {
                    div()
                        .absolute()
                        .left(40.0)
                        .top(100.0)
                        .w(60.0)
                        .h(20.0)
                        .anchor(leader)
                        .when(move || !shown.get(), Styled::hidden)
                },
            );
            let follower = div()
                .test_id("follower")
                .absolute()
                .left(0.0)
                .top(0.0)
                .w(PANEL.width)
                .h(PANEL.height)
                .linked(leader, below(TARGET).link());
            div().size_full().child(target).child(follower)
        });
    let beside = Point::new(40.0, 124.0);
    let fallback = below(TARGET).origin(Rect::ZERO);
    assert_eq!(ui.rect_of("follower")?.origin, beside);
    shown.set(false);
    ui.advance(0.0);
    assert_eq!(ui.rect_of("follower")?.origin, fallback, "hidden");
    shown.set(true);
    ui.advance(0.0);
    assert_eq!(ui.rect_of("follower")?.origin, beside, "shown again");
    mounted.set(false);
    ui.advance(0.0);
    assert_eq!(ui.rect_of("follower")?.origin, fallback, "removed");
    mounted.set(true);
    ui.advance(0.0);
    assert_eq!(
        ui.rect_of("follower")?.origin,
        beside,
        "a new element bound to the same anchor leads again"
    );
    Ok(())
}

#[rouge_core::test]
fn an_exiting_follower_fades_where_it_was_even_when_its_leader_goes_with_it() -> TestResult {
    let (open, leader) = (signal(true), anchor());
    let mut ui = TestUiBuilder::default()
        .size(WINDOW.width, WINDOW.height)
        .clear(Color::WHITE)
        .build(move || {
            let target = show(
                move || open.get(),
                move || {
                    div()
                        .absolute()
                        .left(40.0)
                        .top(100.0)
                        .w(60.0)
                        .h(20.0)
                        .layer()
                        .anchor(leader)
                },
            );
            let follower = show(
                move || open.get(),
                move || {
                    div()
                        .absolute()
                        .left(0.0)
                        .top(0.0)
                        .w(PANEL.width)
                        .h(PANEL.height)
                        .bg(Color::RED)
                        .linked(leader, below(TARGET).link())
                },
            )
            .exit(Pose::new().opacity(0.0), Tween::new(1.0));
            div().size_full().child(target).child(follower)
        });
    ui.advance(0.0);
    open.set(false);
    ui.advance(0.5);
    let fading = ui.pixel(70, 150)?;
    assert!(
        fading != WHITE && fading != RED,
        "half faded beside its old leader: {fading:?}"
    );
    assert_eq!(
        ui.pixel(20, 30)?,
        WHITE,
        "nothing jumped to the window origin"
    );
    Ok(())
}

#[rouge_core::test]
fn a_linear_link_translates_by_a_clamped_multiple_of_the_offset() {
    let linear = Link::Linear {
        factor: 0.25,
        max: 40.0,
        horizontal: false,
    };
    assert_eq!(
        linked_y(linear, [0.0, 100.0, 800.0]),
        [Some(0.0), Some(25.0), Some(40.0)]
    );
}

#[rouge_core::test]
fn a_sticky_child_pins_below_its_scrollers_top_until_its_parent_scrolls_away() -> TestResult {
    let bound = scroll_handle();
    for (name, leader, handle) in [
        ("the nearest scroller", Leader::Scroller, None),
        ("a scroll handle", Leader::Scroll(bound), Some(bound)),
    ] {
        let (mut ui, handle) = sticky_section(leader, handle, || {});
        for (offset, expected, place) in [
            (0.0, 50.0, "rests in the content"),
            (120.0, 8.0, "pins below the top"),
            (300.0, -70.0, "leaves with its parent"),
        ] {
            handle.scroll_to(Point::new(0.0, offset));
            ui.advance(0.0);
            assert_eq!(ui.rect_of("header")?.origin.y, expected, "{name}: {place}");
        }
    }
    Ok(())
}

#[rouge_core::test]
fn a_pinned_sticky_child_takes_clicks_and_scrolling_it_needs_no_layout_or_paint() -> TestResult {
    let (clicks, clicked) = counter();
    let (mut ui, handle) = sticky_section(Leader::Scroller, None, clicked);
    let ((), work) = ui.measure(|ui| {
        handle.scroll_to(Point::new(0.0, 120.0));
        ui.advance(0.0);
    })?;
    work.at_most(&[("layouts", 0), ("paints", 0)])?;
    assert_eq!(ui.rect_of("header")?.origin.y, 8.0);
    ui.click(Point::new(10.0, 18.0));
    assert_eq!(clicks.get(), 1, "hits land where it is drawn");
    Ok(())
}

#[rouge_core::test]
fn a_fixed_link_holds_a_child_still_on_x_while_its_scroller_pans() -> TestResult {
    let (clicks, clicked) = counter();
    let handle = scroll_handle();
    let mut ui = TestUiBuilder::default().size(100.0, 100.0).build(move || {
        let fixed = Link::Fixed { x: true, y: false };
        let gutter = div()
            .test_id("gutter")
            .absolute()
            .left(0.0)
            .top(20.0)
            .w(20.0)
            .h(20.0)
            .linked(handle, fixed)
            .on_click(move |_| clicked());
        let wide = div()
            .test_id("wide")
            .relative()
            .w(400.0)
            .h(400.0)
            .child(gutter);
        scroll().size_full().scroll_handle(handle).child(wide)
    });
    ui.pointer_moved(Point::new(50.0, 50.0));
    ui.scroll(Point::new(-60.0, -30.0));
    ui.advance(0.0);
    assert_eq!(handle.offset(), Point::new(60.0, 30.0));
    assert_eq!(ui.rect_of("wide")?.origin, Point::new(-60.0, -30.0));
    assert_eq!(ui.rect_of("gutter")?.origin, Point::new(0.0, -10.0));
    ui.click(Point::new(10.0, -5.0 + 10.0));
    assert_eq!(clicks.get(), 1, "hits land where it is drawn");
    Ok(())
}

const WINDOW: Size = Size::new(200.0, 300.0);
const PANEL: Size = Size::new(80.0, 60.0);
const LEADER: Rect = Rect::new(20.0, 250.0, 60.0, 20.0);
const TARGET: Rect = Rect::new(40.0, 100.0, 60.0, 20.0);

fn linked_y(link: Link, offsets: [f32; 3]) -> [Option<f32>; 3] {
    let (mut ui, handle) = TestUiBuilder::default().build_with(|| {
        let handle = scroll_handle();
        let view = div()
            .relative()
            .size_full()
            .child(
                div()
                    .test_id("linked")
                    .absolute()
                    .top(0.0)
                    .w(50.0)
                    .h(20.0)
                    .linked(handle, link),
            )
            .child(
                scroll()
                    .size_full()
                    .scroll_handle(handle)
                    .child(div().h(1000.0)),
            );
        (view, handle)
    });
    offsets.map(|offset| {
        handle.scroll_to(Point::new(0.0, offset));
        ui.advance(0.0);
        ui.bounds_of("linked").map(|bounds| bounds.origin.y)
    })
}

fn sticky_section(
    leader: Leader,
    bound: Option<ScrollHandle>,
    on_click: impl Fn() + 'static,
) -> (TestUi, ScrollHandle) {
    TestUiBuilder::default()
        .size(100.0, 100.0)
        .build_with(move || {
            let handle = bound.unwrap_or_else(scroll_handle);
            let header = div()
                .test_id("header")
                .absolute()
                .top(0.0)
                .w(100.0)
                .h(20.0)
                .linked(leader, Link::Sticky { top: 8.0 })
                .on_click(move |_| on_click());
            let section = div().relative().h(200.0).child(header);
            let content = div()
                .child(div().h(50.0))
                .child(section)
                .child(div().h(1000.0));
            (
                scroll().size_full().scroll_handle(handle).child(content),
                handle,
            )
        })
}
