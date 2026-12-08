use rouge_core::Corners;
use rouge_core::access::Role;
use rouge_core::testing::{BLUE, GREEN, RED, TestResult, TestUi, TestUiBuilder};
use rouge_core::view;
use rouge_core::{
    Color, Palette, Point, Rect, Size, StyleDelta, Styled, Theme, UiPalette, div, dynamic,
    editable, rich_text, text,
};
use rouge_reactive::{provide_context, signal};

#[rouge_core::test]
fn ten_props_changed_in_one_batch_resolve_the_element_once() -> TestResult {
    let on = signal(false);
    let mut ui = TestUi::new(move || {
        let pick = move |a: f32, b: f32| move || if on.get() { b } else { a };
        div().child(
            div()
                .test_id("box")
                .w(pick(100.0, 120.0))
                .h(pick(40.0, 48.0))
                .p(pick(4.0, 6.0))
                .px(pick(8.0, 10.0))
                .rounded({
                    let radius = pick(2.0, 6.0);
                    move || Corners::all(radius())
                })
                .border(pick(1.0, 2.0))
                .text_size(pick(12.0, 14.0))
                .gap(pick(1.0, 2.0))
                .bg(on.pick(Color::RED, Color::BLUE))
                .border_color(on.pick(Color::BLACK, Color::WHITE)),
        )
    });
    let before = ui.stats();
    on.set(true);
    ui.advance(0.0);
    let work = ui.stats() - before;
    assert_eq!((work.patches, work.style_resolutions), (10, 1));
    assert_eq!(ui.rect_of("box")?.size, Size::new(120.0, 48.0));
    Ok(())
}

#[rouge_core::test]
fn declarations_apply_in_the_order_they_are_written() -> TestResult {
    let wide = signal(20.0);
    let ui = TestUi::new(move || {
        div()
            .flex()
            .child(
                div()
                    .test_id("static-last")
                    .px(move || wide.get())
                    .p(4.0)
                    .child(div().size(10.0)),
            )
            .child(
                div()
                    .test_id("dynamic-last")
                    .p(4.0)
                    .px(move || wide.get())
                    .child(div().size(10.0)),
            )
    });
    let width = |id| ui.bounds_of(id).map(|bounds| bounds.size.width);
    assert_eq!(width("static-last"), Some(18.0), "the later p overrides px");
    assert_eq!(
        width("dynamic-last"),
        Some(50.0),
        "the later px overrides p"
    );
    Ok(())
}

#[rouge_core::test]
fn an_inherited_text_size_change_resolves_only_the_changed_ancestor() -> TestResult {
    let size = signal(12.0);
    let mut ui = TestUi::new(move || {
        div()
            .text_size(move || size.get())
            .children((0..20).map(|index| div().p(1.0).child(text(format!("Item {index}")))))
    });
    let before = ui.stats();
    size.set(20.0);
    ui.advance(0.0);
    let work = ui.stats() - before;
    assert_eq!(
        work.style_resolutions, 1,
        "descendants inherit without resolving"
    );
    assert_eq!(work.layouts, 1);
    Ok(())
}

#[rouge_core::test]
fn borders_take_layout_space_and_paint() -> TestResult {
    let mut ui = TestUi::new(|| {
        div()
            .size_full()
            .border(10.0)
            .border_color(Color::BLUE)
            .bg(Color::RED)
            .child(div().size_full().bg(Color::GREEN))
    });
    let img = ui.render()?;
    assert_eq!(img.pixel(5, 50), BLUE, "border");
    assert_eq!(img.pixel(15, 50), GREEN, "child starts inside the border");
    assert_eq!(ui.bounds(100.0, 50.0)?, Rect::new(10.0, 10.0, 180.0, 80.0));
    Ok(())
}

#[rouge_core::test]
fn flex_row_lays_children_out_with_gap_and_padding() -> TestResult {
    let mut ui = TestUi::new(|| {
        div()
            .flex()
            .size_full()
            .p(10.0)
            .gap(20.0)
            .child(div().w(50.0).h(30.0))
            .child(div().flex_1().h_full())
    });
    assert_eq!(ui.bounds(11.0, 11.0)?, Rect::new(10.0, 10.0, 50.0, 30.0));
    assert_eq!(
        ui.bounds(150.0, 50.0)?,
        Rect::new(80.0, 10.0, 110.0, 80.0),
        "takes the rest"
    );
    Ok(())
}

