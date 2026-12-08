use crate::common::spin;
use Wake::{At, Due};
use rouge_core::testing::{BLUE, LINEAR, TestResult};
use rouge_core::{
    AnyEffect, Blur, Color, CompositorActor, CompositorEvent, Credit, Div, Frame, Glass, Keyframes,
    Message, Pacing, Path, Point, Size, Styled, Ui, View, Warmup, WindowConfig, WindowId, canvas,
    div, motion, show, surface,
};
use rouge_reactive::{Signal, signal};
use rouge_render::headless::{Image, assert_near, headless_gpu};
use rouge_render::testing::{Pattern, RecordingPresenter, TestSurface};
use rouge_render::{
    GpuError, Handoff, Presenting, RenderMemory, RenderStats, Surfaces, Target, TextureFormat,
};
use std::error::Error;
use std::mem::take;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const WINDOW: WindowId = WindowId(0);

const CONFIG: WindowConfig = WindowConfig {
    interval: Duration::from_millis(10),
    visible: true,
    pacing: Pacing::Compositor,
};

#[rouge_core::test]
fn removing_an_animating_subtree_leaves_the_compositor_nothing_to_wake_for() -> TestResult {
    let mounted = signal(true);
    let mut stage = ActorHarness::open(move || {
        let spin = Keyframes::new()
            .at(0.0, |pose| pose.rotate(0.0))
            .at(1.0, |pose| pose.rotate(90.0))
            .duration(0.4)
            .repeat();
        div().size_full().bg(Color::WHITE).child(show(
            move || mounted.get(),
            move || {
                div()
                    .size(20.0)
                    .bg(Color::RED)
                    .transition(LINEAR)
                    .animate(spin.clone())
            },
        ))
    })?;
    stage.frame(0.0);
    assert!(stage.ui.is_animating());
    assert!(stage.actor.next_wake(0.1).is_some(), "the spin loops");

    mounted.set(false);
    stage.sync();
    stage.frame(0.2);
    assert!(!stage.ui.is_animating());
    assert_eq!(stage.actor.next_wake(0.25), None, "nothing is left to wake");
    Ok(())
}

#[rouge_core::test]
fn a_compositor_only_animation_sends_nothing_back_but_an_empty_commit_is_answered() -> TestResult {
    let (mut stage, _) = sliding()?;
    stage.frame(0.0);
    assert_eq!(stage.presented(), 1);
    stage.sync();
    assert_eq!(stage.presented(), 0, "an empty commit waits for a present");
    stage.frame(0.05);
    assert_eq!(stage.presented(), 1, "and is answered by the next one");
    for step in 1..=9 {
        let now = f64::from(step) * 0.1;
        assert!(
            stage.actor.next_wake(now).is_some(),
            "still animating at {now}"
        );
        stage.frame(now);
    }
    assert_eq!(
        stage.presented(),
        0,
        "no message while the UI is not watching"
    );
    assert!(
        stage.actor.next_wake(1.5).is_some(),
        "the settled pose is still to be shown"
    );
    stage.frame(1.5);
    assert_eq!(
        stage.actor.next_wake(1.6),
        None,
        "and then the compositor idles"
    );
    Ok(())
}

#[rouge_core::test]
fn a_layer_or_motion_that_animates_again_after_settling_wakes_the_compositor_again() -> TestResult {
    let slot = signal(None);
    let (offset, square) = square(|it| it.transition(LINEAR));
    let mut stage = ActorHarness::open(move || {
        let x = motion(0.0);
        slot.set(Some(x));
        let moving = div().absolute().top(40.0).size(20.0).bg(Color::RED);
        square().child(moving.translate_x(x))
    })?;
    let x = slot.get_untracked().ok_or("motion created")?;
    offset.set(Point::new(40.0, 0.0));
    drop(x.animate_to(40.0, LINEAR));
    stage.sync();
    stage.frame(0.0);
    stage.frame(1.5);
    assert_eq!(stage.actor.next_wake(1.6), None, "both settle");

    stage.run(2.0);
    offset.set(Point::new(80.0, 0.0));
    stage.sync();
    stage.frame(2.0);
    assert!(
        stage.actor.next_wake(2.1).is_some(),
        "the second slide is still running"
    );
    stage.frame(3.5);
    assert_eq!(stage.actor.next_wake(3.6), None);

    stage.run(2.0);
    drop(x.animate_to(80.0, LINEAR));
    stage.sync();
    stage.frame(4.0);
    assert!(
        stage.actor.next_wake(4.1).is_some(),
        "the second motion is still running"
    );
    Ok(())
}

