use rouge_core::access::Role;
use rouge_core::testing::{
    BLUE, GREEN, LINEAR, RED, TestResult, TestUi, TestUiBuilder, WHITE, assert_near,
};
use rouge_core::{
    BoxShadow, Color, Corners, Div, LayoutTransition, MotionProp, Point, PointerButton, Rect,
    Styled, Wake, anchor, div, motion, show, text,
};
use rouge_reactive::signal;

#[rouge_core::test]
fn a_pressed_state_lifts_an_element_into_a_layer_only_while_it_is_posed() -> TestResult {
    let mut ui = TestUi::canvas(|| {
        let swatch = swatch(Color::RED)
            .active(|style| style.scale(0.5))
            .transition(LINEAR);
        div().size_full().child(swatch)
    });
    assert_eq!(ui.stats().layers, 1, "at rest it paints into the root");

    let (_, work) = ui.measure(|ui| {
        ui.pointer_moved(Point::new(20.0, 20.0));
        ui.pointer_down(PointerButton::Primary);
        ui.run(0.5);
        assert_eq!(ui.stats().layers, 2, "pressing lifts it");
        assert_eq!((ui.pixel(3, 20)?, ui.pixel(8, 20)?), (WHITE, RED));
        ui.run(0.6);
        assert_eq!((ui.pixel(8, 20)?, ui.pixel(12, 20)?), (WHITE, RED));
        assert_eq!(ui.stats().layers, 2, "it stays lifted while held");
        ui.pointer_up(PointerButton::Primary);
        ui.run(0.5);
        assert_eq!((ui.pixel(3, 20)?, ui.pixel(8, 20)?), (WHITE, RED));
        ui.wait_for_idle()?;
        TestResult::Ok(())
    })?;
    work.at_most(&[("layouts", 0), ("reactive.effects_run", 0)])?;
    assert_eq!(ui.pixel(2, 20)?, RED);
    assert_eq!(ui.stats().layers, 1, "and drops back once it settles");
    assert_eq!(ui.next_frame(), Wake::Idle);
    Ok(())
}

#[rouge_core::test]
fn a_disabled_state_fades_without_a_transition() -> TestResult {
    let enabled = signal(true);
    let mut ui = TestUi::canvas(move || {
        let swatch = swatch(Color::RED)
            .disabled(|style| style.opacity(0.5))
            .enabled(enabled);
        div().size_full().child(swatch)
    });
    assert_eq!((ui.stats().layers, ui.pixel(20, 20)?), (1, RED));

    enabled.set(false);
    ui.update();
    let [red, green, blue, _] = ui.pixel(20, 20)?;
    assert!(red == 255 && (120..=136).contains(&green) && green == blue);
    assert_eq!(ui.stats().layers, 2);

    enabled.set(true);
    ui.update();
    assert_eq!((ui.stats().layers, ui.pixel(20, 20)?), (1, RED));
    assert_eq!(ui.next_frame(), Wake::Idle);
    Ok(())
}

#[rouge_core::test]
fn a_transition_fades_a_state_fill_and_then_releases_its_layer() -> TestResult {
    let mut ui = TestUi::canvas(|| {
        let inner = div().size(20.0).bg(Color::GREEN).layer();
        let card = div()
            .size(60.0)
            .p(10.0)
            .bg(Color::RED)
            .hover(|style| style.bg(Color::BLUE))
            .transition(LINEAR)
            .child(inner);
        div().size_full().p(10.0).child(card)
    });
    assert_eq!(ui.stats().layers, 2, "the root and the explicit layer");

    ui.pointer_moved(Point::new(60.0, 60.0));
    ui.run(0.5);
    let [red, _, blue, _] = ui.pixel(60, 60)?;
    assert!(red > 100 && blue > 100, "halfway between the two fills");
    assert_eq!((ui.stats().layers, ui.pixel(30, 30)?), (3, GREEN));

    ui.wait_for_idle()?;
    assert_eq!((ui.pixel(60, 60)?, ui.pixel(30, 30)?), (BLUE, GREEN));
    assert_eq!(ui.stats().layers, 2, "the fade is over");
    Ok(())
}

