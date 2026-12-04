#[path = "tree/edit_test.rs"]
mod edit;
#[path = "tree/editor_test.rs"]
mod editor;

use rouge_core::Wake;
use rouge_core::editor::{
    Atom, AtomKindId, AtomSpec, AttrKind, AttrSpec, Attrs, Document, Edit, EditError, Editor,
    HistoryMode, KindSpec, Mark, MarkId, MarkSpec, Node, Patch, PeerPresence, ReplicaId, Schema,
    Selection, SelectionGoal, TextModel, ViewId,
};
use rouge_core::testing::{
    BLUE, RED, TestResult, TestUi, TestUiBuilder, WHITE, assert_near, counter,
};
use rouge_core::{
    Apply, ClipboardMedia, Color, EditAction, Editable, ImeEvent, Key, MemoryClipboard, Modifiers,
    Point, PointerButton, SpanStyle, Styled, div, editable, editable_document, scroll,
    virtual_list,
};
use rouge_reactive::{Runtime, Signal, signal};
use rouge_render::headless::Image;
use std::cell::RefCell;
use std::error::Error;
use std::ops::Range;
use std::rc::Rc;

#[test]
fn editing_keeps_reactive_glyph_spans_and_selection() -> TestResult {
    let _rt = Runtime::new().enter();
    let value = signal("MM".to_owned());
    let selection = signal(2..2);
    let color = signal(Color::RED);
    let mut ui = TestUi::canvas(|| {
        editable(value)
            .autofocus()
            .multiline()
            .selection(selection)
            .text_size(32.0)
            .spans(move || {
                vec![(
                    0..value.get().len(),
                    SpanStyle {
                        color: Some(color.get()),
                        ..Default::default()
                    },
                )]
            })
    });
    let before = ui.render()?;
    assert!((0..45).any(|y| (0..50).any(|x| before.pixel(x, y) == RED)));
    ui.type_text("M");
    color.set(Color::BLUE);
    ui.advance(0.0);
    let after = ui.render()?;
    assert!((0..45).any(|y| (0..50).any(|x| after.pixel(x, y) == BLUE)));
    assert_eq!(value.get(), "MMM");
    assert_eq!(selection.get(), 3..3);
    Ok(())
}

#[test]
fn clipboard_shortcuts_copy_cut_and_paste() {
    let _rt = Runtime::new().enter();
    let value = signal("copy me".to_owned());
    let clipboard = MemoryClipboard::new();
    let mut ui = field(value);
    ui.set_clipboard(clipboard.clone());
    ui.click(Point::new(20.0, 15.0));
    ui.press("cmd-c");
    assert_eq!(clipboard.text(), None, "nothing is selected yet");
    ui.press("cmd-a");
    ui.press("cmd-x");
    assert_eq!(
        (value.get().as_str(), clipboard.text().as_deref()),
        ("", Some("copy me"))
    );
    clipboard.set_text("line one\nline two");
    ui.press("cmd-v");
    ui.press("cmd-v");
    assert_eq!(
        value.get(),
        "line one line twoline one line two",
        "newlines are flattened in one line"
    );
}

#[test]
fn caret_and_selection_are_painted_only_while_focused() -> TestResult {
    let _rt = Runtime::new().enter();
    let value = signal(String::new());
    let mut ui = TestUiBuilder::default().clear(Color::WHITE).build(move || {
        let field = editable(value)
            .w(100.0)
            .text_size(20.0)
            .caret_color(Color::RED)
            .selection_color(Color::BLUE);
        div().size_full().p(10.0).child(field)
    });
    assert_near(ui.pixel(10, 24)?, WHITE, "no caret without focus");
    ui.click(Point::new(20.0, 20.0));
    ui.advance(0.0);
    assert_near(
        ui.pixel(10, 24)?,
        RED,
        "caret at the start of an empty field",
    );
    ui.type_text("MMMM");
    ui.press("cmd-a");
    ui.advance(0.0);
    let img = ui.render()?;
    assert_near(img.pixel(11, 12), BLUE, "selection behind the text");
    ui.type_text("MMMMMMMMMMMMMMMMMMMM");
    ui.advance(0.0);
    let img = ui.render()?;
    assert_near(
        img.pixel(130, 24),
        WHITE,
        "long text is clipped to the field",
    );
    let caret = ui.text_cursor_area().ok_or("caret")?;
    assert!(
        caret.origin.x <= 110.0,
        "the field scrolls to keep the caret visible: {caret:?}"
    );
    Ok(())
}

#[test]
fn history_groups_typing_restores_selection_and_invalidates_redo_on_new_edits() -> TestResult {
    let _rt = Runtime::new().enter();
    let value = signal(String::new());
    let selection = signal(0..0);
    let mut ui = TestUiBuilder::default().build(|| editable(value).selection(selection).w_full());
    ui.click(Point::new(5.0, 10.0));
    ui.type_text("hello");
    assert_eq!(selection.get(), 5..5);
    assert!(ui.dispatch_action(EditAction::Undo));
    assert_eq!(value.get(), "");
    assert_eq!(selection.get(), 0..0);
    ui.press("cmd-shift-z");
    assert_eq!(value.get(), "hello");
    selection.set(1..4);
    ui.advance(0.0);
    ui.type_text("i");
    assert_eq!(value.get(), "hio");
    ui.press("cmd-z");
    assert_eq!(value.get(), "hello");
    assert_eq!(selection.get(), 1..4);
    ui.type_text("ey");
    assert_eq!(value.get(), "heyo");
    ui.dispatch_action(EditAction::Redo);
    assert_eq!(value.get(), "heyo");
    value.set("external".into());
    ui.advance(0.0);
    ui.dispatch_action(EditAction::Undo);
    assert_eq!(value.get(), "external");
    Ok(())
}