#[rouge_core::test]
fn a_keyframe_track_wakes_the_compositor_only_when_its_pose_can_change() -> TestResult {
    let held = Keyframes::new()
        .at(0.0, |pose| pose.translate_x(0.0))
        .at(0.5, |pose| pose.translate_x(0.0))
        .at(0.5, |pose| pose.translate_x(10.0))
        .at(1.0, |pose| pose.translate_x(10.0));
    let jump = Keyframes::new()
        .at(0.0, |pose| pose.translate_x(20.0))
        .at(0.0, |pose| pose.translate_x(0.0))
        .at(0.5, |pose| pose.translate_x(0.0))
        .at(0.5, |pose| pose.translate_x(10.0))
        .at(1.0, |pose| pose.translate_x(10.0));
    let step = Keyframes::new()
        .at(0.0, |pose| pose.translate_x(0.0))
        .at(0.49, |pose| pose.translate_x(0.0))
        .at(0.5, |pose| pose.translate_x(10.0))
        .at(1.0, |pose| pose.translate_x(10.0));
    let interpolated = Keyframes::new()
        .at(0.0, |pose| pose.translate_x(0.0))
        .at(1.0, |pose| pose.translate_x(10.0));
    let cases: [(&str, Keyframes, &[Check]); 4] = [
        (
            "a held keyframe wakes only when its pose changes",
            held,
            &[(None, 0.1, At(0.5)), (Some(0.5), 0.6, At(1.0))],
        ),
        (
            "a held keyframe starting with a jump wakes at each repeat",
            jump,
            &[
                (None, 0.1, At(0.5)),
                (Some(0.5), 0.6, At(1.0)),
                (Some(1.0), 1.1, At(1.5)),
            ],
        ),
        (
            "a frame presented during a step is followed by one where it settled",
            step,
            &[(Some(0.495), 0.6, Due), (Some(0.6), 0.7, At(1.0))],
        ),
        (
            "an interpolated keyframe wakes every frame",
            interpolated,
            &[(None, 0.1, Due)],
        ),
    ];
    for (name, keyframes, checks) in cases {
        let (_, view) = square(|it| it.animate(keyframes.duration(1.0).repeat()));
        let mut stage = ActorHarness::open(view)?.shown();
        for &(frame, now, expected) in checks {
            if let Some(at) = frame {
                stage.frame(at);
            }
            let wake = stage.actor.next_wake(now);
            let woken = match expected {
                At(at) => wake.is_some_and(|wake| (wake - at).abs() < 1e-4),
                Due => wake.is_some_and(|wake| wake <= now),
            };
            assert!(
                woken,
                "{name}: at {now} it wakes at {wake:?}, not {expected:?}"
            );
        }
    }
    Ok(())
}

#[rouge_core::test]
fn commits_are_acknowledged_in_order_once_presented_at_the_size_they_were_drawn() -> TestResult {
    let (offset, view) = square(|it| it);
    let mut stage = ActorHarness::open(view)?;
    assert!(!stage.credit.available(), "the first commit is in flight");
    assert_eq!(
        stage.presented(),
        0,
        "nothing is acknowledged before a present"
    );
    stage.frame(0.0);
    let mut seqs = stage.acknowledged();
    assert_eq!(stage.actor.next_wake(0.0), None, "idle once acknowledged");
    for step in 1..=3_u8 {
        assert!(
            stage.credit.available(),
            "credit is back before commit {step}"
        );
        offset.set(Point::new(f32::from(step) * 5.0, 0.0));
        stage.sync();
        assert!(!stage.credit.available());
        let now = f64::from(step) * 0.1;
        stage.frame(now);
        stage.frame(now + 0.05);
        seqs.extend(stage.acknowledged());
    }
    let expected: Vec<_> = (1..=4).map(|seq| (seq, (100, 100), true)).collect();
    assert_eq!(seqs, expected);

    stage.handed();
    stage.resize(120, 80);
    stage.frame(0.5);
    assert_eq!(stage.acknowledged(), [(5, (120, 80), true)]);
    let image = stage.image()?;
    assert_eq!((image.width, image.height), (120, 80));
    assert_near(image.pixel(50, 50), [255, 255, 255, 255], "background");

    stage.handed();
    stage.sync();
    stage.frame(0.6);
    assert_eq!(
        stage.handed(),
        [] as [bool; 0],
        "a frame that draws nothing does not reach the presenter"
    );
    assert_eq!(stage.presented(), 1, "but its commit is still acknowledged");
    Ok(())
}

#[rouge_core::test]
fn a_hidden_window_keeps_its_caches_and_answers_every_commit_at_once_until_shown() -> TestResult {
    let (offset, view) = square(Div::rasterize);
    let mut stage = ActorHarness::open(view)?.shown();
    let shown = stage.memory()?;
    stage.show(false);
    assert_eq!(stage.memory()?, shown, "ready for when it is shown again");
    offset.set(Point::new(50.0, 0.0));
    stage.sync();
    stage.sync();
    assert_eq!(
        stage.acknowledged(),
        [(2, (100, 100), false), (3, (100, 100), false)],
        "nothing will be presented, so each is answered now"
    );
    stage.resize(120, 80);
    assert_eq!(
        stage.acknowledged(),
        [(4, (120, 80), false)],
        "a resize is answered without being drawn"
    );
    assert!(stage.credit.available(), "no credit is stranded");
    assert_eq!(stage.actor.next_wake(0.1), None, "nothing is drawn");
    stage.handed();
    stage.show(true);
    assert_eq!(
        stage.actor.next_wake(0.2),
        Some(0.2),
        "what it missed is due"
    );
    stage.frame(0.2);
    assert_near(stage.pixel(60, 10)?, [255, 0, 0, 255], "moved square");
    assert_eq!(stage.handed(), [false]);
    assert_eq!(stage.presented(), 0, "and nothing is answered twice");
    Ok(())
}