#[rouge_core::test]
fn geometry_survives_a_layer_coming_and_going_around_it() -> TestResult {
    let (spot, lifted) = (anchor(), signal(false));
    let mut ui = TestUi::canvas(move || {
        let mut marker = Some(div().size(10.0).bg(Color::GREEN).layer().anchor(spot));
        let rows = (0..80).map(|index| {
            let marker = marker.take_if(|_| index == 70);
            div().size(1.0).child(marker)
        });
        let list = div()
            .w(100.0)
            .opacity(move || if lifted.get() { 0.99 } else { 1.0 })
            .children(rows.collect::<Vec<Div>>());
        div().size_full().p(10.0).child(list)
    });
    let rest = spot.bounds();
    assert_eq!(ui.pixel(15, 85)?, GREEN);

    for lift in [true, false, true, false] {
        let ((), work) = ui.measure(|ui| {
            lifted.set(lift);
            ui.update();
        })?;
        work.at_most(&[("layouts", 0)])?;
        assert_eq!(ui.stats().layers, if lift { 3 } else { 2 });
        assert_eq!(spot.bounds(), rest);
        let [red, green, _, _] = ui.pixel(15, 85)?;
        assert!(red < 8 && green == 255, "the marker stays put");
        assert_eq!(ui.pixel(5, 85)?, WHITE);
    }
    Ok(())
}

#[rouge_core::test]
fn a_moved_element_glides_in_a_layer_that_lasts_as_long_as_the_glide() -> TestResult {
    let pushed = signal(false);
    let mut ui = TestUi::canvas(move || {
        let nested = div()
            .size(10.0)
            .bg(Color::BLUE)
            .layout_transition(LayoutTransition::new(LINEAR));
        let moved = swatch(Color::RED)
            .ml(move || if pushed.get() { 100.0 } else { 0.0 })
            .layout_transition(LINEAR)
            .child(nested);
        div().size_full().child(moved)
    });
    assert_eq!(ui.stats().layers, 1);

    pushed.set(true);
    ui.run(0.5);
    assert_eq!(
        ui.stats().layers,
        2,
        "only the element that moved is lifted"
    );
    assert_eq!((ui.first_x(RED, 30)?, ui.first_x(BLUE, 5)?), (50, 50));
    ui.wait_for_idle()?;
    assert_eq!((ui.first_x(RED, 30)?, ui.first_x(BLUE, 5)?), (100, 100));
    assert_eq!(ui.stats().layers, 1);
    Ok(())
}

#[rouge_core::test]
fn a_bound_motion_keeps_its_layer_at_rest() -> TestResult {
    let (mut ui, x) = TestUiBuilder::default().clear(Color::WHITE).build_with(|| {
        let x = motion(0.0);
        let moved = swatch(Color::RED).translate_x(x).transition(LINEAR);
        (div().size_full().child(moved), x)
    });
    assert_eq!(ui.stats().layers, 2);
    x.set(50.0);
    ui.update();
    assert_eq!(ui.first_x(RED, 20)?, 50);
    x.set(0.0);
    ui.wait_for_idle()?;
    assert_eq!((ui.stats().layers, ui.first_x(RED, 20)?), (2, 0));
    Ok(())
}

