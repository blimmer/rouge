#![cfg(feature = "syntax")]

use rouge_core::editor::{
    Document, EditError, Editor, ReplicaId, Selection, SelectionRange, ViewId,
};
use rouge_core::testing::{Member, RED, Room, TestResult, TestUi};
use rouge_core::{
    Align, Apply, Color, ImeEvent, Point, PointerButton, Rect, Styled, UiPalette,
    VirtualListHandle, Wake, div, virtual_list_handle,
};
use rouge_reactive::{Signal, signal};
use rouge_syntax::{DocumentHighlights, FontStyle, SyntaxStyle, SyntaxTheme, analyze};
use rouge_theme::Rgba;
use rouge_widgets::testing::component_test;
use rouge_widgets::{CodeEditor, code_editor};
use std::sync::Arc;

#[rouge_core::test]
fn a_hundred_thousand_lines_mount_only_the_rows_around_the_viewport() -> TestResult {
    let source = Source::lines(100_000)?;
    let (ui, _) = source.build();
    let mounted = rows(&ui, "code-line-");
    assert!((20..=48).contains(&mounted), "{mounted} rows");
    assert_eq!(
        ui.text_of("code-line-3").as_deref(),
        Some("line 3 of the file4")
    );
    assert!(
        ui.stats().elements < 400,
        "{} elements",
        ui.stats().elements
    );
    Ok(())
}

#[rouge_core::test]
fn flinging_through_a_long_file_leaves_the_ui_thread_asleep_between_remounts() -> TestResult {
    let source = Source::lines(10_000)?;
    let (mut ui, _) = source.build();
    ui.pointer_moved(Point::new(WIDTH / 2.0, HEIGHT / 2.0));
    ui.flick(Point::new(0.0, -100.0), 0.05);
    assert_ne!(ui.next_frame(), Wake::Now, "{:?}", ui.busy());
    let before = source.handle.scroll_handle().offset().y;
    ui.advance(0.3);
    assert!(source.handle.scroll_handle().offset().y > before + 20.0);
    assert!(
        ui.text_of(&format!(
            "code-line-{}",
            source.handle.top_row().get_untracked()
        ))
        .is_some()
    );
    Ok(())
}

#[rouge_core::test]
fn the_caret_row_takes_ime_and_typing_while_scrolled_away_and_typing_scrolls_back() -> TestResult {
    let source = Source::lines(10_000)?;
    let (mut ui, editor) = source.build();
    ui.click_on("code-line-2")?;
    ui.press("home");
    let handle = source.handle;
    handle.scroll_to_row(5_000, Align::Top);
    ui.advance(0.0);
    assert!(
        ui.text_of("code-line-2").is_some(),
        "the caret's row stays mounted"
    );
    assert!(
        ui.text_cursor_area().is_some(),
        "the IME still has a caret rect"
    );
    ui.ime(ImeEvent::Preedit {
        text: "ni".into(),
        cursor: Some((2, 2)),
    });
    ui.advance(0.0);
    assert_eq!(line(editor, 2), "niline 2 of the file");
    assert_eq!(ui.editor().ok_or("editor")?.marked(), Some(0..2));
    ui.ime(ImeEvent::Commit("你".into()));
    ui.advance(0.0);
    assert_eq!(line(editor, 2), "你line 2 of the file");

    handle.scroll_to_row(4_000, Align::Top);
    ui.advance(0.0);
    assert_eq!(handle.top_row().get(), 4_000);
    ui.type_text("!");
    ui.advance(0.0);
    assert_eq!(line(editor, 2), "你!line 2 of the file");
    assert!(handle.top_row().get() <= 2, "typing scrolls back");
    let caret = ui.text_cursor_area().ok_or("caret")?;
    assert!(viewport().contains(caret.origin), "{caret:?}");
    Ok(())
}

#[rouge_core::test]
fn the_wheel_scrolls_away_from_the_caret_while_the_ime_sends_empty_preedits() -> TestResult {
    let source = Source::lines(1_000)?;
    let (mut ui, _) = source.build();
    ui.click_on("code-line-10")?;
    for _ in 0..10 {
        ui.scroll(Point::new(0.0, -100.0));
        ui.ime(ImeEvent::Preedit {
            text: String::new(),
            cursor: None,
        });
        ui.advance(0.0);
    }
    let top = source.handle.top_row().get();
    assert!(top >= 40, "{top}");
    Ok(())
}