#[rouge_core::test]
fn a_detached_window_frees_its_target_and_an_attached_one_shows_what_it_missed() -> TestResult {
    let (offset, view) = square(Div::rasterize);
    let mut stage = ActorHarness::open(view)?.shown();
    assert!(stage.memory()?.groups > 0);
    assert!(stage.detach(), "the release is confirmed");
    assert!(stage.actor.image(WINDOW).is_none(), "the target is gone");
    let memory = stage.memory()?;
    assert_eq!((memory.groups, memory.scene), (0, 0), "and its caches");
    assert!(
        stage.detach(),
        "and confirmed again with nothing left to drop"
    );
    offset.set(Point::new(50.0, 0.0));
    stage.sync();
    assert_eq!(
        stage.acknowledged(),
        [(2, (100, 100), false)],
        "nothing will be presented, so it is acknowledged now"
    );
    assert_eq!(stage.actor.next_wake(0.1), None, "nothing to draw into");
    stage.resize(120, 80);
    assert_eq!(stage.acknowledged(), [(3, (120, 80), false)]);

    stage.attach();
    assert!(
        stage.actor.next_wake(0.1).is_some(),
        "the new target is still to be drawn"
    );
    stage.frame(0.1);
    let image = stage.image()?;
    assert_eq!(
        (image.width, image.height),
        (120, 80),
        "the resize applies to the new target"
    );
    assert_near(image.pixel(60, 10), [255, 0, 0, 255], "moved square");
    assert_eq!(stage.actor.next_wake(0.2), None, "and then it idles");
    Ok(())
}

#[rouge_core::test]
fn closing_a_window_reports_it_and_drops_later_commits() -> TestResult {
    let (offset, view) = square(|it| it);
    let mut stage = ActorHarness::open(view)?.shown();
    stage.actor.handle(Message::Close(WINDOW));
    let closed = stage.actor.events().last();
    assert_eq!(closed, Some((WINDOW, CompositorEvent::Closed)));
    offset.set(Point::new(5.0, 0.0));
    stage.sync();
    assert_eq!(stage.presented(), 0);
    assert!(stage.actor.memory(WINDOW).is_none());
    assert_eq!(stage.actor.next_wake(0.1), None);
    Ok(())
}

#[rouge_core::test]
fn an_idle_compositor_warms_one_pipeline_per_turn_after_the_first_frame() -> TestResult {
    let backdrop = signal(AnyEffect::none());
    let (_, view) = square(move |it| it.backdrop(backdrop));
    let mut stage = ActorHarness::builder()
        .warm(Warmup::builtin())
        .build(view)?;
    stage.frame(0.0);
    assert_eq!(stage.presented(), 1, "the first frame does not wait");

    let mut turns = 0;
    while stage.actor.next_wake(1.0) == Some(1.0) && turns < 20 {
        stage.frame(1.0);
        turns += 1;
    }
    assert_eq!(turns, 5, "one per built-in shader");
    assert_eq!(stage.actor.next_wake(1.0), None, "and then it idles");

    backdrop.set(AnyEffect::new(Glass::new()));
    assert_eq!(stage.draw().pipelines_created, 0);
    Ok(())
}

#[rouge_core::test]
fn an_idle_compositor_wakes_to_free_what_the_last_frame_left_unused() -> TestResult {
    let opacity = signal(1.0);
    let (_, view) = square(move |it| it.rasterize().opacity(move || opacity.get()));
    let mut stage = ActorHarness::open(view)?;
    assert_eq!(stage.draw().groups, 1);
    opacity.set(0.0);
    stage.run(1.0);
    assert_eq!(stage.draw().groups, 0, "hidden");
    let held = stage.memory()?;
    assert!(held.groups > 0, "kept in case it comes back");
    stage.presented();

    assert_eq!(
        stage.actor.next_wake(1.0),
        Some(10.0),
        "ten seconds after it was last drawn"
    );
    stage.frame(10.0);
    let freed = stage.memory()?;
    assert_eq!(
        (freed.groups, freed.scene),
        (0, held.scene),
        "freed without drawing a frame"
    );
    assert_eq!(stage.presented(), 0);
    assert_eq!(stage.actor.next_wake(10.0), None, "and then it idles");
    Ok(())
}