#[rouge_core::test]
fn a_faded_out_element_rests_without_a_layer_and_fades_back_from_its_pose() -> TestResult {
    let (shown, clicks) = (signal(false), signal(0));
    let mut ui = TestUi::canvas(move || {
        let card = swatch(Color::RED)
            .ml(20.0)
            .opacity(move || if shown.get() { 1.0 } else { 0.0 })
            .scale(move || if shown.get() { 1.0 } else { 0.5 })
            .on_click(move |_| clicks.update(|count| *count += 1))
            .transition(LINEAR);
        div().size_full().child(card)
    });
    assert_eq!((ui.stats().layers, ui.pixel(40, 20)?), (1, WHITE));
    ui.click_at(40.0, 20.0);
    assert_eq!(clicks.get_untracked(), 0, "a faded element takes no clicks");

    shown.set(true);
    ui.advance(0.0);
    assert_eq!((ui.stats().layers, ui.pixel(40, 20)?), (2, WHITE));
    ui.run(0.5);
    let [_, green, _, _] = ui.pixel(40, 20)?;
    assert!((100..=155).contains(&green), "halfway faded in");
    assert_eq!(ui.pixel(23, 20)?, WHITE, "and halfway grown");
    ui.wait_for_idle()?;
    assert_eq!((ui.stats().layers, ui.pixel(40, 20)?), (1, RED));

    shown.set(false);
    ui.run(0.5);
    assert_eq!(ui.stats().layers, 2);
    ui.wait_for_idle()?;
    assert_eq!((ui.stats().layers, ui.pixel(40, 20)?), (1, WHITE));
    assert_eq!(ui.next_frame(), Wake::Idle);
    Ok(())
}

#[rouge_core::test]
fn lifting_and_dropping_a_clipped_shadowed_element_changes_no_pixel() -> TestResult {
    let mut ui = TestUi::canvas(|| {
        let card = swatch(Color::RED)
            .p(6.0)
            .rounded(Corners::all(8.0))
            .border(2.0)
            .border_color(Color::BLUE)
            .shadow(BoxShadow::new(4.0, 6.0, 10.0, Color::BLACK.with_alpha(0.5)))
            .child(text("Hi"))
            .active(|style| style.scale(0.5))
            .transition(LINEAR);
        let clip = div().w(120.0).h(45.0).overflow_hidden().p(10.0).child(card);
        div().size_full().p(10.0).bg(Color::GREEN).child(clip)
    });
    let flat = ui.render()?;
    ui.pointer_moved(Point::new(40.0, 40.0));
    ui.pointer_down(PointerButton::Primary);
    ui.advance(0.0);
    assert_eq!(ui.stats().layers, 2);
    assert!(flat == ui.render()?, "the first lifted frame matches");
    ui.pointer_up(PointerButton::Primary);
    ui.pointer_left();
    ui.wait_for_idle()?;
    assert_eq!(ui.stats().layers, 1);
    assert!(flat == ui.render()?, "and so does the first flat one after");
    Ok(())
}

#[rouge_core::test]
fn a_posed_state_moves_hit_testing_outline_and_accessibility_with_it() -> TestResult {
    let clicks = signal(0);
    let mut ui = TestUi::canvas(move || {
        let card = swatch(Color::RED)
            .test_id("card")
            .role(Role::Button)
            .access_label("Card")
            .focusable()
            .on_click(move |_| clicks.update(|count| *count += 1))
            .focus(|style| style.translate_x(30.0).scale(2.0))
            .transition(LINEAR);
        div().size_full().p(10.0).child(card)
    });
    let rest = ui.rect_of("card")?;
    ui.press("tab");
    ui.wait_for_idle()?;
    let posed = Rect::new(20.0, -10.0, 80.0, 80.0);
    assert_eq!(ui.rect_of("card")?, posed);
    let outline = ui.outline();
    assert_eq!(outline.find("card").map(|node| node.bounds), Some(posed));
    assert_eq!(ui.access_node(Role::Button, "Card")?.bounds, posed);
    ui.click_at(rest.max().x + 30.0, rest.max().y + 5.0);
    assert_eq!(
        clicks.get_untracked(),
        1,
        "the click lands where it is drawn"
    );
    Ok(())
}