#[test]
fn ime_commit_is_one_undo_transaction_and_selection_clamps_to_utf8_boundaries() {
    let _rt = Runtime::new().enter();
    let value = signal("a".to_owned());
    let selection = signal(1..1);
    let mut ui = TestUiBuilder::default()
        .build(|| editable(value).selection(selection).w_full().autofocus());
    ui.ime(ImeEvent::Preedit {
        text: "n".into(),
        cursor: Some((1, 1)),
    });
    ui.ime(ImeEvent::Preedit {
        text: "ni".into(),
        cursor: Some((2, 2)),
    });
    ui.ime(ImeEvent::Commit("日".into()));
    assert_eq!(value.get(), "a日");
    ui.dispatch_action(EditAction::Undo);
    assert_eq!(value.get(), "a");
    ui.dispatch_action(EditAction::Redo);
    assert_eq!(value.get(), "a日");
    selection.set(2..500);
    ui.advance(0.0);
    assert_eq!(selection.get(), 1..4);
}

#[test]
fn a_typed_newline_submits_a_single_line_field_without_inserting_it() {
    let _rt = Runtime::new().enter();
    let value = signal(String::new());
    let submitted = signal(String::new());
    let mut ui = TestUiBuilder::default().build(|| {
        editable(value)
            .on_submit(move |value| submitted.set(value.to_owned()))
            .autofocus()
    });
    ui.type_text("buy milk\n");
    assert_eq!(submitted.get_untracked(), "buy milk");
    assert_eq!(value.get_untracked(), "buy milk");
}

#[test]
fn multiline_grows_to_row_limit_scrolls_caret_and_supports_submit_with_shift_newline() -> TestResult
{
    let _rt = Runtime::new().enter();
    let value = signal(String::new());
    let submitted = signal(String::new());
    let selection = signal(0..0);
    let mut ui = TestUiBuilder::default().size(300.0, 200.0).build(|| {
        editable(value)
            .multiline()
            .min_rows(2)
            .max_rows(3)
            .submit_on_enter(true)
            .on_submit(move |value| submitted.set(value.to_owned()))
            .selection(selection)
            .text_size(20.0)
            .line_height(1.0)
            .w(200.0)
            .test_id("field")
            .autofocus()
    });
    assert_eq!(ui.bounds_of("field").ok_or("field")?.size.height, 40.0);
    ui.type_text("a");
    ui.press("shift-enter");
    ui.type_text("b");
    ui.press("shift-enter");
    ui.type_text("c");
    assert_eq!(ui.bounds_of("field").ok_or("field")?.size.height, 60.0);
    ui.press("shift-enter");
    ui.type_text("d");
    ui.press("enter");
    assert_eq!(submitted.get(), "a\nb\nc\nd");
    let bounds = ui.bounds_of("field").ok_or("field")?;
    let caret = ui.text_cursor_area().ok_or("caret")?;
    assert!(
        caret.origin.y >= bounds.origin.y && caret.max().y <= bounds.max().y + 0.5,
        "{caret:?} {bounds:?}"
    );
    selection.set(0..0);
    ui.advance(0.0);
    assert!(ui.text_cursor_area().ok_or("caret")?.origin.y < 1.0);
    Ok(())
}

#[test]
fn caret_blinks_without_layout_resets_on_activity_and_stops_after_idle_timeout() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = TestUiBuilder::default().clear(Color::WHITE).build(|| {
        editable(signal(String::new()))
            .caret_color(Color::RED)
            .text_size(20.0)
            .w_full()
            .autofocus()
    });
    let layouts = ui.stats().layouts;
    assert_near(ui.pixel(0, 10)?, RED, "visible initially");
    ui.advance(0.6);
    assert_near(ui.pixel(0, 10)?, WHITE, "hidden half cycle");
    ui.press("left");
    assert_near(ui.pixel(0, 10)?, RED, "navigation resets blink");
    ui.advance(0.6);
    assert_near(ui.pixel(0, 10)?, WHITE, "hidden again");
    ui.advance(10.0);
    assert_near(ui.pixel(0, 10)?, RED, "idle caret stays visible");
    assert_eq!(ui.next_frame(), Wake::Idle);
    assert_eq!(ui.stats().layouts, layouts);
    Ok(())
}

#[test]
fn a_blinking_caret_wakes_at_its_next_flip_instead_of_every_frame() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut ui = TestUiBuilder::default().build(|| editable(signal(String::new())).autofocus());
    ui.press("a");
    ui.advance(0.1);
    let mut wakes = 0;
    loop {
        match ui.next_frame() {
            Wake::Now => ui.advance(0.0),
            Wake::At(at) => {
                assert!(
                    at > ui.time(),
                    "a deadline in the past: {at} at {}",
                    ui.time()
                );
                ui.advance(at - ui.time())
            }
            Wake::Idle => break,
        };
        wakes += 1;
        assert!(wakes < 100, "the caret never settles");
    }
    assert!((18..=22).contains(&wakes), "woke {wakes} times in 10 s");
    Ok(())
}

#[test]
fn a_key_handler_that_stops_a_key_keeps_the_editor_from_handling_it() {
    let _rt = Runtime::new().enter();
    let value = signal("ab".to_owned());
    let intercepted = signal(0);
    let mut ui = TestUiBuilder::default().size(200.0, 40.0).build(move || {
        editable(value)
            .multiline()
            .w(180.0)
            .on_key_down(move |event| {
                if event.key == Key::ArrowUp {
                    intercepted.update(|count| *count += 1);
                    event.stop_propagation();
                }
            })
    });
    ui.click(Point::new(15.0, 10.0));
    assert!(ui.press("up"));
    ui.type_text("c");
    assert_eq!(intercepted.get(), 1);
    assert!(
        value.get().contains('c'),
        "other keys still edit: {}",
        value.get()
    );
}

#[test]
fn pasting_media_goes_to_the_paste_handler_instead_of_the_text() -> TestResult {
    let _rt = Runtime::new().enter();
    let value = signal(String::new());
    let pasted = signal(None);
    let clipboard = MemoryClipboard::new();
    let mut ui = TestUi::new(move || {
        let field = editable(value)
            .test_id("field")
            .w(150.0)
            .on_paste(move |media| pasted.set(Some(media)));
        div().size_full().child(field)
    });
    ui.set_clipboard(clipboard.clone());
    ui.click_on("field")?;
    clipboard.set_text("plain");
    ui.press("cmd-v");
    assert_eq!((value.get().as_str(), pasted.get()), ("plain", None));
    let media = ClipboardMedia::Files(vec!["/tmp/a.png".into()]);
    clipboard.set_media(Some("a.png".to_owned()), media.clone());
    ui.press("cmd-v");
    assert_eq!((value.get().as_str(), pasted.get()), ("plain", Some(media)));
    Ok(())
}

