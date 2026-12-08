use crate::common::spin;
use rouge_core::testing::{
    BLUE, GREEN, LINEAR, RED, TestError, TestResult, TestUi, TestUiBuilder, WHITE, assert_near,
};
use rouge_core::{
    AnyEffect, BlendMode, Blur, Color, ColorMatrix, Corners, Div, Glass, Inputs, Keyframes,
    LayoutTransition, Link, Mask, Point, Pose, ScrollHandle, Scrollable, ShaderEffect, Spring,
    Styled, View, Wake, anchor, div, each, scroll, scroll_handle, show,
};
use rouge_reactive::{ReadSignal, Signal, signal};
use rouge_render::{Command, RenderStats};
use std::error::Error;

#[rouge_core::test]
fn a_translucent_group_rasterizes_once_and_reuses_its_texture_as_it_fades_and_slides() -> TestResult
{
    let (x, opacity, overlap) = (signal(0.0), signal(1.0), signal(true));
    let mut ui = layer_at(10.0, 10.0, move |it| {
        let it = it.w(60.0).h(40.0).transition(LINEAR);
        let it = it
            .translate_x(move || x.get())
            .opacity(move || opacity.get());
        it.when(move || !overlap.get(), |style| style.bg(Color::RED))
            .child(show(move || overlap.get(), overlapping))
    });
    opacity.set(0.5);
    ui.run(1.1);
    let stats = ui.draw()?;
    assert_eq!(
        (stats.groups, stats.group_passes),
        (1, 1),
        "rasterized once"
    );
    let img = ui.render()?;
    assert_near(
        img.pixel(20, 20),
        [255, 127, 127, 255],
        "red at half opacity",
    );
    assert_near(
        img.pixel(40, 20),
        [127, 127, 255, 255],
        "blue hides the red beneath it",
    );
    assert_eq!(img.pixel(80, 20), WHITE);
    assert_eq!(
        ui.draw()?.group_passes,
        0,
        "an unchanged group reuses its texture"
    );

    opacity.set(0.25);
    ui.run(1.1);
    assert_eq!(
        ui.draw()?.group_passes,
        0,
        "opacity alone does not re-rasterize"
    );
    assert_near(ui.pixel(40, 20)?, [191, 191, 255, 255], "faded further");

    x.set(20.0);
    opacity.set(0.8);
    for _ in 0..11 {
        ui.run(0.1);
        assert_eq!(ui.draw()?.group_passes, 0, "moved, not re-rendered");
    }
    assert!(!ui.is_animating());
    let img = ui.render()?;
    assert_eq!(img.pixel(20, 20), WHITE, "the red half left its old place");
    assert_near(img.pixel(35, 20), [255, 51, 51, 255], "red at 0.8");
    assert_near(img.pixel(70, 20), [51, 51, 255, 255], "blue on top");

    opacity.set(0.0);
    ui.run(1.1);
    assert_eq!(ui.draw()?.groups, 0, "hidden");
    opacity.set(0.5);
    ui.run(1.1);
    let stats = ui.draw()?;
    assert_eq!(
        (stats.groups, stats.group_passes),
        (1, 0),
        "shown again from the cache"
    );

    overlap.set(false);
    ui.run(1.1);
    let stats = ui.draw()?;
    assert_eq!(stats.groups, 0, "a single primitive cannot overlap itself");
    Ok(())
}

#[rouge_core::test]
fn opaque_layers_are_replayed_directly_unless_asked_to_rasterize() -> TestResult {
    let mut direct = layer_at(0.0, 0.0, |it| it.w(60.0).h(40.0).child(overlapping()));
    assert_eq!(direct.draw()?.groups, 0);
    let direct = direct.render()?;

    let x = signal(0.0);
    let mut raster = layer_at(0.0, 0.0, move |it| {
        let it = it.w(60.0).h(40.0).rasterize();
        it.translate_x(move || x.get()).child(overlapping())
    });
    x.set(20.0);
    assert_eq!(drawn(&mut raster)?.groups, 1);
    let rasterized = raster.render()?;
    assert_eq!(direct.pixel(30, 10), BLUE);
    assert_eq!(
        rasterized.pixel(50, 10),
        BLUE,
        "the texture is drawn where the layer is"
    );
    assert_eq!(rasterized.pixel(10, 10), WHITE);
    assert_eq!(
        rasterized.pixel(79, 39),
        BLUE,
        "pixel exact at the far corner"
    );
    assert_eq!(rasterized.pixel(80, 40), WHITE);
    Ok(())
}

#[rouge_core::test]
fn nested_layers_are_clipped_by_their_parent() -> TestResult {
    let shift = signal(0.0_f32);
    let mut ui = stage(move || {
        let clip = div()
            .absolute()
            .left(10.0)
            .top(10.0)
            .size(20.0)
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left(-10.0)
                    .top(-10.0)
                    .size(60.0)
                    .bg(Color::RED)
                    .layer(),
            );
        let shifted = div()
            .size_full()
            .bg(Color::WHITE)
            .layer()
            .translate_x(move || shift.get())
            .child(clip);
        div().size_full().bg(Color::TRANSPARENT).child(shifted)
    });
    let img = ui.render()?;
    assert_eq!(img.pixel(15, 15), RED);
    assert_eq!(img.pixel(5, 15), WHITE, "left of the clip");
    assert_eq!(img.pixel(35, 35), WHITE, "beyond the clip");

    shift.set(30.0);
    ui.advance(0.0);
    let img = ui.render()?;
    assert_eq!(
        img.pixel(45, 15),
        RED,
        "the clip moves with the layer that owns it"
    );
    assert_eq!(img.pixel(15, 15), [0, 0, 0, 0], "nothing left behind");
    Ok(())
}

