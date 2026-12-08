use rouge_core::testing::{LINEAR, TestResult, TestUi, counter};
use rouge_core::{
    Anchor, Color, Keyframes, Motion, Point, Rect, RectFence, Size, SpanFence, Styled, Ui, Wake,
    anchor, div, motion, overlay, scroll, show,
};
use rouge_reactive::{effect, signal};
use std::time::{Duration, Instant};

#[rouge_core::test]
fn paint_order_follows_the_tree_through_siblings_nesting_and_overlays() -> TestResult {
    let [first, inner, second, floating] = [anchor(), anchor(), anchor(), anchor()];
    let _ui = TestUi::new(move || {
        let nested = div().size(20.0).anchor(first);
        div()
            .size_full()
            .child(nested.child(div().size(10.0).anchor(inner)))
            .child(div().size(20.0).anchor(second))
            .child(overlay(move || div().size(10.0).anchor(floating)))
    });
    let order = |anchor: Anchor| anchor.paint_region().order;
    assert!(
        order(first) < order(inner),
        "a child paints over its parent"
    );
    assert!(
        order(inner) < order(second),
        "a later sibling paints over an earlier sibling's children"
    );
    assert!(
        order(second) < order(floating),
        "an overlay paints over the page"
    );
    Ok(())
}

#[rouge_core::test]
fn bounds_compose_nested_rotations_instead_of_growing_at_every_layer() -> TestResult {
    let spot = anchor();
    let _ui = TestUi::new(move || {
        let inner = div().size(40.0).rotate(-45.0).anchor(spot);
        let outer = div().size(100.0).flex().items_center().justify_center();
        div().size_full().child(outer.rotate(45.0).child(inner))
    });
    let (bounds, upright) = (spot.bounds(), Rect::new(30.0, 30.0, 40.0, 40.0));
    let off = [
        bounds.origin.x - upright.origin.x,
        bounds.origin.y - upright.origin.y,
        bounds.size.width - upright.size.width,
        bounds.size.height - upright.size.height,
    ];
    assert!(
        off.iter().all(|off| off.abs() < 0.01),
        "opposite turns about one centre cancel: {bounds:?}"
    );
    Ok(())
}

#[rouge_core::test]
fn paint_order_is_refreshed_when_an_earlier_sibling_mounts() -> TestResult {
    let (shown, before, after) = (signal(false), anchor(), anchor());
    let mut ui = TestUi::new(move || {
        div()
            .size_full()
            .child(show(
                move || shown.get(),
                move || div().size(10.0).anchor(before),
            ))
            .child(div().size(10.0).anchor(after))
    });
    let alone = after.paint_region().order;

    shown.set(true);
    ui.advance(0.0);
    assert!(before.paint_region().order < after.paint_region().order);
    assert!(
        after.paint_region().order > alone,
        "the later sibling moved up"
    );
    Ok(())
}

#[rouge_core::test]
fn an_anchor_keeps_publishing_after_the_scope_that_first_observed_it_is_gone() -> TestResult {
    let (target, first, second) = (anchor(), signal(true), signal(false));
    let seen = signal(Rect::ZERO);
    let mut ui = TestUi::new(move || {
        let reader = move |record: bool| {
            move || {
                effect(move || {
                    let bounds = target.bounds();
                    if record {
                        seen.set(bounds);
                    }
                });
                div()
            }
        };
        div()
            .size(40.0)
            .animate(slide())
            .child(div().size(10.0).anchor(target))
            .child(show(move || first.get(), reader(false)))
            .child(show(move || second.get(), reader(true)))
    });
    ui.update_at(0.0);
    second.set(true);
    ui.update_at(0.1);
    first.set(false);
    ui.update_at(0.2);
    assert_eq!(
        ui.next_frame(),
        Wake::Now,
        "the remaining observer still follows"
    );
    ui.update_at(0.5);
    assert_eq!(
        seen.get_untracked().origin.x,
        20.0,
        "and is still published to"
    );
    Ok(())
}

