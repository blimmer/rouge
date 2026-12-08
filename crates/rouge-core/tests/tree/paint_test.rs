use crate::tree_common::{Random, edit};
use rouge_core::testing::{RED, TestResult, TestUi, TestUiBuilder};
use rouge_core::{Color, Palette, Role, Size, StyleDelta, Styled, Theme, div, each, scroll, text};
use rouge_reactive::{ReadSignal, Signal, signal};

#[rouge_core::test]
fn edited_scroll_content_matches_a_fresh_frame() -> TestResult {
    let ids = signal((0..128).collect::<Vec<u32>>());
    let hot = signal(false);
    let width = signal(49.0);
    for rows in [Rows::Flat, Rows::Layered, Rows::Wrapped] {
        ids.set((0..128).collect());
        hot.set(false);
        width.set(49.0);
        let mut ui = table(ids, hot, width, rows);
        let initial = ui.draw()?.instance_bytes_uploaded;
        hot.set(true);
        ui.advance(0.0);
        let uploaded = ui.draw()?.instance_bytes_uploaded;
        assert!(uploaded > 0 && uploaded * 2 < initial, "{rows:?}");
        for step in 0..5 {
            match step {
                1 => ids.update(|ids| ids.swap(2, 124)),
                2 => ids.update(|ids| {
                    ids.remove(1);
                }),
                3 => width.set(71.0),
                4 => ids.update(|ids| ids.truncate(50)),
                _ => {}
            }
            ui.advance(0.0);
            let mut fresh = table(ids, hot, width, rows);
            assert!(
                ui.render()?.pixels == fresh.render()?.pixels,
                "step {step}, {rows:?}"
            );
        }
    }
    Ok(())
}

#[rouge_core::test]
fn cached_rows_match_a_fresh_frame_after_any_edit() -> TestResult {
    let ids = signal(Vec::<u32>::new());
    let tall = signal(0u32);
    for wrapped in [false, true] {
        ids.set((0..70).collect());
        tall.set(0);
        let mut ui = grid(ids, tall, wrapped);
        let (mut random, mut next) = (Random(11), 1000);
        for step in 0..120 {
            ids.update(|ids| edit(ids, &mut next, &mut random));
            if random.below(3) == 0 {
                let pick = random.below(ids.with_untracked(Vec::len).max(1));
                tall.set(ids.with_untracked(|ids| ids.get(pick).copied().unwrap_or(0)));
            }
            ui.advance(0.0);
            let mut fresh = grid(ids, tall, wrapped);
            assert!(
                ui.render()?.pixels == fresh.render()?.pixels,
                "step {step}, wrapped={wrapped}, {:?}",
                ids.get_untracked()
            );
        }
    }
    Ok(())
}

#[rouge_core::test]
fn a_change_deep_in_nested_large_containers_repaints_only_its_own_rows() -> TestResult {
    let (hot, tall) = (signal(false), signal(2.0));
    let build = move || {
        TestUiBuilder::default().size(140.0, 150.0).build(move || {
            let rows = (0..70).map(move |row| {
                let cells = (0..70).map(move |cell| {
                    let color = move || {
                        if hot.get() && (row, cell) == (40, 50) {
                            Color::RED
                        } else {
                            Color::hsl((row * 70 + cell) as f32, 0.6, 0.5)
                        }
                    };
                    div().size(2.0).bg(color)
                });
                let height = move || if row == 0 { tall.get() } else { 2.0 };
                div().flex().h(height).children(cells)
            });
            div().size_full().children(rows)
        })
    };
    let mut ui = build();
    ui.render()?;
    paints_like_a_fresh_frame(&mut ui, "a cell", 4, |_| hot.set(true), build)?;
    paints_like_a_fresh_frame(&mut ui, "rows below the first", 3, |_| tall.set(5.0), build)?;
    paints_like_a_fresh_frame(&mut ui, "a moved cell", 4, |_| hot.set(false), build)?;
    Ok(())
}

#[rouge_core::test]
fn resizing_moves_the_cells_of_a_wrapped_grid_without_repainting_them() -> TestResult {
    let mut ui = cells(120.0);
    ui.render()?;
    for width in [90.0, 120.0, 61.5, 200.0] {
        let resize = |ui: &mut TestUi| ui.set_size(Size::new(width, 160.0));
        paints_like_a_fresh_frame(&mut ui, &format!("{width}"), 2, resize, || cells(width))?;
    }
    Ok(())
}