#[rouge_core::test]
fn one_shot_and_looping_keyframes_hold_settle_and_stay_in_phase() -> TestResult {
    let slide = Keyframes::new()
        .at(0.0, |pose| pose.translate_x(0.0))
        .at(1.0, |pose| pose.translate_x(60.0))
        .duration(1.0);
    let offset = signal(0.0_f32);
    let mut ui = TestUiBuilder::default()
        .size(120.0, 60.0)
        .clear(Color::WHITE)
        .build(move || {
            div().size_full().child(
                div()
                    .test_id("one-shot")
                    .size(20.0)
                    .bg(Color::RED)
                    .translate_x(move || offset.get())
                    .animate(slide.clone()),
            )
        });
    ui.run(0.5);
    assert!((ui.rect_of("one-shot")?.origin.x - 30.0).abs() < 0.01);
    assert_eq!(ui.first_x(RED, 10)?, 30);
    ui.run(0.6);
    assert!((ui.rect_of("one-shot")?.origin.x - 60.0).abs() < 0.01);
    assert_eq!(ui.first_x(RED, 10)?, 60, "fills forwards");
    assert!(!ui.is_animating());

    offset.set(25.0);
    ui.advance(0.0);
    assert!((ui.rect_of("one-shot")?.origin.x - 25.0).abs() < 0.01);
    assert_eq!(
        ui.first_x(RED, 10)?,
        25,
        "the finished keyframes are dropped on both models"
    );

    let steps = Keyframes::new()
        .at(0.0, |pose| pose.translate_x(0.0))
        .at(0.5, |pose| pose.translate_x(0.0))
        .at(0.5, |pose| pose.translate_x(10.0))
        .at(1.0, |pose| pose.translate_x(10.0))
        .duration(0.2)
        .repeat();
    let second = signal(false);
    let mut looped = TestUiBuilder::default()
        .size(100.0, 60.0)
        .clear(Color::WHITE)
        .build(move || {
            let steps_b = steps.clone();
            div()
                .size_full()
                .child(
                    div()
                        .test_id("first")
                        .absolute()
                        .left(0.0)
                        .top(0.0)
                        .size(20.0)
                        .bg(Color::RED)
                        .animate(steps.clone()),
                )
                .child(show(
                    move || second.get(),
                    move || {
                        div()
                            .test_id("second")
                            .absolute()
                            .left(0.0)
                            .top(30.0)
                            .size(20.0)
                            .bg(Color::BLUE)
                            .animate(steps_b.clone())
                    },
                ))
        });
    assert!(looped.is_animating(), "a loop never settles");
    looped.run(0.33);
    second.set(true);
    looped.advance(0.0);
    for frame in 0..40 {
        looped.run(0.01);
        assert_eq!(
            looped.rect_of("first")?.origin.x,
            looped.rect_of("second")?.origin.x,
            "frame {frame}"
        );
    }
    Ok(())
}

#[rouge_core::test]
fn removing_an_animating_or_exiting_subtree_leaves_nothing_to_wake_for() -> TestResult {
    let (outer, inner) = (signal(true), signal(true));
    let mut ui = TestUi::canvas(move || {
        div().size_full().child(show(
            move || outer.get(),
            move || {
                div().size(40.0).layer().child(
                    show(move || inner.get(), || div().size(20.0).bg(Color::RED))
                        .exit(Pose::new().opacity(0.0), LINEAR),
                )
            },
        ))
    });
    inner.set(false);
    ui.advance(0.0);
    assert!(ui.is_animating(), "child is exiting");
    outer.set(false);
    ui.advance(0.0);
    assert_eq!(ui.stats().layers, 1);
    assert_eq!(ui.next_frame(), Wake::Idle);
    Ok(())
}

#[rouge_core::test]
fn an_interrupted_spring_carries_its_value_and_velocity_to_the_new_target() -> TestResult {
    let target = signal(0.0_f32);
    let mut ui = TestUiBuilder::default()
        .size(160.0, 40.0)
        .clear(Color::WHITE)
        .build(move || {
            div().size_full().child(
                div()
                    .test_id("box")
                    .size(20.0)
                    .bg(Color::RED)
                    .translate_x(move || target.get())
                    .transition(Spring::smooth()),
            )
        });
    target.set(100.0);
    ui.run(0.1);
    let before = ui.rect_of("box")?.origin.x;
    assert_eq!(
        ui.first_x(RED, 10)?,
        before.round() as u32,
        "compositor matches UI mid-spring"
    );

    target.set(0.0);
    ui.advance(0.0);
    assert_eq!(ui.rect_of("box")?.origin.x, before, "it does not jump");
    ui.advance(0.01);
    assert!(
        ui.rect_of("box")?.origin.x > before,
        "it keeps moving toward the old target before turning back"
    );
    ui.wait_for_idle()?;
    assert!(ui.rect_of("box")?.origin.x.abs() < 0.01);
    assert_eq!(ui.first_x(RED, 10)?, 0, "settled back at origin");
    Ok(())
}

#[rouge_core::test]
fn layout_transitions_can_animate_size_by_stretching_the_layer() -> TestResult {
    let wide = signal(false);
    let mut ui = TestUiBuilder::default()
        .size(100.0, 40.0)
        .clear(Color::WHITE)
        .build(move || {
            div().size_full().child(
                div()
                    .h(20.0)
                    .w(move || if wide.get() { 40.0 } else { 20.0 })
                    .bg(Color::RED)
                    .layout_transition(LayoutTransition::new(LINEAR).size()),
            )
        });
    wide.set(true);
    ui.advance(0.0);
    let edge = |ui: &mut TestUi, inside: u32| {
        let img = ui.render()?;
        Ok::<_, Box<dyn Error>>((img.pixel(inside, 10), img.pixel(inside + 2, 10)))
    };
    assert_eq!(
        edge(&mut ui, 18)?,
        (RED, WHITE),
        "content starts at half its new width"
    );
    ui.run(0.5);
    assert_eq!(
        edge(&mut ui, 28)?,
        (RED, WHITE),
        "three quarters of the way"
    );
    ui.run(0.6);
    assert_eq!(edge(&mut ui, 38)?, (RED, WHITE), "and settles unstretched");
    assert!(!ui.is_animating());
    Ok(())
}