#[rouge_core::test]
fn a_memory_warning_frees_every_cache_and_the_next_frame_redraws_in_full() -> TestResult {
    let mut stage = ActorHarness::open(square(Div::rasterize).1)?;
    stage.draw();
    let (first, held) = (stage.image()?, stage.memory()?);
    assert!(held.groups > 0 && held.scene > 0, "{held:?}");

    stage.send(Message::Trim(WINDOW));
    let trimmed = stage.memory()?;
    assert_eq!((trimmed.groups, trimmed.scene), (0, 0));
    assert!(trimmed.total() < held.total(), "{trimmed:?}");

    let stats = stage.draw();
    assert_eq!(
        (stats.group_passes, stats.damaged),
        (1, 100 * 100),
        "everything is drawn again"
    );
    assert!(stage.image()?.pixels == first.pixels, "and looks the same");
    Ok(())
}

#[rouge_core::test]
fn an_explicit_redraw_hands_off_an_unchanged_frame_before_replying() -> TestResult {
    let mut stage = ActorHarness::open(div)?.shown();
    assert_eq!(stage.actor.next_wake(0.1), None);
    assert!(stage.redraw(0.1));
    assert_eq!(stage.handed().len(), 1);
    assert_eq!(stage.actor.next_wake(0.1), None);
    assert!(stage.detach());
    assert!(stage.redraw(0.2));
    assert_eq!(stage.handed(), [] as [bool; 0]);
    Ok(())
}

#[rouge_core::test]
fn a_resize_frame_and_the_frames_just_after_it_are_geometry_frames_but_one_at_the_same_size_is_not()
-> TestResult {
    let (offset, view) = square(|it| it);
    let mut stage = ActorHarness::open(view)?.shown();
    stage.resize(100, 100);
    let wake = stage.actor.next_wake(0.001);
    assert!(
        wake.is_some_and(|at| at > 0.001),
        "the same size is paced, not {wake:?}"
    );
    stage.frame(0.1);
    assert_eq!(stage.handed(), [] as [bool; 0], "and nothing changed");
    assert_eq!(stage.acknowledged(), [(2, (100, 100), true)]);

    for (width, height) in [(120, 80), (140, 90), (90, 60)] {
        stage.send(Message::Resizing(WINDOW));
        assert_eq!(
            stage.actor.next_wake(0.2),
            None,
            "held for {width}x{height}"
        );
        stage.resize(width, height);
    }
    stage.frame(0.2);
    assert_eq!(
        stage.acknowledged(),
        [(5, (90, 60), true)],
        "rapid resizes present only the newest size"
    );
    assert_eq!(stage.handed(), [true], "one geometry frame");
    let image = stage.image()?;
    assert_eq!((image.width, image.height), (90, 60));

    stage.resize(120, 80);
    stage.frame(0.3);
    assert_eq!(stage.handed(), [true], "the resize itself");
    offset.set(Point::new(5.0, 0.0));
    stage.sync();
    stage.frame(0.35);
    assert_eq!(
        stage.handed(),
        [true],
        "it would otherwise queue ahead of the next resize frame"
    );
    offset.set(Point::new(10.0, 0.0));
    stage.sync();
    stage.frame(1.2);
    assert_eq!(stage.handed(), [false], "the resize is long over");
    Ok(())
}

#[rouge_core::test]
fn a_window_holds_its_frames_until_a_pending_frame_is_applied_and_announces_unanswered_ones()
-> TestResult {
    let mut stage = ActorHarness::builder().handing_off().build(div)?;
    stage.frame(0.0);
    assert_eq!(stage.handed().len(), 1);
    assert_eq!(stage.presented(), 1, "acknowledged at hand-off");
    assert_eq!(stage.announced(), 0, "the acknowledgement announces it");
    stage.resize(120, 80);
    assert_eq!(stage.actor.next_wake(0.1), None, "held while applying");
    stage.frame(0.1);
    assert_eq!(
        stage.handed(),
        [] as [bool; 0],
        "no second frame is acquired"
    );
    let held = stage.image()?;
    assert_eq!(
        (held.width, held.height),
        (100, 100),
        "the target is left alone while its frame is out"
    );
    stage.send(Message::Applied(WINDOW));
    assert!(stage.actor.next_wake(0.2).is_some(), "released");
    stage.frame(0.2);
    let image = stage.image()?;
    assert_eq!((image.width, image.height), (120, 80));
    assert_eq!(stage.handed(), [true]);
    assert_eq!(stage.presented(), 1);

    let mut stage = ActorHarness::builder().handing_off().build(div)?;
    stage.frame(0.0);
    stage.send(Message::Applied(WINDOW));
    stage.handed();
    stage.presented();
    stage.show(false);
    stage.resize(120, 80);
    assert_eq!(stage.presented(), 1, "nobody is left waiting for it");
    stage.show(true);
    stage.frame(0.1);
    assert_eq!(
        stage.handed(),
        [false],
        "answered while hidden, the resize is settled and this is an ordinary frame"
    );
    assert_eq!(stage.presented(), 0);
    assert_eq!(stage.announced(), 1, "so the host is told another way");
    Ok(())
}