#[rouge_core::test]
fn interrupted_presses_and_removal_leave_no_layer_behind() -> TestResult {
    let (shown, enabled) = (signal(true), signal(true));
    let mut ui = TestUi::canvas(move || {
        let pressable = move || {
            swatch(Color::RED)
                .active(|style| style.scale(0.5))
                .disabled(|style| style.opacity(0.5))
                .enabled(enabled)
                .transition(LINEAR)
        };
        div()
            .size_full()
            .child(show(move || shown.get(), pressable))
    });
    let flat = ui.render()?;
    for round in 0..12 {
        ui.pointer_moved(Point::new(20.0, 20.0));
        ui.pointer_down(PointerButton::Primary);
        ui.run(0.05 + f64::from(round % 3) * 0.1);
        if round % 4 == 0 {
            enabled.set(false);
            ui.run(0.1);
            enabled.set(true);
        }
        ui.pointer_up(PointerButton::Primary);
        ui.run(0.05 * f64::from(round % 4));
    }
    ui.pointer_left();
    ui.wait_for_idle()?;
    assert_eq!(ui.stats().layers, 1);
    assert!(flat == ui.render()?, "every press settled back flat");

    ui.pointer_moved(Point::new(20.0, 20.0));
    ui.pointer_down(PointerButton::Primary);
    ui.run(0.3);
    shown.set(false);
    ui.run(0.1);
    ui.pointer_up(PointerButton::Primary);
    ui.wait_for_idle()?;
    assert_eq!((ui.stats().layers, ui.next_frame()), (1, Wake::Idle));
    Ok(())
}

#[rouge_core::test]
fn a_state_pose_only_paints_when_it_lifts_and_drops() -> TestResult {
    for held in [true, false] {
        let mut ui = TestUi::canvas(move || {
            let card = swatch(Color::RED)
                .child(text("Hi"))
                .hover(|style| style.scale(0.5).opacity(0.5).translate_y(3.0))
                .transition(LINEAR);
            let card = if held { card.layer() } else { card };
            div().size_full().p(5.0).child(text("sibling")).child(card)
        });
        let ((), lift) = ui.measure(|ui| {
            ui.pointer_moved(Point::new(20.0, 30.0));
            ui.advance(0.0);
        })?;
        let ((), pose) = ui.measure(|ui| {
            ui.run(0.5);
            ui.pointer_left();
            ui.run(0.5);
        })?;
        let (idle, drop) = ui.measure(TestUi::wait_for_idle)?;
        idle?;
        let edges = u64::from(!held);
        for (work, paints) in [(lift, edges), (pose, 0), (drop, edges)] {
            work.at_most(&[
                ("layouts", 0),
                ("paints", paints),
                ("reactive.effects_run", 0),
            ])?;
        }
    }
    Ok(())
}

#[rouge_core::test]
fn a_prop_released_from_its_motion_still_gives_way_to_an_active_state() -> TestResult {
    let bound = signal(true);
    let mut ui = TestUi::canvas(move || {
        let fade = motion(1.0);
        let opacity = move || {
            if bound.get() {
                MotionProp::Motion(fade)
            } else {
                MotionProp::Value(1.0)
            }
        };
        let card = swatch(Color::RED)
            .opacity(opacity)
            .hover(|style| style.opacity(0.5));
        div().size_full().child(card)
    });
    ui.pointer_moved(Point::new(20.0, 20.0));
    ui.advance(0.0);
    assert_eq!(ui.pixel(20, 20)?, RED, "the motion holds the opacity");
    bound.set(false);
    ui.advance(0.0);
    assert_near(
        ui.pixel(20, 20)?,
        [255, 128, 128, 255],
        "the hover takes it",
    );
    ui.pointer_moved(Point::new(150.0, 150.0));
    ui.advance(0.0);
    assert_eq!(ui.pixel(20, 20)?, RED, "and the value returns after");
    Ok(())
}

fn swatch(color: Color) -> Div {
    div().size(40.0).bg(color)
}