#[test]
fn a_placeholder_wraps_only_within_the_rows_the_editor_has() -> TestResult {
    let _rt = Runtime::new().enter();
    for (rows, wraps) in [(1, false), (3, true)] {
        let value = signal(String::new());
        let mut ui = TestUi::canvas(|| {
            div().size_full().bg(Color::WHITE).child(
                editable(value)
                    .test_id("field")
                    .multiline()
                    .min_rows(rows)
                    .w(80.0)
                    .text_size(16.0)
                    .placeholder("MMMM MMMM MMMM", Color::RED),
            )
        });
        let field = ui.rect_of("field")?;
        let image = ui.render()?;
        let inked = |top: f32, bottom: f32| {
            (top as u32..bottom as u32)
                .any(|y| (0..image.width).any(|x| image.pixel(x, y)[1] < 128))
        };
        let row = field.size.height / rows as f32;
        assert!(inked(0.0, row), "{rows} rows: the first row is painted");
        assert!(
            !inked(field.max().y, image.height as f32),
            "{rows} rows: nothing is painted below the field"
        );
        assert_eq!(wraps, rows > 1 && inked(row, field.max().y), "{rows} rows");
    }
    Ok(())
}

#[test]
fn a_placeholder_paints_only_while_the_editor_is_empty() -> TestResult {
    let _rt = Runtime::new().enter();
    let value = signal(String::new());
    let mut ui = TestUiBuilder::default().clear(Color::WHITE).build(move || {
        let field = editable(value)
            .w(150.0)
            .text_size(20.0)
            .color(Color::BLUE)
            .placeholder("Type here", Color::RED);
        div().size_full().child(field)
    });
    let red = |image: &Image| {
        (0..150).any(|x| (0..30).any(|y| image.pixel(x, y)[0] > 200 && image.pixel(x, y)[2] < 80))
    };
    assert!(red(&ui.render()?), "the placeholder shows while empty");
    value.set("typed".to_owned());
    ui.advance(0.0);
    assert!(!red(&ui.render()?), "typing hides the placeholder");
    Ok(())
}

#[test]
fn an_editor_binding_turns_typing_into_transactions_observers_can_catch_up_on() -> TestResult {
    let _rt = Runtime::new().enter();
    let editor = signal(Editor::new(Document::source(ReplicaId::new(1), "let x")));
    let before = editor.with(|model| model.document().clone());
    let mut ui = bound(editor);
    ui.press("end");
    ui.type_text(" = 1");
    assert_eq!(source(editor), "let x = 1");
    let (patch, ops) = editor.with(|model| {
        let doc = model.document();
        let patch: Patch = doc.edits_since(&before);
        (patch, doc.ops_since(before.version()).len())
    });
    let typed = Edit {
        old: 5..5,
        new: 5..9,
    };
    assert_eq!((patch.edits(), ops), ([typed].as_slice(), 4));
    ui.press("cmd-z");
    assert_eq!(source(editor), "let x", "typing is one undo step");
    ui.press("cmd-shift-z");
    ui.press("backspace");
    assert_eq!(source(editor), "let x = ");
    assert_eq!(ui.editor().ok_or("focused editor")?.text(), "let x = ");
    Ok(())
}

#[test]
fn transactions_from_outside_reach_the_field_and_carry_its_caret() -> TestResult {
    let _rt = Runtime::new().enter();
    let editor = signal(Editor::new(Document::source(ReplicaId::new(1), "let x")));
    let mut ui = bound(editor);
    ui.press("end");
    let view = editor
        .try_update(|model| -> Result<_, EditError> {
            let view = model.attach(Selection::caret(0))?;
            model.edit(view, |tx| tx.replace(0..0, "// "))?;
            Ok(view)
        })
        .ok_or("live editor")??;
    ui.advance(0.0);
    let field = ui.editor().ok_or("focused editor")?;
    assert_eq!((field.text(), field.selection()), ("// let x", (8, 8)));
    ui.type_text("!");
    assert_eq!(source(editor), "// let x!");

    editor.update(|model| {
        let _ = model.edit(view, |tx| {
            tx.history(HistoryMode::Skip);
            tx.replace(0..3, "")
        });
    });
    ui.advance(0.0);
    ui.press("cmd-z");
    assert_eq!(
        source(editor),
        "let x",
        "undo removes the typed text and keeps the skipped edit"
    );
    editor.update(|model| {
        model.undo(view);
    });
    ui.advance(0.0);
    assert_eq!(ui.editor().ok_or("focused editor")?.text(), "let x");
    assert_eq!(source(editor), "let x");
    Ok(())
}

#[test]
fn fields_bound_to_one_editor_stay_in_step_and_share_history() -> TestResult {
    let _rt = Runtime::new().enter();
    let editor = signal(Editor::new(Document::source(ReplicaId::new(1), "")));
    let mut ui = TestUiBuilder::default().build(move || {
        div()
            .size_full()
            .child(editable(editor).w_full().test_id("first"))
            .child(editable(editor).w_full().test_id("second"))
    });
    ui.click_on("first")?;
    ui.type_text("shared");
    assert_eq!(ui.text_of("second").as_deref(), Some("shared"));
    ui.click_on("second")?;
    assert_eq!(ui.editor().ok_or("focused editor")?.selection(), (6, 6));
    ui.press("home");
    ui.type_text("> ");
    assert_eq!(ui.text_of("first").as_deref(), Some("> shared"));
    ui.press("cmd-z");
    ui.press("cmd-z");
    assert_eq!(source(editor), "");
    assert_eq!(ui.text_of("first").as_deref(), Some(""));
    assert_eq!(ui.text_of("second").as_deref(), Some(""));
    Ok(())
}

