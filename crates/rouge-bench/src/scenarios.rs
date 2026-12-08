mod rows;
pub use rows::row_table;

use crate::bench::{Bench, SIZE};
use crate::error::BenchError;
use rouge::core::editor::{Document, Editor, ReplicaId, Selection};
use rouge::core::testing::TestError;
use rouge::core::{KeyEvent, View};
use rouge::markdown::{MarkdownDocument, MarkdownStream};
use rouge::prelude::*;
use rouge::render::Atlas;
use rouge::widgets::{button, code_editor, column, data_table, markdown};
use rows::Operation;
use std::collections::{BTreeSet, VecDeque};
use std::fmt::{Display, Formatter, Result as FmtResult, Write};

const CENTER: Point = Point::new(SIZE.width / 2.0, SIZE.height / 2.0);
const ROW_HEIGHT: f32 = 24.0;
const GUTTER: f32 = 2.0;
const MARGIN: f32 = 40.0;
const TILE: f32 = 6.0;
const DRAGS: u64 = 5;
const TOGGLES: u64 = 6;
const FLING_FRAMES: u64 = 1200;
const CODE_TOP_ROW: usize = 400;
const STREAM_GLYPHS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

type Outcome = Result<(), BenchError>;

#[derive(Clone, Copy)]
enum Work {
    Scene(fn(&mut Bench) -> Outcome),
    Table(Operation),
}

#[derive(Clone, Copy)]
pub struct Case {
    name: &'static str,
    pub(crate) size: usize,
    minimum: usize,
    work: Work,
}

const fn scene(name: &'static str, size: usize, run: fn(&mut Bench) -> Outcome) -> Case {
    Case {
        name,
        size,
        minimum: 1,
        work: Work::Scene(run),
    }
}

const fn prepend(size: usize) -> Case {
    Case {
        minimum: 2 * (SIZE.height as usize).div_ceil(ROW_HEIGHT as usize),
        ..scene("keyed_prepend", size, keyed_prepend)
    }
}

const fn table(name: &'static str, size: usize, op: Operation) -> Case {
    Case {
        name,
        size,
        minimum: op.minimum(),
        work: Work::Table(op),
    }
}

const CASES: &[Case] = &[
    scene("static_change", 2500, static_change),
    scene("theme_switch", 2000, theme_switch),
    scene("enabled_toggle", 0, enabled_toggle),
    scene("selection_change", 1000, selection_change),
    scene("idle_editor", 0, idle_editor),
    scene("editor_typing", 2000, |b| editor(b, Edit::Type, false)),
    scene("editor_typing_access", 2000, |b| {
        editor(b, Edit::Type, true)
    }),
    scene("editor_caret", 2000, |b| editor(b, Edit::Move, false)),
    scene("editor_caret_access", 2000, |b| editor(b, Edit::Move, true)),
    Case {
        minimum: CODE_TOP_ROW * 2,
        ..scene("code_editor_typing", 1000, code_editor_typing)
    },
    Case {
        minimum: CODE_TOP_ROW * 2,
        ..scene("code_editor_typing", 100_000, code_editor_typing)
    },
    scene("layers_animation", 1000, layers_animation),
    scene("static_layers_animation", 5000, static_layers_animation),
    scene("static_layers_fling", 5000, static_layers_fling),
    scene("nested_layers_fling", 1000, nested_layers_fling),
    scene("glass_scroll", 0, |b| glass(b, 1)),
    scene("glass_panels", 0, |b| glass(b, 4)),
    scene("glass_caret", 0, |b| glass_caret(b, false)),
    scene("glass_scroll_caret", 0, |b| glass_caret(b, true)),
    scene("scroll_list", 100_000, scroll_list),
    scene("scroll_fling", 10_000, scroll_fling),
    prepend(1000),
    prepend(100_000),
    scene("row_identity_prepend", 100_000, row_identity_prepend),
    scene("data_table_scroll", 100_000, data_table_scroll),
    table("rows_create", 1000, Operation::Create),
    table("rows_create", 10_000, Operation::Create),
    scene("table_virtual_create", 10_000, |b| {
        rows::run(b, Operation::Create, true)
    }),
    table("rows_replace", 1000, Operation::Replace),
    table("rows_append", 1000, Operation::Append),
    table("rows_update_10th", 1000, Operation::Update),
    table("rows_select", 1000, Operation::Select),
    table("rows_swap", 1000, Operation::Swap),
    table("rows_remove", 1000, Operation::Remove),
    table("rows_clear", 1000, Operation::Clear),
    scene("layout_flat", 2500, |b| relayout(b, false)),
    scene("layout_nested", 2500, |b| relayout(b, true)),
    scene("resize", 2500, resize),
    scene("mount", 1000, mount),
    scene("mount", 10_000, mount),
    scene("mount", 100_000, mount),
    scene("markdown_stream", 0, markdown_stream),
    scene("markdown_document", 0, markdown_document),
    scene("glyph_stream", 240, glyph_stream),
    scene("gallery", 0, gallery),
];