#[rouge_core::test]
fn fill_and_corner_radius_animate_without_uploading_instances() -> TestResult {
    let styled = signal(false);
    let mut ui = stage(move || {
        let box_view = div()
            .size(40.0)
            .layer()
            .bg(move || {
                if styled.get() {
                    Color::BLUE
                } else {
                    Color::RED
                }
            })
            .rounded(move || {
                if styled.get() {
                    Corners::all(20.0)
                } else {
                    Corners::ZERO
                }
            })
            .transition(LINEAR);
        div().size_full().bg(Color::WHITE).child(box_view)
    });
    assert_eq!((ui.pixel(20, 20)?, ui.pixel(1, 1)?), (RED, RED));

    styled.set(true);
    ui.run(0.5);
    let stats = ui.draw()?;
    assert_eq!(
        stats.instance_bytes_uploaded, 0,
        "the draw list is untouched"
    );
    assert_near(
        ui.pixel(20, 20)?,
        [128, 0, 128, 255],
        "halfway between red and blue",
    );
    assert_eq!(ui.pixel(1, 1)?, WHITE, "the corner is already cut");
    ui.run(0.6);
    assert_eq!(ui.pixel(20, 20)?, BLUE);
    assert_eq!(ui.pixel(5, 5)?, WHITE, "a full circle");
    assert!(!ui.is_animating());
    Ok(())
}

#[rouge_core::test]
fn content_blur_spreads_past_the_layer_and_is_cached() -> TestResult {
    let mut ui = square(|it| it.effect(Blur::new(4.0)));
    let stats = ui.draw()?;
    assert_eq!(
        (stats.groups, stats.group_passes, stats.content_blurs),
        (1, 1, 1)
    );
    let img = ui.render()?;
    let green = |x, y| img.pixel(x, y)[1];
    assert!(
        green(50, 50) < 40,
        "mostly red in the middle: {:?}",
        img.pixel(50, 50)
    );
    assert!(
        (60..200).contains(&green(40, 50)),
        "a soft edge: {:?}",
        img.pixel(40, 50)
    );
    assert!(
        (200..255).contains(&green(36, 50)),
        "bleeding outside the layer: {:?}",
        img.pixel(36, 50)
    );
    assert_eq!(img.pixel(20, 50), WHITE, "but not far");

    let stats = ui.draw()?;
    assert_eq!(
        (stats.group_passes, stats.content_blurs),
        (0, 0),
        "nothing changed, nothing re-rendered"
    );
    Ok(())
}

#[rouge_core::test]
fn effect_parameters_animate_with_the_layer_transition() -> TestResult {
    let effect = signal(AnyEffect::new(ColorMatrix::saturate(1.0)));
    let mut ui = square(move |it| it.transition(LINEAR).effect(effect));
    ui.draw()?;
    effect.set(AnyEffect::new(ColorMatrix::grayscale()));
    ui.advance(0.0);
    assert!(ui.is_animating());
    assert_eq!(ui.pixel(50, 50)?, RED, "starts from the old parameters");
    ui.run(0.5);
    let stats = ui.draw()?;
    assert_eq!(
        stats.group_passes, 0,
        "only the effect is re-run, the content is not re-rendered"
    );
    assert_near(ui.pixel(50, 50)?, [155, 27, 27, 255], "half desaturated");
    ui.run(0.6);
    assert_near(ui.pixel(50, 50)?, [54, 54, 54, 255], "red at its luma");
    assert!(!ui.is_animating());
    Ok(())
}

#[rouge_core::test]
fn layer_origins_snap_to_device_pixels() -> TestResult {
    let img = layer_at(10.4, 0.0, |it| it.bg(Color::RED)).render()?;
    assert_eq!(
        (img.pixel(9, 10), img.pixel(10, 10)),
        (WHITE, RED),
        "crisp left edge"
    );
    assert_eq!(
        (img.pixel(29, 10), img.pixel(30, 10)),
        (RED, WHITE),
        "crisp right edge"
    );
    Ok(())
}

#[rouge_core::test]
fn a_clocked_effect_runs_on_compositor_time_until_it_is_removed() -> TestResult {
    let effect = signal(AnyEffect::new(Sweep));
    let mut ui = square(move |it| it.effect(effect));
    assert!(ui.is_animating(), "a clock never settles");
    assert_eq!(ui.pixel(42, 50)?, RED, "nothing swept yet");

    ui.run(0.5);
    effect.set(AnyEffect::new(Sweep));
    ui.advance(0.0);
    let img = ui.render()?;
    assert_eq!(
        (img.pixel(42, 50), img.pixel(58, 50)),
        (BLUE, RED),
        "half swept, and applying it again keeps its time"
    );

    effect.set(AnyEffect::none());
    ui.run(0.1);
    assert!(!ui.is_animating());
    Ok(())
}

#[rouge_core::test]
fn effects_chain_in_order_before_the_mask() -> TestResult {
    let fade = Mask::linear_gradient(Point::new(0.0, 0.0), Point::new(1.0, 0.0));
    let (second, mask) = (
        signal(AnyEffect::new(ColorMatrix::invert())),
        signal(Some(fade)),
    );
    let mut ui = square(move |it| {
        let it = it.effect(ColorMatrix::grayscale()).effect(second);
        it.mask(mask)
    });
    let stats = ui.draw()?;
    assert_eq!(
        (stats.groups, stats.group_passes),
        (3, 3),
        "one stage per effect"
    );
    let img = ui.render()?;
    assert_near(
        img.pixel(40, 50),
        [203, 203, 203, 255],
        "gray then inverted, nearly opaque on the left",
    );
    assert_near(
        img.pixel(59, 50),
        [254, 254, 254, 255],
        "faded out on the right",
    );

    second.set(AnyEffect::none());
    mask.set(None);
    ui.advance(0.0);
    assert_near(
        ui.pixel(59, 50)?,
        [54, 54, 54, 255],
        "removing a stage restores the rest",
    );
    Ok(())
}