#[rouge_core::test]
fn dragging_a_selection_below_the_editor_keeps_scrolling_and_extending_it() -> TestResult {
    let source = Source::lines(1_000)?;
    let (mut ui, editor) = source.build();
    let from = ui.center_of("code-line-2")?;
    ui.pointer_moved(from);
    ui.pointer_down(PointerButton::Primary);
    ui.pointer_moved(Point::new(from.x, HEIGHT - 40.0));
    ui.pointer_moved(Point::new(from.x, HEIGHT + 30.0));
    for _ in 0..60 {
        ui.advance(1.0 / 60.0);
    }
    ui.pointer_up(PointerButton::Primary);
    let top = source.handle.top_row().get();
    let selection = editor.with(|model| model.selection(source.view).map(|it| it.primary()))?;
    assert!(top > 10, "{top}");
    assert!((line_start(editor, 2)..line_start(editor, 3)).contains(&selection.anchor));
    assert!(selection.head > line_start(editor, top), "{selection:?}");
    Ok(())
}

#[rouge_core::test]
fn tab_inserts_spaces_at_the_selection() -> TestResult {
    let source = Source::lines(10)?.tab_size(2);
    let (mut ui, editor) = source.build();
    ui.click_on("code-line-4")?;
    ui.press("home");
    ui.press("tab");
    assert_eq!(line(editor, 4), "  line 4 of the file");
    assert!(ui.has_focus(), "tab stays in the editor");
    ui.press("shift-end");
    ui.press("tab");
    assert_eq!(line(editor, 4), "    ");
    Ok(())
}

#[rouge_core::test]
fn tab_indents_every_caret_as_one_undo_step() -> TestResult {
    let source = Source::text("one\ntwo\nthree")?.tab_size(2);
    let (mut ui, editor) = source.build();
    ui.click_on("code-line-0")?;
    let carets = [SelectionRange::caret(0), SelectionRange::caret(4)];
    let select = |model: &mut Editor| {
        model.edit(source.view, |tx| {
            tx.select(Selection::new(carets, 0)?);
            Ok(())
        })
    };
    editor.try_update(select).ok_or("editor")??;
    ui.press("tab");
    assert_eq!([line(editor, 0), line(editor, 1)], ["  one", "  two"]);
    ui.press("cmd-z");
    assert_eq!([line(editor, 0), line(editor, 1)], ["one", "two"]);
    Ok(())
}

#[rouge_core::test]
fn the_gutter_numbers_lines_and_stays_put_while_the_code_scrolls_sideways() -> TestResult {
    let source = Source::text(&format!("short\n{}\nend", "x".repeat(400)))?;
    let (mut ui, _) = source.build();
    assert_eq!(ui.text_of("code-gutter-0").as_deref(), Some("1"));
    assert_eq!(ui.text_of("code-gutter-2").as_deref(), Some("3"));
    let (gutter, code) = (
        ui.rect_of("code-gutter-1")?,
        ui.text_bounds("xxx").ok_or("code")?,
    );
    ui.pointer_moved(Point::new(200.0, 30.0));
    ui.scroll(Point::new(-150.0, 0.0));
    ui.advance(0.0);
    assert_eq!(ui.rect_of("code-gutter-1")?, gutter);
    let moved = ui.text_bounds("xxx").ok_or("code")?;
    assert!(moved.origin.x < code.origin.x - 100.0, "{moved:?} {code:?}");
    Ok(())
}

#[rouge_core::test]
fn remote_members_rebind_rows_without_remounting_and_paint_their_cursor() -> TestResult {
    let document = Document::source(ReplicaId::new(1), &numbered(1_000));
    let room = Room::builder(document)
        .member("Ada", 0x00_00_ff)
        .member("Grace", 0xff_00_00)
        .build()?;
    let ada = room.member(0).ok_or("ada")?;
    let grace = room.member(1).ok_or("grace")?;
    let source = Source::member(&ada);
    let (mut ui, editor) = source.build();
    source.handle.scroll_to_row(500, Align::Top);
    ui.advance(0.0);
    assert_eq!(
        ui.text_of("code-line-505").as_deref(),
        Some("line 505 of the file506")
    );
    ui.click_on("code-line-505")?;

    let before = ui.stats();
    grace.editor().update(|model| {
        let _ = model.edit(grace.view(), |tx| tx.replace(0..0, "added\n"));
    });
    room.settle();
    ui.advance(0.0);
    let after = ui.stats() - before;
    assert_eq!(line(editor, 505), "line 504 of the file");
    assert_eq!(
        ui.text_of("code-line-505").as_deref(),
        Some("line 504 of the file506")
    );
    assert_eq!(source.handle.top_row().get(), 500);
    assert_eq!((after.elements_created, after.elements_removed), (0, 0));

    let row = ui.rect_of("code-line-503")?;
    assert!(!ui.render()?.any(row, |pixel| pixel == RED));
    let offset = line_start(grace.editor(), 503) + 4;
    grace.editor().update(|model| {
        let _ = model.edit(grace.view(), |tx| {
            tx.select(Selection::caret(offset));
            Ok(())
        });
    });
    room.settle();
    ui.advance(0.0);
    let image = ui.render()?;
    assert!(image.any(row, |pixel| pixel == RED), "grace's caret");
    assert!(!image.any(ui.rect_of("code-line-504")?, |pixel| pixel == RED));
    Ok(())
}