impl Case {
    pub fn all() -> &'static [Self] {
        CASES
    }

    pub fn exact(filter: &str) -> Result<Self, BenchError> {
        let (name, size) = split(filter)?;
        let mut case = *CASES
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| BenchError::NoScenario(name.to_owned()))?;
        if let Some(size) = size {
            if case.size == 0 {
                return Err(BenchError::Unsized(name.to_owned()));
            }
            if size < case.minimum {
                return Err(BenchError::BelowMinimum {
                    name: case.name,
                    size,
                    minimum: case.minimum,
                });
            }
            case.size = size;
        }
        Ok(case)
    }

    pub fn matching(filters: &[String]) -> Result<Vec<Case>, BenchError> {
        if filters.is_empty() {
            return Ok(CASES.to_vec());
        }
        let mut cases = Vec::new();
        let mut seen = BTreeSet::new();
        for filter in filters {
            let found = if filter.contains('@') {
                vec![Self::exact(filter)?]
            } else {
                CASES
                    .iter()
                    .copied()
                    .filter(|c| c.name.contains(filter))
                    .collect()
            };
            if found.is_empty() {
                return Err(BenchError::NoScenario(filter.clone()));
            }
            for case in found {
                if seen.insert((case.name, case.size)) {
                    cases.push(case);
                }
            }
        }
        Ok(cases)
    }

    pub(crate) fn run(self, bench: &mut Bench) -> Outcome {
        match self.work {
            Work::Scene(run) => run(bench),
            Work::Table(op) => rows::run(bench, op, false),
        }
    }
}

impl Display for Case {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        match self.size {
            0 => f.write_str(self.name),
            size => write!(f, "{}@{size}", self.name),
        }
    }
}

fn split(filter: &str) -> Result<(&str, Option<usize>), BenchError> {
    let Some((name, size)) = filter.split_once('@') else {
        return Ok((filter, None));
    };
    let parsed = size.replace('_', "").parse().ok().filter(|size| *size > 0);
    let size = parsed.ok_or_else(|| BenchError::BadSize(filter.to_owned()))?;
    Ok((name, Some(size)))
}

fn static_change(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    flip(bench, 200, |hot| {
        let color = move || Color::rgb(if hot.get() { 0xf38ba8 } else { 0x313244 });
        let cells = (0..count).map(move |index| {
            if index == count / 2 {
                cell(index).bg(color)
            } else {
                cell(index).bg(0x1e1e2e)
            }
        });
        div().size_full().flex().flex_wrap().children(cells)
    })
}

fn theme_switch(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    let theme = bench.mount(|| {
        let buttons =
            (0..count).map(|index| view! { <button test_id={format!("b{index}")} label="Save"/> });
        let view = div().size_full().flex().flex_wrap().children(buttons);
        (view, Theme::current())
    })?;
    bench.frames(20, |_, frame| {
        theme.set(UiPalette::for_dark(frame.is_multiple_of(2)));
    })
}

fn enabled_toggle(bench: &mut Bench) -> Outcome {
    flip(bench, 100, |disabled| {
        div()
            .size_full()
            .child(button("Save").test_id("save").disabled(disabled))
    })
}

fn selection_change(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    let selected = bench.mount(|| {
        let selected = signal(Some(0_usize));
        let selection = selector(move || selected.get());
        let rows = (0..count).map(move |index| {
            let on = selection.is(Some(index));
            let color = move || Color::rgb(if on.get() { 0x89b4fa } else { 0x1e1e2e });
            div().h(4.0).w_full().bg(color)
        });
        (div().size_full().flex().col().children(rows), selected)
    })?;
    bench.frames(200, |_, frame| {
        selected.set(Some((frame * 37 % count as u64) as usize));
    })
}