#[rouge_core::test]
fn a_fresh_outer_stage_keeps_its_inner_stage_cached() -> TestResult {
    let first = signal(AnyEffect::new(ColorMatrix::saturate(1.0)));
    let mut ui = square(move |it| it.effect(first).effect(ColorMatrix::invert()));
    assert_eq!(ui.draw()?.group_passes, 2);
    for _ in 0..3 {
        assert_eq!(ui.draw()?.group_passes, 0, "nothing changed");
    }
    first.set(AnyEffect::new(ColorMatrix::saturate(0.5)));
    assert_eq!(
        drawn(&mut ui)?.group_passes,
        1,
        "only the outer stage reads the changed effect"
    );
    Ok(())
}

#[rouge_core::test]
fn masks_can_clip_to_the_rounded_shape_or_fade_radially() -> TestResult {
    let (radii, mask) = (signal(Corners::all(10.0)), signal(Some(Mask::shape())));
    let mut ui = square(move |it| it.rounded(move || radii.get()).mask(mask));
    assert_eq!((ui.pixel(50, 50)?, ui.pixel(41, 41)?), (RED, WHITE));

    let spot = Mask::radial_gradient(Point::new(0.5, 0.5), 0.5)
        .stops(0.5, 1.0)
        .invert();
    radii.set(Corners::ZERO);
    mask.set(Some(spot));
    ui.advance(0.0);
    assert_eq!(
        (ui.pixel(50, 50)?, ui.pixel(41, 41)?),
        (WHITE, RED),
        "inverted"
    );
    Ok(())
}

#[rouge_core::test]
fn blend_modes_mix_with_what_is_behind() -> TestResult {
    let blend = signal(None::<BlendMode>);
    let mut ui = stage(move || {
        let right = div()
            .absolute()
            .left(50.0)
            .top(0.0)
            .w(50.0)
            .h(100.0)
            .bg(Color::new(0.5, 0.5, 0.5, 1.0));
        let top = div()
            .absolute()
            .left(40.0)
            .top(40.0)
            .size(20.0)
            .bg(Color::new(1.0, 0.5, 0.0, 1.0))
            .blend(blend);
        div().size_full().bg(Color::WHITE).child(right).child(top)
    });
    let mut mixed = |mode: BlendMode| {
        blend.set(Some(mode));
        let stats = drawn(&mut ui)?;
        let img = ui.render()?;
        Ok::<_, Box<dyn Error>>(((img.pixel(45, 50), img.pixel(55, 50)), stats))
    };
    let ((on_white, on_gray), stats) = mixed(BlendMode::Multiply)?;
    assert_eq!(
        stats.backdrop_passes, 1,
        "reading the backdrop breaks the pass once"
    );
    assert_near(
        on_white,
        [255, 128, 0, 255],
        "multiplying by white changes nothing",
    );
    assert_near(on_gray, [128, 64, 0, 255], "multiplying by gray halves it");
    let ((on_white, on_gray), stats) = mixed(BlendMode::Difference)?;
    assert_eq!(
        (stats.backdrop_passes, stats.backdrops_reused),
        (0, 1),
        "the copy behind is still good"
    );
    assert_near(
        on_white,
        [0, 128, 255, 255],
        "difference from white inverts",
    );
    assert_near(on_gray, [128, 0, 128, 255], "difference from gray");
    let ((on_white, on_gray), _) = mixed(BlendMode::Screen)?;
    assert_near(
        on_white,
        [255, 255, 255, 255],
        "screen on white stays white",
    );
    assert_near(on_gray, [255, 191, 128, 255], "screen on gray lightens");
    Ok(())
}

#[rouge_core::test]
fn a_custom_effect_reaches_its_uniforms_and_rebuilds_commands_only_when_a_slot_changes()
-> TestResult {
    let (x, effect, mask) = (signal(0.0), signal(AnyEffect::none()), signal(None));
    let mut ui = square(move |it| it.translate_x(move || x.get()).effect(effect).mask(mask));
    ui.draw()?;
    assert_eq!(ui.draw()?.emitted, 0, "a settled scene emits nothing");

    effect.set(AnyEffect::new(stripes(Color::BLUE)));
    assert!(drawn(&mut ui)?.emitted > 0, "adding an effect rebuilds");
    let img = ui.render()?;
    assert_eq!(img.pixel(42, 50), RED, "the first stripe keeps the content");
    assert_eq!(
        img.pixel(47, 50),
        BLUE,
        "the second takes the uniform color"
    );
    assert_eq!(img.pixel(52, 50), RED);
    assert_eq!(img.pixel(47, 30), WHITE, "nothing outside the content");

    effect.set(AnyEffect::new(stripes(Color::GREEN)));
    assert_eq!(
        drawn(&mut ui)?.emitted,
        0,
        "new parameters reuse the commands"
    );
    assert_eq!(ui.pixel(47, 50)?, GREEN, "but reach the pixels");

    x.set(5.0);
    ui.advance(0.0);
    assert_eq!(ui.pixel(47, 50)?, RED, "local coordinates follow the layer");

    mask.set(Some(Mask::shape()));
    assert!(drawn(&mut ui)?.emitted > 0, "another slot rebuilds");

    mask.set(None);
    effect.set(AnyEffect::none());
    assert!(drawn(&mut ui)?.emitted > 0, "removing effects rebuilds");
    assert_eq!(ui.pixel(52, 50)?, RED);
    Ok(())
}