#[test]
fn a_composition_on_an_editor_binding_commits_as_one_entry_and_cancels_without_one() -> TestResult {
    let _rt = Runtime::new().enter();
    let editor = signal(Editor::new(Document::source(ReplicaId::new(1), "ab")));
    let mut ui = bound(editor);
    let check_view = editor
        .try_update(|model| model.attach(Selection::caret(0)))
        .ok_or("live editor")??;
    ui.press("end");
    for text in ["n", "ni"] {
        ui.ime(ImeEvent::Preedit {
            text: text.into(),
            cursor: None,
        });
    }
    assert_eq!(source(editor), "abni");
    assert_eq!(ui.editor().ok_or("focused editor")?.marked(), Some(2..4));
    ui.ime(ImeEvent::Preedit {
        text: String::new(),
        cursor: None,
    });
    assert_eq!(source(editor), "ab");
    assert!(
        editor
            .try_update(|model| model.undo(check_view))
            .flatten()
            .is_none()
    );
    ui.ime(ImeEvent::Preedit {
        text: "ni".into(),
        cursor: None,
    });
    ui.ime(ImeEvent::Commit("日".into()));
    assert_eq!(source(editor), "ab日");
    ui.press("cmd-z");
    assert_eq!(source(editor), "ab");
    assert!(
        editor
            .try_update(|model| model.undo(check_view))
            .flatten()
            .is_none()
    );
    Ok(())
}

#[test]
fn block_bindings_edit_distinct_blocks_independently_and_share_history() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut schema = Schema::builder();
    let paragraph = schema.kind(KindSpec::new("paragraph", TextModel::Text));
    let schema = schema.build()?;
    let doc = Document::new(
        ReplicaId::new(1),
        schema,
        [
            Node::new(paragraph).text("alpha"),
            Node::new(paragraph).text("beta"),
        ],
    )?;
    let block_a = doc.blocks().next().ok_or("first block")?.id();
    let block_b = doc.blocks().nth(1).ok_or("second block")?.id();

    let editor = signal(Editor::new(doc));
    let mut ui = TestUiBuilder::default().build(move || {
        div()
            .size_full()
            .child(editable((editor, block_a)).w_full().test_id("first"))
            .child(editable((editor, block_b)).w_full().test_id("second"))
    });

    assert_eq!(ui.text_of("first").as_deref(), Some("alpha"));
    assert_eq!(ui.text_of("second").as_deref(), Some("beta"));

    ui.click_on("first")?;
    ui.press("end");
    ui.type_text("!");
    assert_eq!(ui.text_of("first").as_deref(), Some("alpha!"));
    assert_eq!(ui.text_of("second").as_deref(), Some("beta"));

    ui.click_on("second")?;
    ui.press("end");
    ui.type_text("?");
    assert_eq!(ui.text_of("first").as_deref(), Some("alpha!"));
    assert_eq!(ui.text_of("second").as_deref(), Some("beta?"));

    ui.press("cmd-z");
    assert_eq!(ui.text_of("first").as_deref(), Some("alpha!"));
    assert_eq!(ui.text_of("second").as_deref(), Some("beta"));

    ui.press("cmd-z");
    assert_eq!(ui.text_of("first").as_deref(), Some("alpha"));
    assert_eq!(ui.text_of("second").as_deref(), Some("beta"));

    ui.press("cmd-shift-z");
    assert_eq!(ui.text_of("first").as_deref(), Some("alpha!"));
    assert_eq!(ui.text_of("second").as_deref(), Some("beta"));
    Ok(())
}

#[test]
fn a_peers_caret_and_selection_paint_in_its_color_without_focus() -> TestResult {
    let _rt = Runtime::new().enter();
    let editor = signal(Editor::new(Document::source(ReplicaId::new(1), "MM      ")));
    let mut ui = TestUiBuilder::default().clear(Color::WHITE).build(move || {
        div()
            .size_full()
            .p(10.0)
            .child(editable(editor).w(200.0).text_size(20.0).test_id("field"))
    });
    let field = ui.rect_of("field")?;
    assert!(!ui.render()?.any(field, is_red), "no peers yet");

    editor.try_update(|model| -> Result<(), EditError> {
        let doc = model.document();
        let selection = Selection::range(doc.anchor_after(2), doc.anchor_before(8));
        let red = Attrs::new().with("color", 0xff_00_00_i64);
        model.set_peer_presence(
            ReplicaId::new(2),
            Some(PeerPresence::new(selection).with_metadata(red)),
        );
        Ok(())
    });
    ui.advance(0.0);
    let img = ui.render()?;
    assert!(img.any(field, is_red), "the peer's caret");
    assert!(img.any(field, is_tinted_red), "the peer's selection");

    editor.update(|model| model.set_peer_presence(ReplicaId::new(2), None));
    ui.advance(0.0);
    assert!(!ui.render()?.any(field, is_red), "the peer left");
    Ok(())
}

#[test]
fn marks_on_a_bound_block_style_its_text_through_the_mark_style() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut schema = Schema::builder();
    let paragraph = schema.kind(KindSpec::new("paragraph", TextModel::Text));
    let bold = schema.mark(MarkSpec::new("bold"));
    let doc = Document::new(
        ReplicaId::new(1),
        schema.build()?,
        [Node::new(paragraph).text("MMMM")],
    )?;
    let block = doc.blocks().next().ok_or("block")?.id();
    let editor = signal(Editor::new(doc));
    let mut ui = TestUiBuilder::default().clear(Color::WHITE).build(move || {
        let field = editable((editor, block))
            .w(200.0)
            .text_size(20.0)
            .color(Color::BLACK)
            .mark_style(|spec, _| {
                (spec.name() == "bold").then(|| SpanStyle {
                    color: Some(Color::RED),
                    ..SpanStyle::default()
                })
            })
            .test_id("field");
        div().size_full().p(10.0).child(field)
    });
    let field = ui.rect_of("field")?;
    assert!(!ui.render()?.any(field, is_red));

    editor.try_update(|model| -> Result<(), EditError> {
        let view = model.attach(Selection::caret(0))?;
        model.edit(view, |tx| tx.add_mark(0..2, Mark::new(bold)))?;
        Ok(())
    });
    ui.advance(0.0);
    assert!(ui.render()?.any(field, is_red), "the bold run is red");
    Ok(())
}