#[rouge_core::test]
fn a_baseline_row_sets_mixed_sizes_on_one_line() -> TestResult {
    let mut ui = TestUi::canvas(|| {
        div()
            .flex()
            .items_baseline()
            .p(10.0)
            .gap(10.0)
            .child(
                text("MM")
                    .text_size(32.0)
                    .line_height(1.25)
                    .color(Color::RED),
            )
            .child(
                text("MM")
                    .text_size(12.0)
                    .line_height(2.0)
                    .color(Color::BLUE),
            )
    });
    let image = ui.render()?;
    let lowest = |inked: fn([u8; 4]) -> bool| {
        (0..100)
            .filter(|&y| (0..200).any(|x| inked(image.pixel(x, y))))
            .max()
    };
    let large = lowest(|[r, g, b, _]| r > 150 && g < 100 && b < 100).ok_or("large ink")?;
    let small = lowest(|[r, g, b, _]| b > 150 && r < 100 && g < 100).ok_or("small ink")?;
    assert!(
        large.abs_diff(small) <= 1,
        "both sit on one baseline: {large} and {small}"
    );
    Ok(())
}

#[rouge_core::test]
fn block_children_stack_and_column_centering_works() -> TestResult {
    let mut ui = TestUi::new(|| {
        let centered = div().flex().col().items_center().justify_center().h(80.0);
        div()
            .size_full()
            .child(div().h(20.0))
            .child(centered.child(div().size(40.0)))
    });
    assert_eq!(ui.bounds(5.0, 5.0)?, Rect::new(0.0, 0.0, 200.0, 20.0));
    assert_eq!(ui.bounds(100.0, 60.0)?, Rect::new(80.0, 40.0, 40.0, 40.0));
    Ok(())
}

#[rouge_core::test]
fn absolute_positioning_uses_insets() -> TestResult {
    let mut ui = TestUi::new(|| {
        div()
            .size_full()
            .child(div().absolute().right(10.0).bottom(5.0).w(30.0).h(20.0))
    });
    assert_eq!(ui.bounds(175.0, 85.0)?, Rect::new(160.0, 75.0, 30.0, 20.0));
    Ok(())
}

#[rouge_core::test]
fn text_inherits_parent_typography_and_local_color_wins() -> TestResult {
    let mut ui = TestUiBuilder::default().size(200.0, 150.0).build(|| {
        div()
            .text_color(Color::RED)
            .text_size(30.0)
            .font("monospace")
            .font_weight(700.0)
            .italic()
            .line_height(1.0)
            .child(text("MMMM"))
            .child(rich_text("MMMM", Vec::new()).color(Color::BLUE))
            .child(editable(signal("MMMM".to_owned())))
    });
    let image = ui.render()?;
    for (y, color) in [(0, RED), (30, BLUE), (60, RED)] {
        assert_eq!(ui.bounds(1.0, y as f32 + 1.0)?.size.height, 30.0);
        assert!((y..y + 30).any(|y| (0..100).any(|x| image.pixel(x, y) == color)));
    }
    Ok(())
}

#[rouge_core::test]
fn inherited_color_changes_only_repaint_inheriting_layers() -> TestResult {
    let color = signal(Color::RED);
    let mut ui = TestUi::canvas(|| {
        div()
            .text_color(color)
            .text_size(30.0)
            .child(div().layer().child(text("MMMM")))
            .child(div().layer().child(text("MMMM").color(Color::BLUE)))
    });
    let before = ui.stats();
    color.set(Color::GREEN);
    ui.advance(0.0);
    let after = ui.stats();
    assert_eq!(after.layouts, before.layouts);
    assert_eq!(after.paints, before.paints + 1);
    assert_eq!(after.layer_paints, before.layer_paints + 1);
    let image = ui.render()?;
    assert!(image.any(Rect::new(0.0, 0.0, 100.0, 42.0), |pixel| pixel == GREEN));
    assert!(image.any(Rect::new(0.0, 42.0, 100.0, 42.0), |pixel| pixel == BLUE));
    Ok(())
}

#[rouge_core::test]
fn inherited_size_changes_relayout_but_an_override_shields_the_leaf() -> TestResult {
    let size = signal(20.0);
    let mut ui = TestUi::new(|| div().text_size(size).child(div().child(text("size"))));
    assert_eq!(ui.bounds(1.0, 1.0)?.size.height, 28.0);
    size.set(30.0);
    ui.advance(0.0);
    assert_eq!(ui.bounds(1.0, 1.0)?.size.height, 42.0);
    let mut shielded = TestUi::new(|| div().text_size(size).child(text("size").text_size(14.0)));
    let before = shielded.stats();
    size.set(40.0);
    shielded.advance(0.0);
    let work = shielded.stats() - before;
    assert_eq!((work.layouts, work.paints, work.layer_paints), (0, 0, 0));
    Ok(())
}

