use crate::common::{builder, line_widths};
use rouge_core::Role;
use rouge_core::testing::{TestResult, assert_near};
use rouge_core::{Color, Rect, Styled, UiPalette, div};
use rouge_reactive::{Runtime, signal};
use rouge_widgets::tokens::MotionScale;
use rouge_widgets::{progress, progress_ring, separator, spinner};

#[test]
fn progress_fills_in_proportion_and_separators_draw_a_line() -> TestResult {
    let _entered = Runtime::new().enter();
    let done = signal(0.25f32);
    let mut ui = builder().build(move || {
        div()
            .size_full()
            .p(10.0)
            .flex()
            .col()
            .gap(10.0)
            .child(progress(done).w(200.0))
            .child(separator())
    });
    let palette = UiPalette::light().map(Color::from);
    let img = ui.render()?;
    assert_near(
        img.pixel(40, 12),
        palette.accent.to_rgba8(),
        "inside the first quarter",
    );
    assert_near(
        img.pixel(100, 12),
        palette.surface_selected.over(Color::WHITE).to_rgba8(),
        "the rest of the track",
    );
    assert_near(
        img.pixel(150, 24),
        palette.border.to_rgba8(),
        "the separator spans the row",
    );
    done.set(2.0);
    ui.advance(0.0);
    assert_near(
        ui.render()?.pixel(200, 12),
        palette.accent.to_rgba8(),
        "values are clamped to full",
    );
    Ok(())
}

#[test]
fn a_progress_ring_fills_clockwise_from_the_top_in_the_colour_it_is_given() -> TestResult {
    let _entered = Runtime::new().enter();
    let done = signal(0.25f32);
    let mut ui = builder().build(move || {
        div()
            .size_full()
            .p(10.0)
            .child(progress_ring(done, Role::Warning).size(40.0))
    });
    let palette = UiPalette::light().map(Color::from);
    let img = ui.render()?;
    assert_near(
        img.pixel(42, 17),
        palette.warning.to_rgba8(),
        "the first quarter is filled",
    );
    assert_near(
        img.pixel(30, 47),
        palette.border.to_rgba8(),
        "the rest is track",
    );
    done.set(0.75);
    ui.advance(0.0);
    assert_near(
        ui.render()?.pixel(30, 47),
        palette.warning.to_rgba8(),
        "the fill follows the value",
    );
    Ok(())
}

#[test]
fn vertical_separators_span_the_height_of_a_row() -> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui = builder().build(|| div().size_full().flex().child(separator().vertical()));
    assert_eq!(ui.bounds(0.5, 100.0)?, Rect::new(0.0, 0.0, 1.0, 200.0));
    Ok(())
}

#[test]
fn separators_are_whole_device_pixels_wherever_they_sit() -> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui = builder().scale(1.875).build(|| {
        div()
            .size_full()
            .flex()
            .col()
            .gap(3.0)
            .children((0..5).map(|_| separator()))
    });
    let border = UiPalette::light().map(Color::from).border.to_rgba8();
    let img = ui.render()?;
    let column = (0..img.height).map(|y| img.pixel(50, y));
    assert_eq!(line_widths(column, border), vec![2; 5]);
    Ok(())
}

#[test]
fn spinner_animates_in_the_compositor_without_layout_or_paint() -> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui = builder().build(|| div().size_full().p(10.0).child(spinner()));
    ui.run(0.6);
    let before = ui.stats();
    let first = ui.render()?;
    assert!(ui.is_animating());
    ui.advance(0.2);
    let after = ui.stats();
    assert_eq!(
        (before.layouts, before.paints),
        (after.layouts, after.paints)
    );
    let second = ui.render()?;
    let moved = (10..30).any(|y| (10..30).any(|x| first.pixel(x, y) != second.pixel(x, y)));
    assert!(moved, "the arc rotated");
    Ok(())
}

#[test]
fn a_spinner_is_a_ring_as_large_as_its_box_in_the_colours_it_is_given() -> TestResult {
    let _entered = Runtime::new().enter();
    let mut ui = builder().scale(2.0).build(|| {
        MotionScale::None.provide();
        div().size_full().p(10.0).child(
            spinner()
                .size(40.0)
                .track(Role::Warning)
                .arc(Role::Destructive)
                .test_id("busy"),
        )
    });
    let palette = UiPalette::light().map(Color::from);
    assert_eq!(ui.rect_of("busy")?, Rect::new(10.0, 10.0, 40.0, 40.0));
    let img = ui.render()?;
    assert_near(
        img.pixel(87, 32),
        palette.destructive.to_rgba8(),
        "the arc runs clockwise from the top",
    );
    assert_eq!(
        img.pixel(60, 60),
        Color::WHITE.to_rgba8(),
        "the middle is left clear for a glyph"
    );
    assert_ne!(
        img.pixel(60, 98),
        Color::WHITE.to_rgba8(),
        "a faint track closes the ring"
    );
    Ok(())
}