#[test]
fn fields_sharing_a_view_leave_its_selection_with_the_field_being_edited() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut schema = Schema::builder();
    let paragraph = schema.kind(KindSpec::new("paragraph", TextModel::Text));
    let doc = Document::new(
        ReplicaId::new(1),
        schema.build()?,
        [
            Node::new(paragraph).text("alpha"),
            Node::new(paragraph).text("beta"),
        ],
    )?;
    let block_a = doc.blocks().next().ok_or("first block")?.id();
    let block_b = doc.blocks().nth(1).ok_or("second block")?.id();
    let mut model = Editor::new(doc);
    let shared = model.attach(Selection::caret(0))?;
    let outside = model.attach(Selection::caret(0))?;
    let editor = signal(model);
    let mut ui = TestUiBuilder::default().build(move || {
        div()
            .size_full()
            .child(
                editable((editor, block_a, shared))
                    .w_full()
                    .test_id("first"),
            )
            .child(
                editable((editor, block_b, shared))
                    .w_full()
                    .test_id("second"),
            )
    });

    ui.click_on("second")?;
    ui.press("end");
    editor.update(|model| {
        let _ = model.edit(outside, |tx| tx.replace(0..0, ">"));
    });
    ui.advance(0.0);
    let caret = editor.with(|model| model.selection(shared).map(|s| s.primary().head))?;
    assert_eq!(caret, ">alpha\nbeta".len());
    ui.type_text("?");
    assert_eq!(ui.text_of("first").as_deref(), Some(">alpha"));
    assert_eq!(ui.text_of("second").as_deref(), Some("beta?"));
    Ok(())
}

#[test]
fn the_end_of_a_wrapped_line_holds_the_caret_on_that_line() -> TestResult {
    let _rt = Runtime::new().enter();
    let value = signal("aaaa bbbb cccc dddd".to_owned());
    let mut ui = TestUi::new(move || editable(value).multiline().w(60.0).text_size(16.0));
    assert!(ui.focus_next(false));
    ui.press("cmd-up");
    ui.press("end");
    let (end, caret) = (
        ui.editor().ok_or("editor")?.selection(),
        ui.text_cursor_area(),
    );
    assert!(end.1 > 0 && end.1 < value.get().len(), "{end:?}");
    ui.press("end");
    assert_eq!(ui.editor().ok_or("editor")?.selection(), end);
    assert_eq!(ui.text_cursor_area(), caret);
    assert_eq!(caret.map(|caret| caret.origin.y), Some(0.0));
    Ok(())
}

#[test]
fn dragging_across_blocks_selects_paints_copies_cuts_replaces_and_undoes() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["alpha", "", "gamma"])?;
    let mut ui = doc.build();
    let clipboard = MemoryClipboard::new();
    ui.set_clipboard(clipboard.clone());

    let (first, last) = (ui.rect_of("block-0")?, ui.rect_of("block-2")?);
    let start = Point::new(first.origin.x + 12.0, first.center().y);
    let end = Point::new(last.origin.x + 30.0, last.center().y);
    ui.drag(start, end);
    let (anchor, head) = doc.selection()?;
    assert!(anchor < "alpha".len());
    assert!(head > "alpha\n\n".len() && head < "alpha\n\ngamma".len());

    let img = ui.render()?;
    for block in ["block-0", "block-1", "block-2"] {
        assert!(img.any(ui.rect_of(block)?, is_tinted_red), "{block}");
    }

    ui.press("cmd-c");
    let selected = source(doc.editor)[anchor..head].to_owned();
    assert_eq!(clipboard.text(), Some(selected.clone()));
    ui.type_text("!");
    assert!(!source(doc.editor).contains('\n'));
    ui.press("cmd-z");
    assert_eq!(source(doc.editor), "alpha\n\ngamma");

    ui.drag(end, start);
    assert_eq!(doc.selection()?, (head, anchor));
    clipboard.set_text("");
    ui.press("cmd-x");
    assert_eq!(clipboard.text(), Some(selected));
    assert!(!source(doc.editor).contains('\n'));
    Ok(())
}

#[test]
fn a_document_that_submits_on_enter_still_splits_blocks_on_shift_enter() -> TestResult {
    let _rt = Runtime::new().enter();
    let submitted = Rc::new(RefCell::new(Vec::new()));
    let record = submitted.clone();
    let doc = BlockDoc::new(&["hello", "world"])?;
    let mut ui = doc.build_submitting(Some(Rc::new(move |text: &str| {
        record.borrow_mut().push(text.to_owned());
    })));
    ui.click_on("block-1")?;
    ui.press("end");
    ui.press("enter");
    assert_eq!(*submitted.borrow(), ["hello\nworld"]);
    assert_eq!(source(doc.editor), "hello\nworld");

    ui.press("shift-enter");
    ui.type_text("!");
    assert_eq!(source(doc.editor), "hello\nworld\n!");
    assert_eq!(submitted.borrow().len(), 1);
    Ok(())
}

#[test]
fn copying_and_pasting_within_a_document_keeps_the_marks() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["bold plain"])?;
    let bold = doc.bold;
    let doc = doc.marked(0..4, bold)?;
    let mut ui = doc.build();
    ui.set_clipboard(MemoryClipboard::new());
    ui.click_on("block-0")?;
    ui.press("cmd-a");
    ui.press("cmd-c");
    ui.press("end");
    ui.press("cmd-v");
    assert_eq!(source(doc.editor), "bold plainbold plain");
    assert_eq!(doc.marks(bold), [0..4, 10..14]);

    let outside = MemoryClipboard::new();
    ui.set_clipboard(outside.clone());
    outside.set_text("bold");
    ui.press("cmd-v");
    assert_eq!(source(doc.editor), "bold plainbold plainbold");
    assert_eq!(doc.marks(bold), [0..4, 10..14]);
    Ok(())
}