#[rouge_core::test]
fn unstyled_leaves_fall_back_to_the_reactive_theme() -> TestResult {
    let (mut ui, theme) = TestUiBuilder::default().build_with(|| (text("MMMM"), Theme::current()));
    let before = ui.stats();
    theme.set(Palette {
        text: Color::RED,
        ..theme.get_untracked()
    });
    ui.advance(0.0);
    assert_eq!(ui.stats().layouts, before.layouts);
    let image = ui.render()?;
    assert!(image.any(Rect::new(0.0, 0.0, 70.0, 20.0), |pixel| pixel == RED));
    Ok(())
}

#[rouge_core::test]
fn named_hover_groups_restyle_nested_elements_and_revert_on_leave() -> TestResult {
    let mut ui = TestUi::canvas(|| {
        div()
            .group("row")
            .test_id("row")
            .size(80.0)
            .child(
                div().p(10.0).child(
                    div()
                        .test_id("child")
                        .size(20.0)
                        .bg(Color::RED)
                        .group_hover("row", |s| s.bg(Color::BLUE)),
                ),
            )
            .child(
                div()
                    .test_id("other")
                    .size(20.0)
                    .bg(Color::GREEN)
                    .group_hover("missing", |s| s.bg(Color::BLUE)),
            )
    });
    assert_eq!(ui.pixel(15, 15)?, RED);
    ui.pointer_moved(Point::new(70.0, 70.0));
    ui.advance(0.0);
    assert_eq!(ui.pixel(15, 15)?, BLUE);
    ui.pointer_left();
    ui.advance(0.0);
    assert_eq!(ui.pixel(15, 15)?, RED);
    Ok(())
}

#[rouge_core::test]
fn scoped_theme_defaults_and_hover_declarations_cascade_without_masking_overrides() -> TestResult {
    let (mut ui, (outer, inner)) = TestUiBuilder::default().size(300.0, 200.0).build_with(|| {
        let outer = Theme::current();
        outer.set(Palette {
            text: Color::RED,
            ..outer.get_untracked()
        });
        let inner = Theme::new(Palette {
            text: Color::GREEN,
            ..UiPalette::light().map(Color::from)
        });
        let view = div()
            .test_id("parent")
            .size_full()
            .line_height(1.0)
            .hover(|style| style.text_size(20.0).text_color(Color::BLUE))
            .child(div().test_id("outer").child(text("MMMM")))
            .child(dynamic(move || {
                provide_context(inner);
                div()
                    .child(div().test_id("inner").child(text("MMMM")))
                    .child(
                        div()
                            .test_id("override")
                            .child(text("MMMM").text_size(14.0).color(Color::RED)),
                    )
            }));
        (view, (outer, inner))
    });
    for id in ["outer", "inner", "override"] {
        assert_eq!(ui.rect_of(id)?.size.height, 14.0);
    }
    outer.set(Palette {
        text: Color::GREEN,
        ..outer.get_untracked()
    });
    inner.set(Palette {
        text: Color::RED,
        ..inner.get_untracked()
    });
    ui.advance(0.0);
    ui.hover_on("parent")?;
    for id in ["outer", "inner"] {
        let bounds = ui.rect_of(id)?;
        assert_eq!(bounds.size.height, 20.0);
        let image = ui.render()?;
        assert!(
            (bounds.origin.y as u32..bounds.max().y as u32)
                .any(|y| (0..100).any(|x| image.pixel(x, y) == BLUE))
        );
    }
    assert_eq!(ui.rect_of("override")?.size.height, 14.0);
    ui.pointer_left();
    ui.advance(0.0);
    assert_eq!(ui.rect_of("outer")?.size.height, 14.0);
    assert_eq!(ui.rect_of("inner")?.size.height, 14.0);
    Ok(())
}

#[rouge_core::test]
fn hover_variants_track_reactive_values_and_revert_on_leave() -> TestResult {
    let hover = signal(Color::BLUE);
    let mut ui = TestUi::canvas(move || {
        div()
            .test_id("box")
            .size(40.0)
            .bg(Color::RED)
            .hover(move |s| s.bg(hover))
    });
    assert_eq!(ui.pixel(10, 10)?, RED);
    hover.set(Color::GREEN);
    ui.advance(0.0);
    assert_eq!(ui.pixel(10, 10)?, RED);
    ui.hover_on("box")?;
    assert_eq!(ui.pixel(10, 10)?, GREEN);
    hover.set(Color::BLUE);
    ui.advance(0.0);
    assert_eq!(ui.pixel(10, 10)?, BLUE);
    ui.pointer_left();
    ui.advance(0.0);
    assert_eq!(ui.pixel(10, 10)?, RED);
    Ok(())
}