#[rouge_core::test]
fn a_fenced_anchor_reader_sleeps_through_a_fling_until_its_origin_leaves_the_fence() -> TestResult {
    let (spot, (runs, bump)) = (anchor(), counter());
    let mut ui = TestUi::canvas(move || {
        let target = div().absolute().top(400.0).size(20.0).anchor(spot);
        let content = div().relative().h(4000.0).child(target);
        div()
            .size_full()
            .child(scroll().w(100.0).h(100.0).child(content))
    });
    let high = spot.fenced_memo(|bounds| {
        let high = bounds.origin.y < 50.0;
        let span = if high {
            SpanFence::below(50.0_f32.next_down())
        } else {
            SpanFence::above(50.0)
        };
        (high, RectFence::vertical(span))
    });
    effect(move || {
        high.get();
        bump();
    });
    ui.pointer_moved(Point::new(50.0, 50.0));
    ui.flick(Point::new(0.0, -50.0), 0.05);
    let (mut crossings, mut ran, mut was) = (0, runs.get(), spot.bounds().origin.y < 50.0);
    ui.coast_with(600, |ui, wake, _| {
        assert_eq!(spot.bounds().size, Size::new(20.0, 20.0));
        let now = spot.bounds().origin.y < 50.0;
        if now == was {
            assert_eq!(runs.get(), ran, "no wake inside the fence");
        } else {
            assert_eq!(runs.get(), ran + 1, "one wake on the crossing frame");
            assert!(matches!(wake, Wake::At(at) if at <= ui.time()), "{wake:?}");
            crossings += 1;
        }
        ran = runs.get();
        was = now;
        Ok(())
    })?;
    assert_eq!(crossings, 1);
    assert!(high.get_untracked());
    Ok(())
}

#[rouge_core::test]
fn a_fenced_anchor_reader_of_size_follows_a_resize_in_place_and_an_ancestors_scale() -> TestResult {
    let (spot, wide, grown) = (anchor(), signal(20.0), signal(false));
    let mut ui = TestUi::new(move || {
        let scaled = div()
            .size(100.0)
            .scale(move || if grown.get() { 2.0 } else { 1.0 })
            .child(div().w(wide).h(20.0).anchor(spot));
        div().size_full().child(scaled)
    });
    let width = spot.fenced_memo(|bounds| (bounds.size.width, RectFence::OPEN));
    let seen = signal(0.0);
    effect(move || seen.set(width.get()));
    ui.advance(0.0);
    assert_eq!(seen.get_untracked(), 20.0);
    wide.set(40.0);
    ui.advance(0.0);
    assert_eq!(seen.get_untracked(), 40.0, "a resize in place");
    grown.set(true);
    ui.advance(0.0);
    assert_eq!(seen.get_untracked(), 80.0, "an ancestor's scale");
    Ok(())
}

#[rouge_core::test]
fn a_fenced_anchor_wakes_for_the_final_size_of_a_settled_scale_animation() -> TestResult {
    let (spot, seen) = (anchor(), signal(0.0));
    let scale = Keyframes::new()
        .at(0.0, |pose| pose.scale(1.0))
        .at(1.0, |pose| pose.scale(2.0))
        .duration(10.0);
    let mut ui = Ui::new(Size::new(200.0, 200.0), move || {
        div()
            .size(100.0)
            .animate(scale)
            .child(div().size(20.0).anchor(spot))
    });
    let width = spot.fenced_memo(|bounds| (bounds.size.width, RectFence::OPEN));
    effect(move || seen.set(width.get()));
    let epoch = Instant::now();
    ui.set_epoch(
        epoch
            .checked_sub(Duration::from_secs(5))
            .ok_or("invalid midpoint epoch")?,
    );
    ui.update();
    let _ = ui.commit();
    assert!((20.0..40.0).contains(&seen.get_untracked()));

    ui.set_epoch(
        epoch
            .checked_sub(Duration::from_secs(20))
            .ok_or("invalid settled epoch")?,
    );
    ui.flush();
    assert_eq!(spot.bounds().size.width, 40.0);
    assert!(!ui.is_animating());
    assert_ne!(ui.next_frame(), Wake::Idle);
    ui.update();
    assert_eq!(seen.get_untracked(), 40.0);
    assert_eq!(ui.next_frame(), Wake::Idle);
    Ok(())
}

#[rouge_core::test]
fn unmounting_an_anchor_clears_its_snapshot_without_publishing_a_new_placement() -> TestResult {
    let (spot, shown) = (anchor(), signal(true));
    let mut ui = TestUi::new(move || {
        let anchored = move || div().ml(10.0).size(20.0).anchor(spot);
        div().size_full().child(show(move || shown.get(), anchored))
    });
    let fenced = spot.fenced_memo(|bounds| (bounds, RectFence::at(bounds.origin)));
    let (bounds, fence) = (signal(Rect::ZERO), signal(Rect::ZERO));
    effect(move || bounds.set(spot.bounds()));
    effect(move || fence.set(fenced.get()));
    ui.advance(0.0);
    let placed = Rect::new(10.0, 0.0, 20.0, 20.0);
    assert_eq!(
        (bounds.get_untracked(), fence.get_untracked()),
        (placed, placed)
    );
    shown.set(false);
    ui.advance(0.0);
    assert_eq!(
        (bounds.get_untracked(), fence.get_untracked()),
        (placed, placed)
    );
    assert_eq!(spot.bounds(), Rect::ZERO);
    Ok(())
}