#[test]
fn an_atom_shows_its_replacement_as_one_unit_and_copies_as_that_text() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["hi  there"])?.with_atom(3, "@Maya Okafor")?;
    let mut ui = doc.build();
    let clipboard = MemoryClipboard::new();
    ui.set_clipboard(clipboard.clone());
    let atom = ui.text_bounds("\u{FFFC}").ok_or("the atom is laid out")?;
    let word = ui.text_bounds("there").ok_or("the word is laid out")?;
    assert!(
        atom.size.width > word.size.width,
        "{atom:?} shows its label"
    );

    ui.click_on("block-0")?;
    ui.press("cmd-a");
    ui.press("cmd-c");
    assert_eq!(clipboard.text().as_deref(), Some("hi @Maya Okafor there"));
    ui.press("end");
    ui.press("left left left left left left backspace");
    assert_eq!(source(doc.editor), "hi  there");
    Ok(())
}

#[test]
fn keyboard_navigation_and_selection_cross_block_boundaries() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["alpha", "beta", "gamma"])?;
    let mut ui = doc.build();
    ui.click_on("block-0")?;
    let id = ui.editor().ok_or("focused editor")?.id();
    ui.press("end");
    ui.press("right");
    assert_eq!(doc.selection()?, (6, 6));
    ui.press("shift-right");
    ui.press("shift-right");
    assert_eq!(doc.selection()?, (6, 8));
    for _ in 0..3 {
        ui.press("shift-left");
    }
    assert_eq!(doc.selection()?, (6, 5));
    ui.press("left");
    assert_eq!(doc.selection()?, (5, 5));

    let second = "alpha\n".len()..="alpha\nbeta".len();
    ui.press("down");
    let (_, down) = doc.selection()?;
    assert!(second.contains(&down));
    ui.press("shift-down");
    let (anchor, head) = doc.selection()?;
    assert!(anchor == down && head >= "alpha\nbeta\n".len());
    ui.press("up");
    assert!(second.contains(&doc.selection()?.1));

    ui.press("cmd-a");
    assert_eq!(doc.selection()?, (0, "alpha\nbeta\ngamma".len()));
    assert_eq!(ui.editor().ok_or("focused editor")?.id(), id);
    Ok(())
}

#[test]
fn the_vertical_goal_lives_on_the_views_selection_across_short_lines() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["alpha beta", "x", "alpha beta"])?;
    let mut ui = doc.build();
    ui.click_on("block-0")?;
    ui.press("end");
    ui.press("down");
    assert_eq!(doc.selection()?, (12, 12));
    assert!(doc.goal()?.horizontal_position().is_some());
    ui.press("down");
    assert_eq!(doc.selection()?, (23, 23));
    ui.press("left");
    assert_eq!(doc.goal()?, SelectionGoal::None);
    Ok(())
}

#[test]
fn enter_splits_and_backspace_or_delete_joins_blocks_without_losing_focus() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["alpha", "beta"])?;
    let mut ui = doc.build();
    ui.click_on("block-0")?;
    let id = ui.editor().ok_or("focused editor")?.id();
    ui.press("end");
    ui.press("enter");
    assert_eq!(source(doc.editor), "alpha\n\nbeta");
    assert_eq!(doc.selection()?, (6, 6));
    assert_eq!(ui.editor().ok_or("focused editor")?.id(), id);
    ui.type_text("mid");
    assert_eq!(source(doc.editor), "alpha\nmid\nbeta");

    ui.press("home");
    ui.press("backspace");
    assert_eq!(source(doc.editor), "alphamid\nbeta");
    assert_eq!(doc.selection()?, (5, 5));
    ui.press("end");
    ui.press("delete");
    assert_eq!(source(doc.editor), "alphamidbeta");
    assert_eq!(doc.selection()?, (8, 8));
    Ok(())
}

#[test]
fn clicks_in_gaps_shift_clicks_and_word_drags_select_across_blocks() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["one two", "three four"])?;
    let mut ui = doc.build();
    let (first, second) = (ui.rect_of("block-0")?, ui.rect_of("block-1")?);
    let gap = f32::midpoint(first.max().y, second.origin.y);
    ui.click(Point::new(first.origin.x + 8.0, gap));
    assert!(ui.has_focus());

    let from = Point::new(first.origin.x + 6.0, first.center().y);
    let to = Point::new(second.origin.x + 60.0, second.center().y);
    ui.click(from);
    let (anchor, _) = doc.selection()?;
    ui.set_modifiers(Modifiers {
        shift: true,
        ..Modifiers::NONE
    });
    ui.click(to);
    ui.set_modifiers(Modifiers::NONE);
    let (kept, head) = doc.selection()?;
    assert!(kept == anchor && head > "one two\n".len());

    ui.advance(1.0);
    ui.click(from);
    ui.pointer_down(PointerButton::Primary);
    ui.pointer_moved(to);
    ui.pointer_up(PointerButton::Primary);
    let (anchor, head) = doc.selection()?;
    assert!(anchor == 0 && head >= "one two\nthree".len());
    Ok(())
}

#[test]
fn an_interactive_child_of_a_document_keeps_its_clicks() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["task"])?;
    let (clicks, clicked) = counter();
    let mut ui = TestUiBuilder::default().build(move || {
        editable_document((doc.editor, doc.view))
            .size_full()
            .blocks(move |id| {
                let clicked = clicked.clone();
                let button = div().w(20.0).h(20.0).test_id("button");
                div()
                    .flex()
                    .child(button.on_click(move |_| clicked()))
                    .child(editable(id).flex_1())
            })
    });
    ui.click_on("button")?;
    assert_eq!(clicks.get(), 1);
    Ok(())
}

#[test]
fn a_cancelled_composition_over_a_cross_block_selection_restores_it() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["alpha", "beta"])?;
    let mut ui = doc.build();
    ui.click_on("block-0")?;
    ui.press("cmd-a");
    ui.ime(ImeEvent::Preedit {
        text: "ni".into(),
        cursor: Some((2, 2)),
    });
    assert_eq!(source(doc.editor), "ni");
    ui.ime(ImeEvent::Preedit {
        text: String::new(),
        cursor: None,
    });
    assert_eq!(source(doc.editor), "alpha\nbeta");
    assert_eq!(doc.selection()?, (0, "alpha\nbeta".len()));
    Ok(())
}