#[rouge_core::test]
fn a_page_emits_commands_only_when_a_layer_enters_or_leaves_a_group() -> TestResult {
    let mut page = Page::mount(PageState::default());
    let first = page.ui.draw()?;
    let total = page.ui.commands()?.len();
    assert_eq!(
        first.emitted as usize, total,
        "the first frame is built whole"
    );
    page.apply(SLIDE)?;
    for _ in 0..4 {
        page.ui.run(0.1);
        assert_eq!(page.ui.draw()?.emitted, 0, "only the node table moves");
    }
    page.ui.run(1.0);
    assert_eq!(page.ui.draw()?.emitted, 0, "nor once it settles");

    page.apply(Step::Set(|s| s.panel.opacity = 0.0))?;
    let grouped = page.ui.draw()?.emitted;
    assert_eq!(page.ui.commands()?.len(), total + 1, "the panel is grouped");
    assert_eq!(grouped, 2, "only the panel and the root are built again");
    let hidden = page.ui.render()?;
    page.apply(Step::Set(|s| s.panel.opacity = 0.5))?;
    assert_eq!(
        page.ui.draw()?.emitted,
        0,
        "fading in from zero builds nothing"
    );
    assert!(page.ui.render()? != hidden, "but shows the panel");
    page.apply(Step::Set(|s| s.panel.opacity = 1.0))?;
    assert_eq!(
        page.ui.draw()?.emitted,
        1,
        "an opaque panel is drawn directly"
    );
    assert_eq!(page.ui.commands()?.len(), total);
    assert_eq!(page.ui.draw()?.emitted, 0, "and stays so");
    Ok(())
}

#[rouge_core::test]
fn effects_and_glass_mutations_match_a_fresh_build() -> TestResult {
    retained_matches_fresh(&[
        (
            "add content effect on tile 5",
            Step::Set(|s| s.tile5_effect = AnyEffect::new(stripes(Color::BLUE))),
        ),
        (
            "retune content effect on tile 5",
            Step::Set(|s| s.tile5_effect = AnyEffect::new(stripes(Color::GREEN))),
        ),
        (
            "add blend mode on tile 6",
            Step::Set(|s| s.tile6_blend = Some(BlendMode::Multiply)),
        ),
        (
            "retune blend mode on tile 6",
            Step::Set(|s| s.tile6_blend = Some(BlendMode::Screen)),
        ),
        (
            "remove blend mode on tile 6",
            Step::Set(|s| s.tile6_blend = None),
        ),
        (
            "remove content effect on tile 5",
            Step::Set(|s| s.tile5_effect = AnyEffect::none()),
        ),
        ("show glass over panel", Step::Set(|s| s.glass = true)),
        (
            "recolor tile 5 under glass to green",
            Step::Set(|s| s.tile5_color = Color::GREEN),
        ),
        (
            "recolor tile 5 under glass to blue",
            Step::Set(|s| s.tile5_color = Color::BLUE),
        ),
        ("scroll rows beside glass", Step::Scroll(60.0)),
        (
            "recolor tile 10 under glass to black",
            Step::Set(|s| s.tile10_color = Color::BLACK),
        ),
        ("hide glass", Step::Set(|s| s.glass = false)),
        (
            "recolor tile 5 without glass",
            Step::Set(|s| s.tile5_color = Color::GREEN),
        ),
        ("show glass again", Step::Set(|s| s.glass = true)),
    ])
}

#[rouge_core::test]
fn motion_scroll_and_follower_mutations_match_a_fresh_build() -> TestResult {
    retained_matches_fresh(&[
        ("move leader up", Step::Set(|s| s.mover.y = -30.0)),
        ("slide leader", SLIDE),
        ("advance mid-slide", LATER),
        ("nudge panel", Step::Set(|s| s.panel.x = 4.0)),
        ("settle slide", Step::Run(1.0)),
        ("relink follower above", Step::Set(|s| s.follower_y = -12.0)),
        ("relink follower below", Step::Set(|s| s.follower_y = 22.0)),
        ("scroll rows to 60", Step::Scroll(60.0)),
        ("scroll rows to 260", Step::Scroll(260.0)),
        ("scroll rows back to 0", Step::Scroll(0.0)),
        ("fling scroller", Step::Fling),
        ("advance mid-fling 1", LATER),
        ("advance mid-fling 2", LATER),
        (
            "start offscreen spin on last row",
            Step::Set(|s| s.rows.last_spinning = true),
        ),
        ("advance while spinner offscreen", LATER),
        ("scroll spinner into view", Step::Scroll(300.0)),
        ("advance while spinner visible", LATER),
    ])
}

#[rouge_core::test]
fn tree_structure_and_exit_mutations_match_a_fresh_build() -> TestResult {
    retained_matches_fresh(&[
        (
            "widen tile 5 content",
            Step::Set(|s| s.tile5_mode = TileMode::Wide),
        ),
        (
            "empty tile 5 content",
            Step::Set(|s| s.tile5_mode = TileMode::Empty),
        ),
        (
            "widen row 0 content",
            Step::Set(|s| s.rows.first_wide = true),
        ),
        ("add tile to panel", ADD_TILE),
        ("reverse panel tiles", Step::Set(|s| s.tiles.reverse())),
        (
            "remove tile 3",
            Step::Set(|s| s.tiles.retain(|id| *id != 3)),
        ),
        (
            "reparent tile 0 to root",
            Step::Set(|s| {
                s.tile0_on_root = true;
                s.tiles.retain(|id| *id != 0);
            }),
        ),
        (
            "reparent tile 0 back to panel",
            Step::Set(|s| {
                s.tile0_on_root = false;
                s.tiles.insert(0, 0);
            }),
        ),
        ("exit tile 0", Step::Set(|s| s.tiles.retain(|id| *id != 0))),
        ("advance mid-exit", Step::Run(0.5)),
        ("advance past exit", Step::Run(0.6)),
        ("add tile while follower tracks slide", ADD_TILE),
        ("slide leader after panel rebuild", SLIDE),
        ("advance mid-slide with follower", LATER),
        (
            "fade tile 2 mid-slide",
            Step::Set(|s| s.tile2_opacity = 0.5),
        ),
        ("advance after tile 2 fade", LATER),
    ])
}