#[rouge_core::test]
fn a_window_being_resized_draws_nothing_until_the_resize_is_committed() -> TestResult {
    let (mut stage, offset) = sliding()?;
    stage.frame(0.0);
    stage.acknowledged();
    stage.handed();
    assert!(stage.credit.settled());
    offset.set(Point::new(0.0, 5.0));
    stage.sync();
    assert!(!stage.credit.available(), "a commit is in flight");
    stage.credit.require();
    stage.send(Message::Resizing(WINDOW));
    assert!(
        stage.credit.available(),
        "the commit for the new size does not wait for it"
    );
    assert_eq!(stage.presented(), 0, "the commit in flight is not drawn");
    assert_eq!(stage.actor.next_wake(0.1), None, "held for the resize");
    stage.frame(0.1);
    assert_eq!(stage.handed(), [] as [bool; 0]);
    stage.resize(120, 80);
    assert!(!stage.credit.settled(), "sent, not yet presented");
    stage.frame(0.2);
    assert_eq!(stage.handed(), [true]);
    assert_eq!(
        stage.acknowledged(),
        [(4, (120, 80), true)],
        "one answer covers both commits"
    );
    assert!(stage.credit.settled() && stage.credit.available());
    assert!(
        stage.actor.next_wake(0.3).is_some(),
        "and the animation carries on"
    );
    Ok(())
}

#[rouge_core::test]
fn a_window_paces_its_frames_within_the_interval_unless_resizing_or_host_paced() -> TestResult {
    let (mut stage, _) = sliding()?;
    stage.frame(0.0);
    let wake = stage.actor.next_wake(0.001);
    assert!(
        wake.is_some_and(|at| (0.001..0.01).contains(&at)),
        "paced within the interval, not {wake:?}"
    );
    stage.resize(120, 80);
    assert_eq!(
        stage.actor.next_wake(0.1),
        Some(0.1),
        "a resize frame is not paced"
    );
    stage.frame(0.1);
    let wake = stage.actor.next_wake(0.101);
    assert!(
        wake.is_some_and(|at| at >= 0.12 - 1e-9),
        "the animation leaves room for the next resize, not {wake:?}"
    );
    stage.resize(140, 90);
    assert_eq!(
        stage.actor.next_wake(0.101),
        Some(0.101),
        "but the next resize frame does not wait"
    );

    let (mut host, _) = slide(ActorHarness::builder().paced(Pacing::Host))?;
    host.frame(0.0);
    let wake = host.actor.next_wake(0.001);
    assert!(
        wake.is_some_and(|at| at <= 0.001),
        "a host paced window is due on every call, not {wake:?}"
    );
    assert!(host.actor.frame(0.001), "and the next call draws");
    Ok(())
}

#[rouge_core::test]
fn a_repeating_animation_wakes_the_compositor_only_while_it_is_in_view_and_not_empty() -> TestResult
{
    let fade = signal(1.0);
    let offset = signal(Point::ZERO);
    let mut stage = ActorHarness::open(move || {
        let child = div()
            .absolute()
            .left(200.0)
            .top(200.0)
            .size(20.0)
            .bg(Color::RED);
        let child = spinning(child.layer())
            .translate_x(move || offset.get().x)
            .translate_y(move || offset.get().y);
        let empty = spinning(div().size(20.0).layer());
        div()
            .size_full()
            .layer()
            .opacity(move || fade.get())
            .child(empty)
            .child(child)
    })?;
    stage.frame(0.0);
    assert_eq!(
        stage.actor.next_wake(0.05),
        None,
        "an offscreen layer and an empty one with no draw lists, surface, or effects cull on frame 0"
    );
    fade.set(0.99);
    stage.sync();
    stage.frame(0.1);
    assert_eq!(
        stage.actor.next_wake(0.15),
        None,
        "an unrelated commit does not stir an offscreen animation"
    );
    offset.set(Point::new(-190.0, -190.0));
    stage.sync();
    stage.frame(0.2);
    let wake = stage.actor.next_wake(0.25);
    assert!(
        wake.is_some_and(|at| at <= 0.25),
        "moving into view resumes waking, not {wake:?}"
    );
    let now = spin_for(&mut stage, 0.25, 40);
    let wake = stage.actor.next_wake(now);
    assert!(
        wake.is_some_and(|at| at <= now),
        "and it keeps waking while in view, not {wake:?}"
    );
    Ok(())
}