#[test]
fn dragging_past_a_scrolled_document_autoscrolls_and_extends_the_selection() -> TestResult {
    let _rt = Runtime::new().enter();
    let lines: Vec<String> = (0..20).map(|line| format!("line {line:02}")).collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let doc = BlockDoc::new(&lines)?.size(240.0, 100.0);
    let mut ui = doc.build();
    let first = ui.rect_of("block-0")?;
    let start = Point::new(first.origin.x + 6.0, first.center().y);
    ui.pointer_moved(start);
    ui.pointer_down(PointerButton::Primary);
    ui.pointer_moved(Point::new(start.x, 140.0));
    for _ in 0..10 {
        ui.advance(0.05);
    }
    ui.pointer_up(PointerButton::Primary);
    let (anchor, head) = doc.selection()?;
    assert!(anchor < "line 00".len());
    assert!(head > "line 00\n".len() * 4, "{head}");
    Ok(())
}

#[test]
fn a_no_wrap_document_line_reveals_its_caret_by_scrolling_the_container() -> TestResult {
    let _rt = Runtime::new().enter();
    let long = "word ".repeat(80);
    let doc = BlockDoc::new(&["short", long.trim_end()])?
        .size(240.0, 100.0)
        .no_wrap();
    let mut ui = doc.build();
    let line = ui.rect_of("block-1")?;
    assert!(
        line.size.width > 1000.0,
        "the line keeps its own width: {line:?}"
    );
    ui.click(Point::new(line.origin.x + 4.0, line.center().y));
    ui.press("end");
    let caret = ui.text_cursor_area().ok_or("caret")?;
    assert!((200.0..240.0).contains(&caret.origin.x), "{caret:?}");
    let scrolled = ui.rect_of("block-1")?;
    assert!(scrolled.origin.x < line.origin.x - 800.0, "{scrolled:?}");
    assert_eq!(ui.rect_of("block-0")?.origin.x, scrolled.origin.x);
    ui.press("home");
    let home = ui.text_cursor_area().ok_or("caret")?;
    assert!((0.0..20.0).contains(&home.origin.x), "{home:?}");
    Ok(())
}

#[test]
fn an_empty_preedit_outside_a_composition_leaves_the_container_where_it_was_scrolled() -> TestResult
{
    let _rt = Runtime::new().enter();
    let lines: Vec<String> = (0..30).map(|line| format!("line {line:02}")).collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let doc = BlockDoc::new(&lines)?;
    let editor = doc.editor;
    let mut ui = doc.build();
    ui.click_on("block-0")?;
    let text = source(editor);
    ui.scroll(Point::new(0.0, -400.0));
    ui.advance(0.0);
    let scrolled = ui.rect_of("block-0")?;
    assert!(scrolled.origin.y < -300.0, "{scrolled:?}");

    ui.ime(ImeEvent::Preedit {
        text: String::new(),
        cursor: None,
    });
    ui.advance(0.0);

    assert_eq!(ui.rect_of("block-0")?, scrolled);
    assert_eq!(source(editor), text);
    Ok(())
}

#[test]
fn a_leaf_bound_to_a_block_signal_rebinds_in_place_when_it_changes() -> TestResult {
    let _rt = Runtime::new().enter();
    let doc = BlockDoc::new(&["alpha", "beta"])?;
    let ids = doc.editor.with_untracked(|model| {
        let blocks = model.document().blocks();
        blocks.map(|block| block.id()).collect::<Vec<_>>()
    });
    let which = signal(ids[0]);
    let mut ui = TestUiBuilder::default().build(move || {
        let leaf = editable(which).w_full().test_id("leaf");
        editable_document((doc.editor, doc.view))
            .size_full()
            .child(leaf)
    });
    assert_eq!(ui.text_of("leaf").as_deref(), Some("alpha"));
    let before = ui.stats();
    which.set(ids[1]);
    ui.advance(0.0);
    assert_eq!(ui.text_of("leaf").as_deref(), Some("beta"));
    assert_eq!((ui.stats() - before).elements_created, 0);
    ui.click_on("leaf")?;
    ui.press("end");
    ui.type_text("!");
    assert_eq!(source(doc.editor), "alpha\nbeta!");
    Ok(())
}

#[test]
fn page_keys_move_a_document_caret_a_viewport_at_a_time_onto_unmounted_lines() -> TestResult {
    let _rt = Runtime::new().enter();
    let lines: Vec<String> = (0..200).map(|line| format!("line {line:03}")).collect();
    let mut model = Editor::new(Document::source(ReplicaId::new(1), &lines.join("\n")));
    let view = model.attach(Selection::caret(0))?;
    let editor = signal(model);
    let mut ui = TestUiBuilder::default().size(240.0, 100.0).build(move || {
        let caret = move || {
            editor.with(|model| {
                let head = model.selection(view).ok()?.primary().head;
                Some(model.document().offset_to_point(head).line)
            })
        };
        let row = move |index: usize| {
            let block = editor
                .with_untracked(|model| model.document().block_at(index).map(|block| block.id()));
            let leaf = block.map(|block| {
                editable(block)
                    .no_wrap()
                    .text_size(16.0)
                    .test_id(format!("line-{index}"))
            });
            div().h(40.0).child(leaf)
        };
        let list = virtual_list(|| 200, 40.0, row)
            .overscan(1)
            .pinned(move || caret().into_iter().collect())
            .size_full();
        editable_document((editor, view)).size_full().child(list)
    });
    let primary = move || editor.with_untracked(|model| model.selection(view).map(|s| s.primary()));
    let stride = "line 000\n".len();
    ui.click_on("line-0")?;
    ui.press("end");
    assert!(ui.rect_of("line-4").is_err(), "beyond the mounted rows");
    ui.press("pagedown");
    ui.advance(0.0);
    let head = primary()?.head;
    let line = head / stride;
    assert!(line >= 4, "{line}");
    assert_eq!(head % stride, "line 000".len(), "keeps the goal column");
    let caret = ui.text_cursor_area().ok_or("caret")?;
    let row = ui.rect_of(&format!("line-{line}"))?;
    assert!(row.contains(caret.center()), "{row:?} {caret:?}");
    assert!(caret.origin.y >= 0.0 && caret.max().y <= 100.0, "{caret:?}");
    assert!(ui.rect_of("line-0").is_err(), "the scroller moved on");
    ui.press("shift-pagedown");
    ui.advance(0.0);
    let range = primary()?;
    assert!(range.anchor == head && range.head > head, "{range:?}");
    for _ in 0..3 {
        ui.press("pageup");
        ui.advance(0.0);
    }
    let range = primary()?;
    assert_eq!(range.anchor, range.head);
    assert!(range.head < stride, "back on the first line");
    assert_eq!(ui.rect_of("line-0")?.origin.y, 0.0, "back at the start");
    Ok(())
}