#[rouge_core::test]
fn viewport_clip_and_recovery_mutations_match_a_fresh_build() -> TestResult {
    retained_matches_fresh(&[
        ("fade panel to 0.5", Step::Set(|s| s.panel.opacity = 0.5)),
        ("fade panel to 0.0", Step::Set(|s| s.panel.opacity = 0.0)),
        (
            "restore panel opacity",
            Step::Set(|s| s.panel.opacity = 1.0),
        ),
        (
            "clip scroller tightly",
            Step::Set(|s| s.rows.clipped = true),
        ),
        (
            "clip grouped panel to empty corner",
            Step::Set(|s| {
                s.panel.opacity = 0.5;
                s.panel.clipped = true;
            }),
        ),
        (
            "refill clipped panel",
            Step::Set(|s| s.panel.clipped = false),
        ),
        ("resize window to 80x60", Step::Resize(80, 60)),
        ("rescale window to 2x", Step::Rescale(2.0)),
        ("rescale window to 1x", Step::Rescale(1.0)),
        ("slide before trim", SLIDE),
        ("trim renderer caches", Step::Trim),
        ("advance after trim", Step::Run(0.1)),
        ("reconnect gpu", Step::Reconnect),
        ("advance after reconnect", Step::Run(0.1)),
    ])
}

#[rouge_core::test]
fn flinging_a_scroller_of_promoted_rows_emits_nothing_and_does_no_layout_or_paint() -> TestResult {
    let mut ui = TestUi::new(|| {
        let rows = (0..200).map(|index| {
            let color = if index % 2 == 0 {
                Color::RED
            } else {
                Color::BLUE
            };
            div().h(20.0).flex_shrink(0.0).bg(color).layer()
        });
        scroll().size_full().flex().col().children(rows)
    });
    ui.draw()?;
    ui.pointer_moved(Point::new(50.0, 50.0));
    ui.flick(Point::new(0.0, -40.0), 0.05);
    ui.draw()?;
    let before = ui.render()?;
    for _ in 0..5 {
        let (_, work) = ui.measure(|ui| ui.advance(0.016))?;
        work.at_most(&[("layouts", 0), ("paints", 0), ("render.emitted", 0)])?;
    }
    assert!(ui.render()? != before, "the rows kept moving");
    Ok(())
}

#[rouge_core::test]
fn fading_a_container_of_promoted_children_copies_their_commands_into_its_group() -> TestResult {
    let faded = signal(false);
    let mut ui = TestUi::new(move || {
        let tiles = (0..50).map(|index| {
            let x = (index % 10) as f32 * 8.0;
            let y = (index / 10) as f32 * 8.0;
            div()
                .absolute()
                .left(x)
                .top(y)
                .size(12.0)
                .bg(Color::RED)
                .layer()
        });
        let opacity = move || if faded.get() { 0.2 } else { 1.0 };
        div()
            .size_full()
            .opacity(opacity)
            .transition(LINEAR)
            .children(tiles)
    });
    let before = ui.commands()?.len();
    let ((), start) = ui.measure(|ui| {
        faded.set(true);
        ui.advance(0.1);
    })?;
    assert_eq!(
        ui.commands()?.len(),
        before + 1,
        "the container draws through a group"
    );
    start.at_most(&[("render.emitted", 1)])?;
    let mut images = vec![ui.render()?];
    for _ in 0..3 {
        let (_, work) = ui.measure(|ui| ui.advance(0.1))?;
        work.at_most(&[("layouts", 0), ("paints", 0), ("render.emitted", 0)])?;
        images.push(ui.render()?);
    }
    assert!(images[0] != images[3], "while it fades");
    Ok(())
}

#[rouge_core::test]
fn lifting_one_child_among_many_promoted_rows_builds_only_its_branch() -> TestResult {
    let lifted = signal(false);
    let rows = move || {
        let rows = (0..120).map(move |index| {
            let mark = div()
                .size(8.0)
                .bg(Color::BLACK)
                .translate_x(move || if lifted.get() && index == 3 { 6.0 } else { 0.0 })
                .transition(LINEAR);
            let color = if index % 2 == 0 {
                Color::RED
            } else {
                Color::BLUE
            };
            div().h(20.0).flex_shrink(0.0).bg(color).child(mark).layer()
        });
        scroll().size_full().flex().col().children(rows)
    };
    let mut ui = TestUi::new(rows);
    let before = ui.commands()?.len();
    let ((), lift) = ui.measure(|ui| {
        lifted.set(true);
        ui.advance(0.05);
    })?;
    assert!(ui.commands()?.len() > before, "the mark has its own layer");
    lift.at_most(&[("render.emitted", 8)])?;
    ui.advance(1.0);
    let ((), settle) = ui.measure(|ui| {
        lifted.set(false);
        ui.advance(1.0);
    })?;
    settle.at_most(&[("render.emitted", 8)])?;
    assert_eq!(ui.commands()?.len(), before, "and gives it up at rest");
    let mut fresh = TestUi::new(rows);
    assert!(
        ui.render()? == fresh.render()?,
        "the rows match a fresh frame"
    );
    Ok(())
}

fn overlapping() -> Div {
    div()
        .size_full()
        .child(
            div()
                .absolute()
                .left(0.0)
                .top(0.0)
                .size(40.0)
                .bg(Color::RED),
        )
        .child(
            div()
                .absolute()
                .left(20.0)
                .top(0.0)
                .size(40.0)
                .bg(Color::BLUE),
        )
}

struct Sweep;

impl ShaderEffect for Sweep {
    const WGSL: &'static str = "
        fn effect(in: EffectInput) -> vec4<f32> {
            let swept = step(in.uv.x, param(0).x);
            return mix(sample_content(in.local), vec4<f32>(0.0, 0.0, 1.0, 1.0), swept);
        }
    ";
    const INPUTS: Inputs = Inputs::CONTENT;
    const CLOCK: Option<usize> = Some(0);
}