#[rouge_core::test]
fn an_offscreen_animated_layer_whose_effect_margin_reaches_the_viewport_keeps_waking() -> TestResult
{
    let effect = signal(AnyEffect::none());
    let (offset, view) = square(move |it| spinning(it.left(112.0).top(20.0)).effect(effect));
    let mut stage = ActorHarness::open(view)?;
    stage.frame(0.0);
    assert_eq!(
        stage.actor.next_wake(0.05),
        None,
        "without an effect margin the offscreen layer culls"
    );
    effect.set(AnyEffect::new(Blur::new(8.0)));
    stage.sync();
    stage.frame(0.1);
    let wake = stage.actor.next_wake(0.15);
    assert!(
        wake.is_some_and(|at| at <= 0.15),
        "blur margin reaches into the viewport and keeps waking, not {wake:?}"
    );
    offset.set(Point::new(60.0, 0.0));
    stage.sync();
    stage.frame(0.2);
    assert_eq!(
        stage.actor.next_wake(0.25),
        None,
        "moving past the effect margin culls again"
    );
    Ok(())
}

#[rouge_core::test]
fn a_scale_change_settles_only_once_the_commit_carrying_it_is_presented() -> TestResult {
    let (_, view) = square(|it| it);
    let mut stage = ActorHarness::open(view)?.shown();
    stage.credit.require();
    assert!(stage.credit.due());
    stage.rescale(2.0);
    assert!(!stage.credit.due());
    assert!(
        !stage.credit.settled(),
        "the frame on screen has the same size but not the new scale"
    );
    stage.frame(0.1);
    assert_eq!(stage.acknowledged(), [(2, (100, 100), true)]);
    assert!(stage.credit.settled());
    Ok(())
}

#[rouge_core::test]
fn a_reconnect_returns_credit_without_a_frame_and_the_next_commit_is_presented() -> TestResult {
    let (offset, view) = square(|it| it);
    let mut stage = ActorHarness::open(view)?.shown();
    offset.set(Point::new(5.0, 0.0));
    stage.sync();
    stage.reconnect()?;
    assert_eq!(stage.acknowledged(), [(2, (100, 100), false)]);
    assert!(stage.credit.available());
    assert_eq!(stage.actor.next_wake(0.1), None, "nothing to draw into");
    stage.attach();
    offset.set(Point::new(50.0, 0.0));
    stage.sync();
    stage.frame(0.1);
    assert_eq!(stage.acknowledged(), [(3, (100, 100), true)]);
    assert_near(stage.pixel(60, 10)?, [255, 0, 0, 255], "moved square");
    assert_eq!(stage.actor.next_wake(0.2), None, "and then it idles");
    Ok(())
}

#[rouge_core::test]
fn a_window_waiting_for_its_replacement_target_replays_its_atlas_on_attach() -> TestResult {
    let gpu = headless_gpu()?;
    let mut actor = CompositorActor::new(gpu.clone(), Surfaces::new(&gpu));
    let other = WindowId(1);
    actor.handle(Message::Open(
        WINDOW,
        Target::offscreen(&gpu, 16, 16),
        CONFIG,
    ));
    actor.handle(Message::Open(other, Target::offscreen(&gpu, 8, 8), CONFIG));

    let gpu = headless_gpu()?;
    let bgra = Target::offscreen_with_format(&gpu, 8, 8, TextureFormat::Bgra8Unorm);
    actor.handle(Message::Reconnect(gpu));
    actor.handle(Message::Attach(other, bgra));

    let second = signal(false);
    let mut ui = Ui::new(Size::new(16.0, 16.0), move || {
        canvas(move |painter| {
            let left = Path::builder().circle(Point::new(4.0, 4.0), 3.0).build();
            painter.fill(&left, Color::RED);
            if second.get() {
                let right = Path::builder().circle(Point::new(12.0, 4.0), 3.0).build();
                painter.fill(&right, Color::BLUE);
            }
        })
        .size_full()
    });
    let mut credit = Credit::default();
    ui.update();
    actor.handle(Message::Commit(WINDOW, credit.send(ui.commit())));
    second.set(true);
    ui.update();
    actor.handle(Message::Commit(WINDOW, credit.send(ui.commit())));
    assert_eq!(
        actor.memory(WINDOW).ok_or("missing window")?.total(),
        0,
        "no renderer before a target"
    );

    let rgba = Target::offscreen(actor.gpu(), 16, 16);
    actor.handle(Message::Attach(WINDOW, rgba));
    let mut green = Ui::new(Size::new(8.0, 8.0), || div().size_full().bg(Color::GREEN));
    green.update();
    actor.handle(Message::Commit(
        other,
        Credit::default().send(green.commit()),
    ));
    actor.frame(0.1);

    let bgra_image = actor.image(other).ok_or("missing BGRA window")??;
    assert_near(bgra_image.pixel(1, 1), [0, 255, 0, 255], "BGRA window");
    let rgba_image = actor.image(WINDOW).ok_or("missing RGBA window")??;
    assert_near(rgba_image.pixel(4, 4), [255, 0, 0, 255], "first upload");
    assert_near(rgba_image.pixel(12, 4), BLUE, "second upload");
    Ok(())
}