#[rouge_core::test]
fn hover_variants_override_layout_until_leave_while_base_changes_still_apply() -> TestResult {
    let height = signal(20.0);
    let mut ui = TestUi::canvas(move || {
        div()
            .test_id("box")
            .w(40.0)
            .h(height)
            .bg(Color::RED)
            .hover(|s| s.w(60.0).p(2.0))
    });
    let size = |ui: &mut TestUi| ui.bounds_of("box").map(|bounds| bounds.size);
    assert_eq!(size(&mut ui), Some(Size::new(40.0, 20.0)));
    ui.hover_on("box")?;
    assert_eq!(size(&mut ui), Some(Size::new(60.0, 20.0)));
    height.set(30.0);
    ui.advance(0.0);
    assert_eq!(size(&mut ui), Some(Size::new(60.0, 30.0)));
    ui.pointer_left();
    ui.advance(0.0);
    assert_eq!(size(&mut ui), Some(Size::new(40.0, 30.0)));
    Ok(())
}

#[rouge_core::test]
fn a_style_delta_names_the_element_it_styles() -> TestResult {
    let ui = TestUi::new(|| {
        let named = StyleDelta::default()
            .size(10.0)
            .test_id("box")
            .access_label("Box");
        named.apply(div().role(Role::Button))
    });
    assert_eq!(
        ui.outline().find("box").map(ToString::to_string),
        Some("button#box \"Box\" 0,0 10x10".to_owned())
    );
    Ok(())
}

#[rouge_core::test]
#[should_panic(expected = "cannot set a test id or access label")]
fn a_state_style_cannot_name_the_element() {
    TestUi::new(|| div().hover(|style| style.test_id("hovered")));
}

#[rouge_core::test]
fn invisible_elements_keep_their_space_but_paint_and_hit_nothing_until_revealed() -> TestResult {
    let clicks = signal(0);
    let mut ui = TestUi::canvas(move || {
        div().group("row").test_id("row").size(80.0).flex().child(
            div()
                .test_id("action")
                .size(20.0)
                .bg(Color::RED)
                .invisible()
                .group_hover("row", Styled::visible)
                .on_click(move |_| clicks.update(|clicks| *clicks += 1)),
        )
    });
    assert_eq!(ui.pixel(10, 10)?, rouge_core::testing::WHITE);
    assert_eq!(
        ui.bounds_of("action").map(|bounds| bounds.size.width),
        Some(20.0)
    );
    ui.pointer_moved(rouge_core::Point::new(60.0, 60.0));
    ui.advance(0.0);
    assert_eq!(ui.pixel(10, 10)?, RED);
    ui.click_on("action")?;
    assert_eq!(clicks.get(), 1);
    ui.pointer_left();
    ui.advance(0.0);
    assert_eq!(ui.pixel(10, 10)?, rouge_core::testing::WHITE);
    Ok(())
}

#[rouge_core::test]
fn a_grid_child_starts_on_the_column_it_names_until_the_start_is_cleared() -> TestResult {
    let start = signal(3u16);
    let mut ui = TestUiBuilder::default().size(240.0, 100.0).build(move || {
        view! {
            <div grid grid_cols=12 w=240.0>
                <div test_id="centred" col_start={move || start.get()} col_span=8 h=10.0/>
            </div>
        }
    });
    assert_eq!(ui.rect_of("centred")?, Rect::new(40.0, 0.0, 160.0, 10.0));
    start.set(0);
    ui.advance(0.0);
    assert_eq!(ui.rect_of("centred")?, Rect::new(0.0, 0.0, 160.0, 10.0));
    Ok(())
}

#[rouge_core::test]
fn grid_columns_share_the_width_and_children_span_them() -> TestResult {
    let mut ui = TestUiBuilder::default().size(240.0, 100.0).build(|| {
        view! {
            <div grid grid_cols=12 w=240.0>
                <div test_id="wide" col_span=8 h=10.0/>
                <div test_id="narrow" col_span=4 h=20.0/>
                <div test_id="wrapped" col_span=12 h=10.0/>
            </div>
        }
    });
    assert_eq!(ui.rect_of("wide")?, Rect::new(0.0, 0.0, 160.0, 10.0));
    assert_eq!(ui.rect_of("narrow")?, Rect::new(160.0, 0.0, 80.0, 20.0));
    assert_eq!(ui.rect_of("wrapped")?, Rect::new(0.0, 20.0, 240.0, 10.0));
    Ok(())
}