type Submit = Rc<dyn Fn(&str)>;

#[derive(Clone, Copy)]
struct BlockDoc {
    editor: Signal<Editor>,
    view: ViewId,
    bold: MarkId,
    mention: AtomKindId,
    size: (f32, f32),
    no_wrap: bool,
}

impl BlockDoc {
    fn new(lines: &[&str]) -> Result<Self, Box<dyn Error>> {
        let mut schema = Schema::builder();
        let bold = schema.mark(MarkSpec::new("bold"));
        let mention =
            schema.atom(AtomSpec::new("mention").attr(AttrSpec::new("label", AttrKind::Text)));
        let paragraph = schema.kind(KindSpec::new("paragraph", TextModel::Text));
        let nodes = lines.iter().map(|line| Node::new(paragraph).text(*line));
        let doc = Document::new(ReplicaId::new(1), schema.build()?, nodes)?;
        let mut model = Editor::new(doc);
        let view = model.attach(Selection::caret(0))?;
        Ok(BlockDoc {
            editor: signal(model),
            view,
            bold,
            mention,
            size: (320.0, 200.0),
            no_wrap: false,
        })
    }

    fn marked(self, range: Range<usize>, mark: MarkId) -> Result<Self, EditError> {
        self.editor
            .try_update(|model| model.edit(self.view, |tx| tx.add_mark(range, Mark::new(mark))))
            .ok_or(EditError::UnknownView)??;
        Ok(self)
    }

    fn with_atom(self, at: usize, label: &str) -> Result<Self, EditError> {
        let atom = Atom::new(self.mention).with_attrs(Attrs::new().with("label", label));
        self.editor
            .try_update(|model| model.edit(self.view, |tx| tx.insert_atom(at, atom).map(|_| ())))
            .ok_or(EditError::UnknownView)??;
        Ok(self)
    }

    fn marks(self, mark: MarkId) -> Vec<Range<usize>> {
        self.editor.with_untracked(|model| {
            let doc = model.document();
            doc.marks(0..doc.text().len_bytes())
                .into_iter()
                .filter(|ranged| ranged.value.kind == mark)
                .map(|ranged| ranged.range)
                .collect()
        })
    }

    fn no_wrap(mut self) -> Self {
        self.no_wrap = true;
        self
    }

    fn size(mut self, width: f32, height: f32) -> Self {
        self.size = (width, height);
        self
    }

    fn build(self) -> TestUi {
        self.build_submitting(None)
    }

    fn build_submitting(self, on_submit: Option<Submit>) -> TestUi {
        let BlockDoc {
            editor,
            view,
            size,
            no_wrap,
            ..
        } = self;
        let ui = TestUiBuilder::default().size(size.0, size.1);
        ui.clear(Color::WHITE).build(move || {
            let document = editable_document((editor, view))
                .w_full()
                .flex()
                .col()
                .when(no_wrap, Styled::items_start)
                .gap(10.0)
                .p(10.0)
                .selection_color(Color::RED.with_alpha(0.35))
                .atom_style(|_, attrs| {
                    let label = attrs.get("label").and_then(|label| label.as_text());
                    Some(SpanStyle {
                        replacement: label.map(Into::into),
                        ..SpanStyle::default()
                    })
                })
                .submit_on_enter(on_submit.is_some())
                .when_some(on_submit, |document, submit| {
                    document.on_submit(move |text| submit(text))
                })
                .blocks(move |id| {
                    let index = editor.with_untracked(|model| {
                        let block = model.document().block(id);
                        block.map_or(0, |block| block.index())
                    });
                    let field = editable(id).text_size(16.0);
                    let field = field.when(no_wrap, Editable::no_wrap);
                    let field = field.when(!no_wrap, Styled::w_full);
                    field.color(Color::BLACK).test_id(format!("block-{index}"))
                });
            scroll().size_full().child(document)
        })
    }

    fn selection(self) -> Result<(usize, usize), EditError> {
        self.editor.with(|model| {
            let range = model.selection(self.view)?.primary();
            Ok((range.anchor, range.head))
        })
    }

    fn goal(self) -> Result<SelectionGoal, EditError> {
        self.editor
            .with(|model| Ok(model.selection(self.view)?.primary().goal))
    }
}

fn bound(editor: Signal<Editor>) -> TestUi {
    TestUiBuilder::default().build(move || {
        div()
            .size_full()
            .p(10.0)
            .child(editable(editor).w_full().autofocus())
    })
}

fn source(editor: Signal<Editor>) -> String {
    editor.with_untracked(|model| model.document().text().to_string())
}

fn field(value: Signal<String>) -> TestUi {
    TestUiBuilder::default()
        .build(move || div().size_full().p(10.0).child(editable(value).w_full()))
}

fn is_red(pixel: [u8; 4]) -> bool {
    pixel == RED
}

fn is_tinted_red(pixel: [u8; 4]) -> bool {
    pixel[0] == 255 && (120..240).contains(&pixel[1]) && pixel[1] == pixel[2]
}