#[rouge_core::test]
fn a_capture_draws_the_target_without_answering_or_disturbing_what_is_owed() -> TestResult {
    let (offset, view) = square(|it| it);
    let mut stage = ActorHarness::open(view)?.shown();
    assert_eq!(stage.actor.next_wake(0.05), None);
    stage.capture(0.05)?;
    assert_eq!(
        stage.actor.next_wake(0.05),
        Some(0.05),
        "with nothing owed the target is due again"
    );
    stage.frame(0.05);
    assert_eq!(stage.handed(), [false]);
    assert_eq!(stage.presented(), 0);
    assert!(stage.credit.available());

    offset.set(Point::new(50.0, 0.0));
    stage.sync();
    let image = stage.capture(0.1)?;
    assert_near(
        image.pixel(60, 10),
        [255, 0, 0, 255],
        "the capture shows the commit",
    );
    assert_eq!(stage.presented(), 0, "a capture acknowledges nothing");
    assert!(!stage.credit.available());
    stage.frame(0.15);
    assert_eq!(stage.acknowledged(), [(2, (100, 100), true)]);
    assert_eq!(
        stage.handed(),
        [false],
        "the commit still reaches the screen"
    );

    stage.resize(120, 80);
    stage.frame(0.2);
    stage.handed();
    stage.capture(1.0)?;
    stage.frame(1.0);
    assert_eq!(
        stage.handed(),
        [false],
        "a capture long after a resize is followed by an ordinary frame"
    );
    Ok(())
}

#[rouge_core::test]
fn a_foreign_surface_frame_between_commits_is_presented_without_an_answer() -> TestResult {
    let (mut producer, source) = TestSurface::builder().size(20, 20).build();
    let mut stage =
        ActorHarness::open(|| div().size_full().child(surface(source).size(20.0)))?.shown();
    producer.pump()?;
    assert_eq!(
        stage.actor.next_wake(0.1),
        None,
        "idle without a surface frame"
    );
    producer.present(Pattern::Solid(BLUE))?;
    assert_eq!(stage.actor.next_wake(0.1), Some(0.1));
    stage.frame(0.1);
    assert_near(stage.pixel(10, 10)?, BLUE, "the surface frame");
    assert_eq!(stage.handed(), [false]);
    assert_eq!(stage.presented(), 0, "no commit was waiting");
    Ok(())
}

fn spinning(layer: Div) -> Div {
    layer.animate(spin().duration(1.0).repeat())
}

fn spin_for(stage: &mut ActorHarness, from: f64, frames: u32) -> f64 {
    let mut now = from;
    for frame in 0..frames {
        now = from + f64::from(frame) * 0.05;
        stage.frame(now);
    }
    now + 0.05
}

type Check = (Option<f64>, f64, Wake);

#[derive(Clone, Copy, Debug)]
enum Wake {
    At(f64),
    Due,
}

fn sliding() -> Result<(ActorHarness, Signal<Point>), GpuError> {
    slide(ActorHarness::builder())
}

fn slide(builder: HarnessBuilder) -> Result<(ActorHarness, Signal<Point>), GpuError> {
    let (offset, view) = square(|it| it.transition(LINEAR));
    let mut stage = builder.build(view)?;
    offset.set(Point::new(40.0, 0.0));
    stage.sync();
    Ok((stage, offset))
}

fn square(style: impl FnOnce(Div) -> Div) -> (Signal<Point>, impl FnOnce() -> Div) {
    let offset = signal(Point::ZERO);
    let view = move || {
        let square = div().absolute().size(20.0).bg(Color::RED).layer();
        let square = square
            .translate_x(move || offset.get().x)
            .translate_y(move || offset.get().y);
        div()
            .size_full()
            .bg(Color::WHITE)
            .layer()
            .child(style(square))
    };
    (offset, view)
}

#[derive(Default)]
struct HarnessBuilder {
    warmup: Warmup,
    pacing: Pacing,
    pending: bool,
}

impl HarnessBuilder {
    fn warm(self, warmup: Warmup) -> Self {
        HarnessBuilder { warmup, ..self }
    }

    fn paced(self, pacing: Pacing) -> Self {
        HarnessBuilder { pacing, ..self }
    }

    fn handing_off(self) -> Self {
        HarnessBuilder {
            pending: true,
            ..self
        }
    }

    fn build<T: View>(self, view: impl FnOnce() -> T) -> Result<ActorHarness, GpuError> {
        let gpu = headless_gpu()?.with_warmup(self.warmup);
        let mut actor = CompositorActor::new(gpu.clone(), Surfaces::new(&gpu));
        let handoff = if self.pending {
            Handoff::Pending
        } else {
            Handoff::Shown
        };
        let (presenter, handed) = RecordingPresenter::new(handoff);
        let target = Target::offscreen(&gpu, 100, 100).with_presenter(presenter);
        let config = WindowConfig {
            pacing: self.pacing,
            ..CONFIG
        };
        actor.handle(Message::Open(WINDOW, target, config));
        let mut harness = ActorHarness {
            ui: Ui::new(Size::new(100.0, 100.0), view),
            actor,
            credit: Credit::default(),
            handed,
            frames: Vec::new(),
            announced: 0,
            time: 0.0,
        };
        harness.sync();
        Ok(harness)
    }
}