struct Stripes {
    period: f32,
    tint: Color,
}

impl ShaderEffect for Stripes {
    const WGSL: &'static str = "
        fn effect(in: EffectInput) -> vec4<f32> {
            let content = sample_content(in.local);
            let odd = floor(in.local.x * 2.0 / param(0).x) % 2.0;
            return mix(content, param(1) * content.a, odd);
        }
    ";
    const INPUTS: Inputs = Inputs::CONTENT;

    fn uniforms(&self, uniforms: &mut [f32; 16]) {
        uniforms[0] = self.period;
        uniforms[4..8].copy_from_slice(&self.tint.to_array());
    }
}

fn stripes(tint: Color) -> Stripes {
    Stripes { period: 10.0, tint }
}

const TILES: usize = 16;
const ROWS: usize = 8;
const SLIDE: Step = Step::Set(|s| s.mover.x = 30.0);
const LATER: Step = Step::Run(0.2);
const ADD_TILE: Step = Step::Set(|s| {
    let next = s.tiles.iter().max().map_or(TILES, |id| (id + 1).max(TILES));
    s.tiles.push(next);
});

#[derive(Clone, Copy)]
enum Step {
    Set(fn(&mut PageState)),
    Scroll(f32),
    Run(f64),
    Fling,
    Resize(u32, u32),
    Rescale(f32),
    Trim,
    Reconnect,
}

#[derive(Clone, Copy, PartialEq)]
enum TileMode {
    Normal,
    Wide,
    Empty,
}

#[derive(Clone)]
struct PageState {
    tiles: Vec<usize>,
    tile0_on_root: bool,
    tile2_opacity: f32,
    tile5_effect: AnyEffect,
    tile5_color: Color,
    tile5_mode: TileMode,
    tile6_blend: Option<BlendMode>,
    tile10_color: Color,
    rows: Rows,
    mover: Point,
    follower_y: f32,
    panel: Panel,
    glass: bool,
    scroll: Point,
    window: (u32, u32),
    scale: f32,
    clock: f64,
}

#[derive(Clone, Copy)]
struct Panel {
    x: f32,
    opacity: f32,
    clipped: bool,
}

#[derive(Clone, Copy, Default)]
struct Rows {
    first_wide: bool,
    last_spinning: bool,
    clipped: bool,
}

impl Default for PageState {
    fn default() -> Self {
        PageState {
            tiles: (0..TILES).collect(),
            tile0_on_root: false,
            tile2_opacity: 1.0,
            tile5_effect: AnyEffect::none(),
            tile5_color: Color::BLUE,
            tile5_mode: TileMode::Normal,
            tile6_blend: None,
            tile10_color: Color::BLUE,
            rows: Rows::default(),
            mover: Point::ZERO,
            follower_y: 22.0,
            panel: Panel {
                x: 0.0,
                opacity: 1.0,
                clipped: false,
            },
            glass: false,
            scroll: Point::ZERO,
            window: (100, 100),
            scale: 1.0,
            clock: 0.0,
        }
    }
}

struct Page {
    ui: TestUi,
    state: Signal<PageState>,
    handle: ScrollHandle,
}

impl Page {
    fn mount(at: PageState) -> Page {
        let (width, height) = at.window;
        let (scroll, scale, clock) = (at.scroll, at.scale, at.clock);
        let (state, handle) = (signal(at), scroll_handle());
        let mut ui = TestUiBuilder::default()
            .size(width as f32 / scale, height as f32 / scale)
            .scale(scale)
            .build(move || page_view(state, handle));
        handle.scroll_to(scroll);
        ui.advance(clock);
        Page { ui, state, handle }
    }

    fn snapshot(&self) -> PageState {
        PageState {
            scroll: self.handle.offset(),
            window: self.ui.pixel_size(),
            scale: self.ui.scale(),
            clock: self.ui.time(),
            ..self.state.get_untracked()
        }
    }

    fn apply(&mut self, step: Step) -> TestResult {
        match step {
            Step::Set(change) => self.state.update(change),
            Step::Scroll(y) => self.handle.scroll_to(Point::new(0.0, y)),
            Step::Run(seconds) => self.ui.run(seconds),
            Step::Fling => {
                self.ui.pointer_moved(Point::new(75.0, 50.0));
                self.ui.scroll_drag(Point::new(0.0, -30.0));
                self.ui.advance(0.02);
                self.ui.scroll_drag(Point::new(0.0, -30.0));
                self.ui.scroll_release();
            }
            Step::Resize(width, height) => {
                let scale = self.ui.scale();
                self.ui.resize((width, height), scale);
            }
            Step::Rescale(scale) => {
                let pixels = self.ui.pixel_size();
                self.ui.resize(pixels, scale);
            }
            Step::Trim => self.ui.trim_memory()?,
            Step::Reconnect => self.ui.reconnect_gpu()?,
        }
        self.ui.advance(0.0);
        Ok(())
    }
}