#[rouge_core::test]
fn highlights_color_each_line_and_follow_a_new_analysis() -> TestResult {
    let text = "fn main() {}\nlet x = 1;";
    let highlights = signal(analyze("rust", text).highlights);
    let (mut ui, _) = Source::text(text)?.highlights(highlights).build();
    let (first, second) = (ui.rect_of("code-line-0")?, ui.rect_of("code-line-1")?);
    let image = ui.render()?;
    assert!(image.any(first, reddish), "fn is a keyword");
    assert!(image.any(second, reddish), "so is let");

    highlights.set(Arc::new(DocumentHighlights::default()));
    ui.advance(0.0);
    let image = ui.render()?;
    assert!(!image.any(first, reddish));
    Ok(())
}

const WIDTH: f32 = 400.0;
const HEIGHT: f32 = 400.0;

#[derive(Clone, Copy)]
struct Source {
    editor: Signal<Editor>,
    view: ViewId,
    handle: VirtualListHandle,
    tab_size: u8,
    highlights: Option<Signal<Arc<DocumentHighlights>>>,
}

impl Source {
    fn lines(count: usize) -> Result<Self, EditError> {
        Self::text(&numbered(count))
    }

    fn text(text: &str) -> Result<Self, EditError> {
        let mut model = Editor::new(Document::source(ReplicaId::new(1), text));
        let view = model.attach(Selection::caret(0))?;
        Ok(Source {
            editor: signal(model),
            view,
            handle: virtual_list_handle(),
            tab_size: 4,
            highlights: None,
        })
    }

    fn member(member: &Member) -> Self {
        Source {
            editor: member.editor(),
            view: member.view(),
            handle: virtual_list_handle(),
            tab_size: 4,
            highlights: None,
        }
    }

    fn highlights(mut self, highlights: Signal<Arc<DocumentHighlights>>) -> Self {
        self.highlights = Some(highlights);
        self
    }

    fn tab_size(mut self, columns: u8) -> Self {
        self.tab_size = columns;
        self
    }

    fn build(self) -> (TestUi, Signal<Editor>) {
        let ui = component_test()
            .size(WIDTH, HEIGHT)
            .clear(Color::WHITE)
            .palette(UiPalette::default())
            .build(move || {
                let editor = code_editor((self.editor, self.view))
                    .handle(self.handle)
                    .tab_size(self.tab_size)
                    .syntax(keywords_in_red())
                    .when_some(self.highlights, CodeEditor::highlights)
                    .test_id("code");
                div().size_full().child(editor)
            });
        (ui, self.editor)
    }
}

fn viewport() -> Rect {
    Rect::new(0.0, 0.0, WIDTH, HEIGHT)
}

fn rows(ui: &TestUi, prefix: &str) -> usize {
    let named = ui.named_bounds().into_iter();
    named.filter(|(name, _)| name.starts_with(prefix)).count()
}

fn line(editor: Signal<Editor>, index: usize) -> String {
    editor.with_untracked(|model| {
        let doc = model.document();
        doc.text_for_range(doc.line_range(index)).collect()
    })
}

fn line_start(editor: Signal<Editor>, index: usize) -> usize {
    editor.with_untracked(|model| model.document().line_range(index).start)
}

fn numbered(count: usize) -> String {
    let lines: Vec<String> = (0..count)
        .map(|line| format!("line {line} of the file"))
        .collect();
    lines.join("\n")
}

fn reddish([r, g, b, _]: [u8; 4]) -> bool {
    r > 160 && g < 90 && b < 90
}

fn keywords_in_red() -> SyntaxTheme {
    let style = SyntaxStyle {
        foreground: Rgba::new(255, 0, 0, 255),
        font_style: FontStyle::default(),
    };
    SyntaxTheme::new(&[("keyword".to_owned(), style)].into_iter().collect())
}