#[rouge_core::test]
fn hit_testing_and_anchors_sample_a_running_animation_at_the_same_instant() -> TestResult {
    let (target, slot) = (anchor(), signal(None));
    let mut ui = Ui::new(Size::new(400.0, 100.0), move || {
        let x = motion(0.0);
        slot.set(Some(x));
        let mover = div().size(40.0).bg(Color::RED).translate_x(x);
        div().size_full().child(mover.anchor(target))
    });
    let x: Motion = slot.get_untracked().ok_or("the root was built")?;
    ui.update();
    drop(x.animate_to(1000.0, LINEAR));
    ui.update();
    let later = Duration::from_secs_f64(ui.time() + 0.25);
    ui.set_epoch(
        Instant::now()
            .checked_sub(later)
            .ok_or("the epoch underflowed")?,
    );

    let bounds = target.bounds();
    assert!(
        bounds.origin.x > 200.0,
        "a quarter of a second has passed since the last frame: {bounds:?}"
    );
    let hit = ui
        .bounds_at(bounds.center())
        .ok_or("the point is in the window")?;
    assert!(
        (hit.origin.x - bounds.origin.x).abs() < 4.0
            && (hit.size.width - bounds.size.width).abs() < 0.01,
        "the hit test finds the box where the anchor sees it: {hit:?} vs {bounds:?}"
    );
    Ok(())
}

#[rouge_core::test]
fn tracked_bounds_riding_on_a_looping_slide_follow_only_while_mounted_and_observed() {
    let (shown, watching, target, seen) =
        (signal(true), signal(false), anchor(), signal(Rect::ZERO));
    let mut ui = TestUi::new(move || {
        effect(move || {
            if watching.get() {
                seen.set(target.bounds());
            }
        });
        div().size(40.0).animate(slide()).child(show(
            move || shown.get(),
            move || div().size(10.0).anchor(target),
        ))
    });
    ui.update_at(0.0);
    assert_eq!(
        ui.next_frame(),
        Wake::Idle,
        "unobserved bounds do not follow"
    );

    watching.set(true);
    ui.update_at(0.1);
    assert_eq!(ui.next_frame(), Wake::Now, "observed bounds follow");
    ui.update_at(0.5);
    assert_eq!(
        seen.get_untracked().origin.x,
        20.0,
        "and are published as it runs"
    );

    watching.set(false);
    ui.update_at(0.6);
    assert_eq!(
        ui.next_frame(),
        Wake::Idle,
        "dropping the observer stops following"
    );

    watching.set(true);
    shown.set(false);
    ui.update_at(0.7);
    assert_eq!(ui.next_frame(), Wake::Idle, "unmounting stops following");

    shown.set(true);
    ui.update_at(0.8);
    assert_eq!(
        ui.next_frame(),
        Wake::Now,
        "a newly mounted observed tracker resumes following"
    );
}

#[rouge_core::test]
fn an_anchor_on_a_moving_parent_reads_live_bounds_on_demand_and_its_size_observers_sleep() {
    let target = anchor();
    let (seen, measured, layout) = (signal(Rect::ZERO), signal(Size::ZERO), signal(Rect::ZERO));
    let mut ui = TestUi::new(move || {
        effect(move || {
            measured.set(target.size());
            layout.set(target.layout());
        });
        div().size(40.0).animate(slide()).child(
            div()
                .test_id("item")
                .focusable()
                .size(10.0)
                .anchor(target)
                .on_key_down(move |_| seen.set(target.bounds())),
        )
    });
    ui.update_at(0.0);
    assert_eq!(measured.get_untracked(), Size::new(10.0, 10.0));
    assert_eq!(layout.get_untracked(), Rect::new(0.0, 0.0, 10.0, 10.0));
    assert_eq!(
        ui.next_frame(),
        Wake::Idle,
        "a transform cannot change a size or layout rect"
    );
    assert_eq!(target.bounds().origin.x, 0.0);
    ui.click(Point::new(5.0, 5.0));
    ui.update_at(0.5);
    assert_eq!(
        ui.next_frame(),
        Wake::Idle,
        "animation stays on the compositor without tracked readers"
    );
    assert_eq!(
        target.bounds().origin.x,
        20.0,
        "direct reads sample the live layer pose"
    );
    assert_eq!(layout.get_untracked(), Rect::new(0.0, 0.0, 10.0, 10.0));
    ui.press("enter");
    assert_eq!(
        seen.get_untracked().origin.x,
        20.0,
        "keyboard handlers see live bounds without polling or hooks"
    );
    assert_eq!(ui.next_frame(), Wake::Idle);
}

fn slide() -> Keyframes {
    Keyframes::new()
        .at(0.0, |pose| pose.translate_x(0.0))
        .at(1.0, |pose| pose.translate_x(40.0))
        .repeat()
}