fn page_view(state: Signal<PageState>, handle: ScrollHandle) -> Div {
    let leader = anchor();
    let tile_view = move |item: ReadSignal<usize>| {
        let id = item.get_untracked();
        let (x, y) = if id < TILES {
            ((id % 4) as f32 * 12.0, (id / 4) as f32 * 12.0)
        } else {
            (36.0, 36.0)
        };
        let color = state.select(move |state| match id {
            5 => state.tile5_color,
            10 => state.tile10_color,
            _ => Color::BLUE,
        });
        let mode = state.select(move |state| match id {
            5 => state.tile5_mode,
            _ => TileMode::Normal,
        });
        let normal = move || {
            let top = div().w(10.0).h(6.0).bg(color);
            let bottom = div().absolute().top(4.0).w(10.0).h(6.0).bg(Color::RED);
            div().size_full().child(top).child(bottom)
        };
        let wide = || div().size(30.0).bg(Color::GREEN);
        let body = move || show(move || mode.get() == TileMode::Wide, wide).otherwise(normal);
        let tile = div().absolute().left(x).top(y).size(10.0).layer();
        let tile = tile.child(show(move || mode.get() != TileMode::Empty, body));
        match id {
            2 => tile.opacity(state.select(|state| state.tile2_opacity)),
            5 => tile.effect(state.select(|state| state.tile5_effect)),
            6 => tile.blend(state.select(|state| state.tile6_blend)),
            _ => tile,
        }
    };
    let tiles = state.select(|state| state.tiles.clone());
    let tiles = each(move || tiles.get(), |id| *id, tile_view)
        .exit(Pose::new().opacity(0.0).translate_x(20.0), LINEAR);
    let panel = div()
        .absolute()
        .size(48.0)
        .layer()
        .translate_x(state.select(|state| state.panel.x))
        .opacity(state.select(|state| state.panel.opacity))
        .when(state.select(|state| state.panel.clipped), |style| {
            style.left(60.0).top(60.0).size(10.0).overflow_hidden()
        })
        .child(tiles);

    let row = |index: usize| {
        let top = index as f32 * 50.0;
        div().absolute().top(top).w(50.0).h(20.0).bg(Color::GREEN)
    };
    let wide = state.select(|state| state.rows.first_wide);
    let rows = (0..ROWS - 1).map(move |index| {
        let grown = move |grown, size| {
            if index == 0 && wide.get() {
                grown
            } else {
                size
            }
        };
        row(index)
            .w(move || grown(60.0, 50.0))
            .h(move || grown(30.0, 20.0))
            .layer()
    });
    let spinning = state.select(|state| state.rows.last_spinning);
    let last = div()
        .size_full()
        .child(show(move || !spinning.get(), move || row(ROWS - 1).layer()))
        .child(show(
            move || spinning.get(),
            move || row(ROWS - 1).animate(spin().duration(1.0).repeat()),
        ));
    let tight = state.select(|state| state.rows.clipped);
    let scroller = scroll()
        .absolute()
        .left(50.0)
        .top(move || if tight.get() { 20.0 } else { 0.0 })
        .w(50.0)
        .h(move || if tight.get() { 40.0 } else { 100.0 })
        .scroll_handle(handle)
        .child(div().w(50.0).h(400.0).children(rows).child(last));

    let mover = div()
        .absolute()
        .top(60.0)
        .size(20.0)
        .bg(Color::RED)
        .layer()
        .anchor(leader)
        .translate_x(state.select(|state| state.mover.x))
        .translate_y(state.select(|state| state.mover.y))
        .transition(LINEAR);
    let follower_y = state.select(|state| state.follower_y);
    let follower = div()
        .absolute()
        .w(20.0)
        .h(10.0)
        .bg(Color::BLACK)
        .linked(leader, move || Link::Offset {
            x: 0.0,
            y: follower_y.get(),
            within: None,
        });
    let on_root = state.select(|state| state.tile0_on_root);
    let reparented = show(
        move || on_root.get(),
        || div().absolute().size(10.0).bg(Color::BLUE).layer(),
    );
    let glass = state.select(|state| state.glass);
    let glass = show(
        move || glass.get(),
        || {
            let glass = div().absolute().left(2.0).top(2.0).size(44.0);
            glass.backdrop(Glass::frosted(2.0))
        },
    );
    div()
        .size_full()
        .bg(Color::WHITE)
        .child(panel)
        .child(scroller)
        .child(mover)
        .child(follower)
        .child(reparented)
        .child(glass)
}

#[track_caller]
fn retained_matches_fresh(steps: &[(&str, Step)]) -> TestResult {
    let mut retained = Page::mount(PageState::default());
    let (mut settled, mut since) = (retained.snapshot(), Vec::new());
    let mut before = retained.ui.render()?;
    let mut changed = false;
    for (index, &(name, step)) in steps.iter().enumerate() {
        retained.apply(step)?;
        since.push(step);
        if !retained.ui.is_animating() {
            (settled, since) = (retained.snapshot(), Vec::new());
        }
        let mut fresh = Page::mount(settled.clone());
        let replayed = since
            .iter()
            .filter(|step| !matches!(step, Step::Trim | Step::Reconnect));
        for &step in replayed {
            fresh.apply(step)?;
        }
        assert_eq!(
            shape(retained.ui.commands()?),
            shape(fresh.ui.commands()?),
            "the scene after step {index} ({name})"
        );
        let image = retained.ui.render()?;
        let differs = image.diff(&fresh.ui.render()?, 1);
        assert!(
            differs.is_empty(),
            "the pixels after step {index} ({name}): {differs}"
        );
        changed |= image != before;
        before = image;
    }
    assert!(changed, "the steps changed nothing");
    Ok(())
}

fn shape(commands: Vec<Command>) -> Vec<(char, u32, Option<u32>, u32)> {
    let shape = |command| match command {
        Command::Draw(draw) => (
            'd',
            draw.node,
            draw.backdrop,
            u32::from(draw.list.is_some()),
        ),
        Command::Group(group) => ('g', group.node, group.effect, group.len),
        Command::Surface(surface) => ('s', surface.node, None, 0),
    };
    commands.into_iter().map(shape).collect()
}

fn stage<T: View>(view: impl FnOnce() -> T) -> TestUi {
    TestUiBuilder::default().size(100.0, 100.0).build(view)
}

fn layer_at(x: f32, y: f32, style: impl FnOnce(Div) -> Div) -> TestUi {
    stage(move || {
        let layer = div().absolute().left(x).top(y).size(20.0).layer();
        div()
            .size_full()
            .bg(Color::WHITE)
            .layer()
            .child(style(layer))
    })
}

fn square(style: impl FnOnce(Div) -> Div) -> TestUi {
    layer_at(40.0, 40.0, |it| style(it.bg(Color::RED)))
}

fn drawn(ui: &mut TestUi) -> Result<RenderStats, TestError> {
    ui.advance(0.0);
    ui.draw()
}
