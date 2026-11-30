#![cfg(feature = "syntax")]

use rouge_core::editor::{Document, EditError, Editor, ReplicaId, Selection, Transaction, ViewId};
use rouge_reactive::{ReadSignal, Runtime, Signal, signal};
use rouge_syntax::{DocumentHighlights, HighlightSpan, analyze};
use rouge_widgets::document_highlights;
use std::error::Error;
use std::sync::Arc;

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn highlights_equal_a_fresh_analysis_after_every_kind_of_change() -> TestResult {
    let _rt = Runtime::new().enter();
    let base = Document::source(ReplicaId::new(1), "fn a() {}\nfn b() {}\nfn c() {}\n");
    let mut remote = Editor::new(base.fork(ReplicaId::new(2)));
    let view = remote.attach(Selection::caret(0))?;
    remote.edit(view, |tx| {
        tx.replace(30..30, "// end\n")?;
        tx.replace(10..10, "pub ")?;
        tx.replace(0..0, "use std::fmt;\n")
    })?;
    let file = File::from(base)?;
    file.assert_fresh()?;
    let batch = remote.document().ops_since(file.document().version());
    file.editor.update(|model| {
        model.apply_remote(batch);
    });
    assert_eq!(file.text(), remote.document().text().to_string());
    file.assert_fresh()?;

    file.edit(|tx| tx.replace(22..22, " let x = 1; "))?;
    file.assert_fresh()?;
    let edited = file.text();
    file.editor.update(|model| {
        model.undo(file.view);
    });
    assert_ne!(file.text(), edited, "undone");
    file.assert_fresh()?;
    file.editor.update(|model| {
        model.redo(file.view);
    });
    assert_eq!(file.text(), edited, "redone");
    file.assert_fresh()?;

    file.edit(|tx| tx.replace(14..14, "/* "))?;
    file.assert_fresh()?;
    file.edit(|tx| tx.replace(14..17, ""))?;
    file.assert_fresh()?;
    file.edit(|tx| tx.set_text("struct Point { x: f32 }\n\nfn main() {}\n"))?;
    file.assert_fresh()?;

    let before = file.highlights.get_untracked();
    file.editor.update(Editor::seal_history);
    assert!(Arc::ptr_eq(&before, &file.highlights.get_untracked()));
    Ok(())
}

#[test]
fn an_unknown_language_stays_plain() -> TestResult {
    let _rt = Runtime::new().enter();
    let mut model = Editor::new(Document::source(ReplicaId::new(1), "plain words\n"));
    let view = model.attach(Selection::caret(0))?;
    let editor = signal(model);
    let highlights = document_highlights(editor, "no-such-language");
    editor
        .try_update(|model| model.edit(view, |tx| tx.replace(0..0, "more ")))
        .ok_or("editor disposed")??;
    let highlights = highlights.get_untracked();
    assert!(highlights.lines().all(|line| line.is_empty()));
    Ok(())
}

struct File {
    editor: Signal<Editor>,
    view: ViewId,
    highlights: ReadSignal<Arc<DocumentHighlights>>,
}

impl File {
    fn from(document: Document) -> Result<Self, EditError> {
        let mut model = Editor::new(document);
        let view = model.attach(Selection::caret(0))?;
        let editor = signal(model);
        let highlights = document_highlights(editor, "rust");
        Ok(Self {
            editor,
            view,
            highlights,
        })
    }

    fn edit(
        &self,
        f: impl FnOnce(&mut Transaction) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        let view = self.view;
        self.editor
            .try_update(|model| model.edit(view, f))
            .ok_or(EditError::UnknownView)??;
        Ok(())
    }

    fn document(&self) -> Document {
        self.editor.with_untracked(|model| model.document().clone())
    }

    fn text(&self) -> String {
        self.document().text().to_string()
    }

    fn assert_fresh(&self) -> TestResult {
        let fresh = analyze("rust", &self.text()).highlights;
        let actual = self.highlights.get_untracked();
        assert_eq!(spans(&actual), spans(&fresh), "{:?}", self.text());
        Ok(())
    }
}

fn spans(highlights: &DocumentHighlights) -> Vec<Vec<HighlightSpan>> {
    highlights
        .lines()
        .map(|line| line.iter().collect())
        .collect()
}