#[rouge_core::test]
fn rows_that_move_by_different_amounts_match_a_fresh_frame() -> TestResult {
    let heights = signal((0..100).map(|id| (id, 2.0)).collect::<Vec<(u32, f32)>>());
    let mut ui = column(heights);
    ui.render()?;
    let fresh = || column(heights);
    let edit = |edit: fn(&mut Vec<(u32, f32)>)| move |_: &mut TestUi| heights.update(edit);
    let grow = edit(|rows| rows[40].1 = 4.0);
    paints_like_a_fresh_frame(&mut ui, "one row grows", 2 + 2, grow, fresh)?;
    let both = edit(|rows| (rows[10].1, rows[40].1) = (4.0, 2.0));
    paints_like_a_fresh_frame(&mut ui, "two rows change size", 2 + 2 * 2, both, fresh)?;
    let prepend = edit(|rows| rows.insert(0, (100, 2.0)));
    paints_like_a_fresh_frame(&mut ui, "a row is prepended", 2 + 2, prepend, fresh)?;
    let remove = edit(|rows| {
        rows.remove(20);
    });
    paints_like_a_fresh_frame(&mut ui, "a row is removed", 2, remove, fresh)?;
    let swap = edit(|rows| rows.swap(3, 90));
    paints_like_a_fresh_frame(&mut ui, "rows swap", 2 + 2 * 2, swap, fresh)?;
    Ok(())
}

#[rouge_core::test]
fn cached_rows_follow_text_styles_inherited_from_outside_them() -> TestResult {
    let warm = signal(false);
    let build = move || {
        TestUiBuilder::default().size(96.0, 200.0).build(move || {
            let rows = (0..80).map(|row| div().h(12.0).child(text(format!("row {row}"))));
            let color = move || if warm.get() { Color::RED } else { Color::BLUE };
            div()
                .size_full()
                .text_color(color)
                .child(scroll().size_full().children(rows))
        })
    };
    let mut ui = build();
    let cold = ui.render()?.pixels;
    warm.set(true);
    ui.advance(0.0);
    let shown = ui.render()?.pixels;
    assert!(shown != cold, "the rows draw their text");
    assert!(shown == build().render()?.pixels);
    Ok(())
}

#[rouge_core::test]
fn content_hidden_during_a_theme_change_repaints_when_shown() -> TestResult {
    let hidden = signal(false);
    let (mut ui, theme) = TestUiBuilder::default().build_with(|| {
        let rows = (0..128).map(|_| div().w(80.0).h(1.0).bg(Role::Accent));
        let list = scroll().size_full().children(rows);
        (
            div()
                .size_full()
                .when(move || hidden.get(), StyleDelta::invisible)
                .child(list),
            Theme::current(),
        )
    });
    assert_ne!(ui.pixel(10, 10)?, RED);
    hidden.set(true);
    ui.advance(0.0);
    theme.set(Palette {
        accent: Color::RED,
        ..theme.get_untracked()
    });
    ui.advance(0.0);
    hidden.set(false);
    ui.advance(0.0);
    assert_eq!(ui.pixel(10, 10)?, RED);
    Ok(())
}

#[rouge_core::test]
fn every_glyph_renders_after_the_atlas_fills_up() -> TestResult {
    let first = signal(200u32);
    let build = move || glyph_sheets(first);
    let mut ui = build();
    ui.render()?;
    first.set(200 + SHEET_SIZES);
    ui.advance(0.0);
    let shown = ui.render()?.pixels;
    assert!(ui.stats().atlas_repacks > 0, "the atlas filled up");
    assert!(
        shown.as_chunks::<4>().0.contains(&RED),
        "the text painted after the atlas filled is drawn"
    );
    assert!(shown == build().render()?.pixels);
    Ok(())
}