struct ActorHarness {
    ui: Ui,
    actor: CompositorActor,
    credit: Credit,
    handed: Receiver<Presenting>,
    frames: Vec<Frame>,
    announced: usize,
    time: f64,
}

impl ActorHarness {
    fn builder() -> HarnessBuilder {
        HarnessBuilder::default()
    }

    fn open<T: View>(view: impl FnOnce() -> T) -> Result<ActorHarness, GpuError> {
        HarnessBuilder::default().build(view)
    }

    fn shown(mut self) -> Self {
        self.frame(0.0);
        self.acknowledged();
        self.handed();
        self
    }

    fn send(&mut self, message: Message) {
        self.actor.handle(message);
        self.collect();
    }

    fn collect(&mut self) {
        for (_, event) in self.actor.events() {
            match event {
                CompositorEvent::Presented(frame) => {
                    self.credit.acknowledge(&frame);
                    self.frames.push(frame);
                }
                CompositorEvent::Handed => self.announced += 1,
                CompositorEvent::Surface(..) | CompositorEvent::Closed => {}
            }
        }
    }

    fn sync(&mut self) {
        self.ui.update_at(self.time);
        let commit = self.credit.send(self.ui.commit());
        self.send(Message::Commit(WINDOW, commit));
    }

    fn run(&mut self, seconds: f64) {
        for _ in 0..(seconds * 100.0).round() as usize {
            self.time += 0.01;
            self.ui.update_at(self.time);
        }
    }

    fn frame(&mut self, now: f64) {
        self.actor.frame(now);
        self.collect();
    }

    fn draw(&mut self) -> RenderStats {
        self.sync();
        self.actor.draw(WINDOW, self.time);
        self.collect();
        self.actor.stats()
    }

    fn resize(&mut self, width: u32, height: u32) {
        let scale = self.ui.scale();
        self.ui.resize((width, height), scale);
        self.sync();
    }

    fn rescale(&mut self, scale: f32) {
        self.ui.resize(self.ui.pixel_size(), scale);
        self.sync();
    }

    fn show(&mut self, visible: bool) {
        self.send(Message::Configure(
            WINDOW,
            WindowConfig { visible, ..CONFIG },
        ));
    }

    fn detach(&mut self) -> bool {
        let (reply, detached) = channel();
        self.send(Message::Detach(WINDOW, reply));
        detached.try_recv().is_ok()
    }

    fn redraw(&mut self, now: f64) -> bool {
        let (reply, drawn) = channel();
        self.ui.update_at(self.time);
        let commit = self.credit.send(self.ui.commit());
        self.send(Message::Redraw(WINDOW, commit, now, reply));
        drawn.try_recv().is_ok()
    }

    fn attach(&mut self) {
        let target = Target::offscreen(self.actor.gpu(), 100, 100);
        self.send(Message::Attach(WINDOW, target));
    }

    fn reconnect(&mut self) -> Result<(), GpuError> {
        self.ui.repaint_all();
        self.send(Message::Reconnect(headless_gpu()?));
        Ok(())
    }

    fn capture(&mut self, now: f64) -> Result<Image, Box<dyn Error>> {
        let (reply, captured) = channel();
        let respond = move |image| {
            let _ = reply.send(image);
        };
        self.send(Message::Capture(WINDOW, now, Box::new(respond)));
        Ok(captured.try_recv()?.ok_or("the window is closed")??)
    }

    fn memory(&self) -> Result<RenderMemory, &'static str> {
        self.actor.memory(WINDOW).ok_or("the window is closed")
    }

    fn acknowledged(&mut self) -> Vec<(u64, (u32, u32), bool)> {
        let frame = |frame: Frame| (frame.seq, frame.size, frame.composite.is_some());
        take(&mut self.frames).into_iter().map(frame).collect()
    }

    fn presented(&mut self) -> usize {
        self.acknowledged().len()
    }

    fn announced(&mut self) -> usize {
        take(&mut self.announced)
    }

    fn handed(&mut self) -> Vec<bool> {
        let handed = self.handed.try_iter();
        handed.map(|presenting| presenting.geometry).collect()
    }

    fn image(&self) -> Result<Image, Box<dyn Error>> {
        Ok(self.actor.image(WINDOW).ok_or("the window is closed")??)
    }

    fn pixel(&self, x: u32, y: u32) -> Result<[u8; 4], Box<dyn Error>> {
        Ok(self.image()?.pixel(x, y))
    }
}