fn idle_editor(bench: &mut Bench) -> Outcome {
    bench.mount(|| {
        let editor = editable(signal(String::new())).w(200.0).autofocus();
        (div().size_full().child(editor), ())
    })?;
    bench.warm_up(|_, _| {})?;
    bench.measure(|ui| {
        ui.key_down(KeyEvent::typed("a"));
    })?;
    for _ in 1..1260 {
        bench.measure(|_| {})?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Edit {
    Type,
    Move,
}

fn editor(bench: &mut Bench, edit: Edit, access: bool) -> Outcome {
    let mut source = String::new();
    for line in 0..bench.size() {
        let _ = writeln!(
            source,
            "line {line}: the quick brown fox jumps over the lazy dog"
        );
    }
    bench.mount(|| {
        let editor = editable(signal(source)).multiline().size_full().autofocus();
        (div().size_full().child(editor), ())
    })?;
    bench.frames(200, |ui, frame| {
        if access {
            ui.access_tree();
        }
        match edit {
            Edit::Type => {
                ui.key_down(KeyEvent::typed("x"));
            }
            Edit::Move => {
                ui.press(if frame.is_multiple_of(2) {
                    "right"
                } else {
                    "left"
                });
            }
        }
    })
}

fn code_editor_typing(bench: &mut Bench) -> Outcome {
    let lines = bench.size();
    let mut source = String::new();
    for line in 0..lines {
        let _ = writeln!(source, "    let value_{line:06} = compute({line:06}) * 2;");
    }
    let handle = bench.mount(|| {
        let mut model = Editor::new(Document::source(ReplicaId::new(1), &source));
        let view = model.attach(Selection::caret(0));
        let handle = virtual_list_handle();
        let view = view.map(|view| {
            code_editor((signal(model), view))
                .handle(handle)
                .size_full()
        });
        (div().size_full().children(view.ok()), handle)
    })?;
    bench.setup(|_| handle.scroll_to_row(CODE_TOP_ROW, Align::Top))?;
    bench.setup(|ui| ui.click(CENTER))?;
    bench.frames(200, |ui, frame| {
        if frame.is_multiple_of(2) {
            ui.key_down(KeyEvent::typed("x"));
        } else {
            ui.press("backspace");
        }
    })
}

fn layers_animation(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    toggle_until_still(bench, |on| {
        let layers = (0..count).map(move |index| {
            div()
                .absolute()
                .left((index % 40) as f32 * 20.0)
                .top((index / 40) as f32 * 20.0)
                .size(16.0)
                .rounded(Corners::all(4.0))
                .bg(Color::hsl(index as f32 * 3.0, 0.7, 0.6))
                .translate_x(move || if on.get() { 12.0 } else { 0.0 })
                .rotate(move || if on.get() { 90.0 } else { 0.0 })
                .scale(move || if on.get() { 1.3 } else { 1.0 })
                .transition(Spring::bouncy())
        });
        div().size_full().bg(0x1e1e2e).children(layers)
    })
}

fn static_layers_animation(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    toggle_until_still(bench, |on| {
        let mover = div()
            .absolute()
            .left(40.0)
            .top(CENTER.y)
            .size(48.0)
            .bg(0xf38ba8)
            .translate_x(move || if on.get() { 600.0 } else { 0.0 })
            .transition(Spring::bouncy());
        div()
            .size_full()
            .bg(0x1e1e2e)
            .children(tiles(count, SIZE.width))
            .child(mover)
    })
}

fn static_layers_fling(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    let half = SIZE.width / 2.0;
    fling(bench, Point::new(half * 1.5, CENTER.y), || {
        let list = virtual_list(|| 10_000, ROW_HEIGHT, plain_row)
            .absolute()
            .left(half)
            .top(0.0)
            .w(half)
            .h_full();
        div()
            .size_full()
            .relative()
            .children(tiles(count, half))
            .child(list)
    })
}

fn nested_layers_fling(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    let row = |index: usize| {
        striped(Color::hsl(index as f32 * 3.0, 0.5, 0.4))
            .h(ROW_HEIGHT)
            .flex_shrink(0.0)
            .child(text(format!("Row {index}")))
            .layer()
    };
    fling(bench, CENTER, || {
        scroll()
            .size_full()
            .flex()
            .col()
            .children((0..count).map(row))
    })
}

fn fling<T: View>(bench: &mut Bench, pointer: Point, view: impl FnOnce() -> T) -> Outcome {
    bench.mount(|| (view(), ()))?;
    for _ in 0..DRAGS {
        bench.setup(|ui| {
            ui.pointer_moved(pointer);
            ui.scroll_drag(Point::new(0.0, -60.0));
        })?;
    }
    bench.measure(|ui| {
        ui.scroll_release();
    })?;
    for _ in DRAGS + 1..FLING_FRAMES {
        if !bench.is_moving()? {
            break;
        }
        bench.measure(|_| {})?;
    }
    Ok(())
}

fn glass(bench: &mut Bench, panels: usize) -> Outcome {
    let panel = move |index: usize| {
        div()
            .absolute()
            .left(0.0)
            .right(GUTTER)
            .top(pct(index as f32 * 100.0 / panels as f32))
            .h(pct(100.0 / panels as f32))
            .backdrop(Glass::new().blur(24.0))
    };
    let pointer = Point::new(SIZE.width - GUTTER / 2.0, CENTER.y);
    scroll_by(bench, pointer, 300, || {
        div()
            .size_full()
            .relative()
            .child(behind_glass())
            .children((0..panels).map(panel))
    })
}

fn glass_caret(bench: &mut Bench, scrolls: bool) -> Outcome {
    let on = toggled(bench, |on| {
        let shade = move || Color::rgb(if on.get() { 0xffffff } else { 0x11111b });
        let caret = div().absolute().left(CENTER.x).top(CENTER.y).w(2.0).h(18.0);
        div()
            .size_full()
            .relative()
            .child(behind_glass())
            .child(caret.bg(shade))
            .child(
                div()
                    .absolute()
                    .inset(MARGIN)
                    .backdrop(Glass::new().blur(24.0)),
            )
    })?;
    bench.frames(300, |ui, frame| {
        if scrolls && frame % 16 < 8 {
            ui.pointer_moved(Point::new(MARGIN / 2.0, CENTER.y));
            ui.scroll(Point::new(0.0, -40.0));
        } else {
            on.set(frame.is_multiple_of(2));
        }
    })
}

fn behind_glass() -> impl View {
    virtual_list(|| 100_000, ROW_HEIGHT, glass_row).size_full()
}

fn glass_row(index: usize) -> Div {
    striped(Color::hsl(index as f32 * 11.0, 0.6, 0.45))
        .child(text(format!("Row {index} behind the glass")).color(Color::WHITE))
}

fn scroll_list(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    let row = |index: usize| {
        let shade = if index.is_multiple_of(2) {
            0x1e1e2e
        } else {
            0x313244
        };
        let label = text(format!("Row {index} of a long virtual list")).color(0xcdd6f4);
        striped(Color::rgb(shade)).child(label)
    };
    scroll_by(bench, CENTER, 1000, || {
        virtual_list(move || count, ROW_HEIGHT, row).size_full()
    })
}

fn keyed_prepend(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    let (model, handle) = bench.mount(|| {
        let model = keyed_list(|key: &usize| *key);
        model.extend(0..count);
        let handle = virtual_list_handle();
        let view = virtual_list(model, ROW_HEIGHT, move |index| {
            let key = key_at(model, index).expect("mounted row has a key");
            div().size_full().child(text(format!("Message {key}")))
        });
        (view.handle(handle).size_full(), (model, handle))
    })?;
    bench.setup(|_| handle.scroll_to_row(count / 2, Align::Top))?;
    bench.warm_up(|_, _| {})?;
    for added in 0..100 {
        let top = handle.top_row().get_untracked();
        assert_eq!(key_at(model, top), Some(count / 2));
        bench.measure(|_| model.prepend(count + added))?;
    }
    Ok(())
}

fn key_at(model: KeyedList<usize, usize>, index: usize) -> Option<usize> {
    model
        .order()
        .with_untracked(|order| order.get(index).copied())
}

fn row_identity_prepend(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    let (keys, handle) = bench.mount(|| {
        let keys = signal((0..count).collect::<VecDeque<_>>());
        let handle = virtual_list_handle();
        let rows = keys.keyed_by(|key| *key);
        let view = virtual_list(rows, ROW_HEIGHT, move |index| {
            let key = keys.with_untracked(|keys| keys[index]);
            div().size_full().child(text(format!("Message {key}")))
        })
        .handle(handle)
        .size_full();
        (view, (keys, handle))
    })?;
    bench.setup(|_| handle.scroll_to_row(count / 2, Align::Top))?;
    bench.warm_up(|_, _| {})?;
    for added in 0..100 {
        let top = handle.top_row().get_untracked();
        assert_eq!(
            keys.with_untracked(|keys| keys.get(top).copied()),
            Some(count / 2)
        );
        bench.measure(|_| keys.update(|keys| keys.push_front(count + added)))?;
    }
    Ok(())
}

fn data_table_scroll(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    scroll_by(bench, CENTER, 1000, || {
        let rows = virtual_items(move || count, |index| index);
        let table = view! {
            <data_table rows=rows
                 column=column("Title", |index: &usize| view! { <text>{format!("Track {index}")}</text> }).flex(1.4)
                 column={column("Artist", |index: &usize| {
                     view! { <text>{format!("Artist {}", index % 97)}</text> }
                 })}
                 column={column("Plays", |index: &usize| {
                     view! { <text>{(index * 7919 % 100_000).to_string()}</text> }
                 })}
                 column={column("Length", |index: &usize| {
                     view! { <text>{format!("{}:{:02}", 2 + index % 5, index % 60)}</text> }
                 })}/>
        };
        view! { <div size_full flex col>{table}</div> }
    })
}

fn scroll_fling(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    fling(bench, CENTER, || {
        virtual_list(move || count, ROW_HEIGHT, plain_row).size_full()
    })
}

fn relayout(bench: &mut Bench, nested: bool) -> Outcome {
    let count = bench.size();
    let columns = count.isqrt().max(1);
    flip(bench, 200, |wide| {
        let sized = move |index: usize| {
            if index == count / 2 {
                cell(index).w(move || if wide.get() { 20.0 } else { 14.0 })
            } else {
                cell(index)
            }
        };
        let root = div().size_full().flex().flex_wrap();
        if nested {
            root.col()
                .children((0..count).step_by(columns).map(move |start| {
                    div()
                        .flex()
                        .children((start..start.saturating_add(columns).min(count)).map(sized))
                }))
        } else {
            root.children((0..count).map(sized))
        }
    })
}

fn resize(bench: &mut Bench) -> Outcome {
    let count = bench.size();
    bench.mount(|| (cells(count), ()))?;
    bench.frames(100, |ui, frame| {
        let scale = if frame.is_multiple_of(2) { 0.8 } else { 1.0 };
        ui.set_size(Size::new(SIZE.width * scale, SIZE.height * scale));
    })
}

fn mount(bench: &mut Bench) -> Outcome {
    let elements = bench.size();
    bench.mount(|| {
        let grid = cells(elements / 2);
        let grid = if elements.is_multiple_of(2) {
            grid
        } else {
            grid.child(div().w(14.0).h(12.0))
        };
        (grid, ())
    })?;
    bench.frames(10, |_, _| {})
}

fn markdown_stream(bench: &mut Bench) -> Outcome {
    let lines: Vec<String> = (document().lines().map(|line| format!("{line}\n"))).collect();
    let stream = bench.mount(|| {
        let stream = signal(MarkdownStream::new());
        let view = div().size_full().p(16.0).child(markdown(stream));
        (view, stream)
    })?;
    bench.frames(300, |_, frame| {
        if let Some(line) = lines.get(frame as usize) {
            stream.update(|stream| {
                stream.push(line);
            });
        }
    })
}

fn markdown_document(bench: &mut Bench) -> Outcome {
    bench.mount(|| {
        let parsed = MarkdownDocument::parse(document());
        (div().size_full().p(16.0).child(markdown(parsed)), ())
    })?;
    bench.frames(10, |_, _| {})
}

fn glyph_stream(bench: &mut Bench) -> Outcome {
    let frames = bench.size() as u64;
    let size = bench.mount(|| {
        let size = signal(12.0);
        let view = div()
            .size_full()
            .p(16.0)
            .child(text(STREAM_GLYPHS).text_size(move || size.get()));
        (view, size)
    })?;
    bench.frames(frames, |_, frame| {
        size.set(12.0 + (frame % 400) as f32 * 0.25);
    })?;
    let (memory, image) = bench.setup(|ui| Ok::<_, TestError>((ui.memory()?, ui.render()?)))??;
    if memory.atlas > Atlas::MAX_BYTES {
        return Err(BenchError::Unbounded {
            what: "the atlas",
            bytes: memory.atlas,
            limit: Atlas::MAX_BYTES,
        });
    }
    if image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| pixel[..3] == [0; 3])
    {
        return Err(BenchError::Blank("the last streamed glyphs"));
    }
    Ok(())
}

fn gallery(bench: &mut Bench) -> Outcome {
    bench.mount(|| {
        let name = signal(String::from("Rouge"));
        let rows = (0..24).map(move |row| {
            div()
                .flex()
                .items_center()
                .gap(8.0)
                .child(text(format!("Setting {row}")).w(120.0))
                .children((0..4).map(move |column| {
                    button(format!("Action {column}")).test_id(format!("action-{row}-{column}"))
                }))
        });
        let view = div()
            .size_full()
            .flex()
            .col()
            .gap(4.0)
            .p(16.0)
            .child(text(move || format!("Hello, {}", name.get())).text_size(20.0))
            .child(editable(name).w(240.0))
            .children(rows);
        (view, ())
    })?;
    bench.frames(600, |ui, frame| {
        let sweep = (frame % 120) as f32 / 120.0;
        ui.pointer_moved(Point::new(SIZE.width * sweep, SIZE.height * (1.0 - sweep)));
    })
}

fn toggled<T: View>(
    bench: &mut Bench,
    view: impl FnOnce(Signal<bool>) -> T,
) -> Result<Signal<bool>, BenchError> {
    bench.mount(|| {
        let on = signal(false);
        (view(on), on)
    })
}

fn flip<T: View>(bench: &mut Bench, frames: u64, view: impl FnOnce(Signal<bool>) -> T) -> Outcome {
    let on = toggled(bench, view)?;
    bench.frames(frames, |_, frame| on.set(frame.is_multiple_of(2)))
}

fn scroll_by<T: View>(
    bench: &mut Bench,
    pointer: Point,
    frames: u64,
    view: impl FnOnce() -> T,
) -> Outcome {
    bench.mount(|| (view(), ()))?;
    bench.frames(frames, |ui, _| {
        ui.pointer_moved(pointer);
        ui.scroll(Point::new(0.0, -40.0));
    })
}

fn toggle_until_still<T: View>(bench: &mut Bench, view: impl FnOnce(Signal<bool>) -> T) -> Outcome {
    let on = toggled(bench, view)?;
    bench.warm_up(|_, _| {})?;
    for toggle in 0..TOGGLES {
        bench.measure(|_| on.set(toggle.is_multiple_of(2)))?;
        while bench.is_moving()? {
            bench.measure(|_| {})?;
        }
    }
    Ok(())
}

fn plain_row(index: usize) -> Div {
    striped(Color::rgb(0x1e1e2e)).child(text(format!("Row {index}")))
}

fn striped(color: Color) -> Div {
    div().size_full().flex().items_center().px(12.0).bg(color)
}

fn cell(index: usize) -> Div {
    div()
        .w(14.0)
        .h(12.0)
        .child(text(format!("{index}")).text_size(8.0))
}

fn tiles(count: usize, width: f32) -> impl Iterator<Item = Div> {
    let columns = ((width / TILE) as usize).max(1);
    (0..count).map(move |index| {
        div()
            .absolute()
            .left((index % columns) as f32 * TILE)
            .top((index / columns) as f32 * TILE)
            .size(TILE - 1.0)
            .bg(Color::hsl(index as f32 * 3.0, 0.5, 0.4))
            .layer()
    })
}

fn cells(count: usize) -> Div {
    div()
        .size_full()
        .flex()
        .flex_wrap()
        .children((0..count).map(cell))
}

fn document() -> String {
    let mut source = String::new();
    for section in 0..30 {
        let _ = write!(
            source,
            "## Section {section}\n\n\
             Rouge renders **bold**, *italic* and `inline code`, and links such as \
             [the docs](https://docs.rs/rouge) or https://example.com/{section}.\n\n\
             - the first point of section {section}\n\
             - a second point with `code`\n\
             - a third point that runs on long enough to wrap onto another line of text\n\n\
             ```rust\n\
             fn section_{section}(values: &[u32]) -> u32 {{\n\
             \x20   let total: u32 = values.iter().sum();\n\
             \x20   println!(\"section {section}: {{total}}\");\n\
             \x20   total * {section}\n\
             }}\n\
             ```\n\n\
             > A quoted remark closes section {section}.\n\n"
        );
    }
    source
}