#[rouge_core::test]
fn large_glyphs_draw_as_images_outside_the_atlas() -> TestResult {
    let size = signal(400.0);
    let mut ui = TestUiBuilder::default().size(400.0, 500.0).build(move || {
        div()
            .size_full()
            .child(text("H").text_size(move || size.get()).color(Color::RED))
    });
    let large = ui.draw()?;
    assert_eq!(large.images, 1, "the glyph is drawn as an image");
    assert!(ui.render()?.pixels.as_chunks::<4>().0.contains(&RED));
    size.set(100.0);
    ui.advance(0.0);
    assert_eq!(ui.draw()?.images, 0, "a small glyph comes from the atlas");
    assert!(ui.render()?.pixels.as_chunks::<4>().0.contains(&RED));
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Rows {
    Flat,
    Layered,
    Wrapped,
}

fn table(ids: Signal<Vec<u32>>, hot: Signal<bool>, width: Signal<f32>, rows: Rows) -> TestUi {
    TestUiBuilder::default()
        .size(96.0, 270.0)
        .scale(1.5)
        .build(move || {
            let each = each(
                move || ids.get(),
                |id| *id,
                move |id: ReadSignal<u32>| {
                    let id = id.get_untracked();
                    let inner = div().w(88.0).h(8.0).bg(move || {
                        if id == 2 && hot.get() {
                            Color::RED
                        } else {
                            Color::hsl(id as f32 * 17.0, 0.7, 0.5)
                        }
                    });
                    div().w(move || width.get()).h(2.0).overflow_hidden().child(
                        if rows == Rows::Layered && id == 5 {
                            inner.layer()
                        } else {
                            inner
                        },
                    )
                },
            );
            if rows == Rows::Wrapped {
                scroll().size_full().child(div().child(each))
            } else {
                scroll().size_full().child(each)
            }
        })
}

fn grid(ids: Signal<Vec<u32>>, tall: Signal<u32>, wrapped: bool) -> TestUi {
    TestUiBuilder::default()
        .size(96.0, 300.0)
        .scale(1.5)
        .build(move || {
            let each = each(
                move || ids.get(),
                |id| *id,
                move |id: ReadSignal<u32>| {
                    let id = id.get_untracked();
                    let mark = div()
                        .w(move || 10.0 + (tall.get() % 7) as f32)
                        .h(1.0)
                        .bg(Color::RED);
                    let cells = if id.is_multiple_of(11) { 70 } else { 0 };
                    let cells = (0..cells)
                        .map(|cell| div().size(0.5).bg(Color::hsl(cell as f32 * 5.0, 0.9, 0.4)));
                    div()
                        .flex()
                        .w(80.0)
                        .h(move || if tall.get() == id { 5.0 } else { 2.0 })
                        .bg(Color::hsl(id as f32 * 17.0, 0.7, 0.5))
                        .child(text(format!("{id}")))
                        .child(if id.is_multiple_of(7) {
                            mark.layer()
                        } else {
                            mark
                        })
                        .children(cells)
                },
            );
            if wrapped {
                scroll().size_full().child(div().p(1.0).child(each))
            } else {
                scroll().size_full().child(each)
            }
        })
}

const SHEET_GLYPHS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const SHEET_SIZES: u32 = 12;

fn glyph_sheets(first: Signal<u32>) -> TestUi {
    TestUiBuilder::default().size(300.0, 300.0).build(move || {
        let sheets = each(
            move || {
                let first = first.get();
                (first..first + SHEET_SIZES).collect::<Vec<_>>()
            },
            |size| *size,
            |size: ReadSignal<u32>| text(SHEET_GLYPHS).text_size(size.get_untracked() as f32),
        );
        div()
            .size_full()
            .child(div().relative().top(10_000.0).child(sheets))
            .child(
                text("probe")
                    .absolute()
                    .top(0.0)
                    .left(0.0)
                    .text_size(move || (first.get() + SHEET_SIZES) as f32)
                    .color(Color::RED),
            )
    })
}

fn cells(width: f32) -> TestUi {
    TestUiBuilder::default()
        .size(width, 160.0)
        .scale(2.0)
        .build(|| {
            let cells = (0..160).map(|index| {
                let cell = div()
                    .w(10.0)
                    .h(8.0)
                    .bg(Color::hsl(index as f32 * 7.0, 0.6, 0.5))
                    .child(text(format!("{index}")).text_size(5.0));
                match index {
                    37 => cell.layer(),
                    70 => cell
                        .overflow_hidden()
                        .child(div().w(14.0).h(3.0).bg(Color::RED)),
                    _ => cell,
                }
            });
            div().size_full().flex().flex_wrap().children(cells)
        })
}

fn column(heights: Signal<Vec<(u32, f32)>>) -> TestUi {
    TestUiBuilder::default()
        .size(80.0, 260.0)
        .scale(2.0)
        .build(move || {
            let rows = each(
                move || heights.get(),
                |(id, _)| *id,
                |row: ReadSignal<(u32, f32)>| {
                    let id = row.get_untracked().0;
                    div()
                        .w(60.0)
                        .h(move || row.get().1)
                        .bg(Color::hsl(id as f32 * 17.0, 0.7, 0.5))
                        .child(div().w(8.0).h(1.0).bg(Color::BLACK))
                },
            );
            div().size_full().child(rows)
        })
}

fn paints_like_a_fresh_frame(
    ui: &mut TestUi,
    step: &str,
    painted: u64,
    edit: impl FnOnce(&mut TestUi),
    fresh: impl FnOnce() -> TestUi,
) -> TestResult {
    let ((), work) = ui.measure(|ui| {
        edit(ui);
        ui.advance(0.0);
    })?;
    work.at_most(&[("elements_painted", painted)])?;
    assert!(ui.render()?.pixels == fresh().render()?.pixels, "{step}");
    Ok(())
}
