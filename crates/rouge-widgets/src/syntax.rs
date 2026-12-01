use rouge_core::editor::{Document, Editor, Patch};
use rouge_core::{Color, SpanStyle, Underline, WrapIndent};
use rouge_reactive::{ReadSignal, Signal, effect, signal};
use rouge_syntax::{
    DocumentHighlights, HighlightLine, MAX_SOURCE_BYTES, SyntaxStream, SyntaxTheme,
};
use std::ops::Range;
use std::sync::Arc;

pub const CODE_WRAP: WrapIndent = WrapIndent::Leading { extra_columns: 2 };

#[must_use]
pub fn document_highlights(
    editor: Signal<Editor>,
    language: &str,
) -> ReadSignal<Arc<DocumentHighlights>> {
    let language = language.to_owned();
    let highlights = signal(Arc::<DocumentHighlights>::default());
    let mut stream = SyntaxStream::new(&language);
    let mut synced: Option<Document> = None;
    effect(move || {
        if !editor.is_alive() {
            return;
        }
        let next = editor.with(|model| model.document().clone());
        if synced
            .as_ref()
            .is_some_and(|before| before.same_snapshot(&next))
        {
            return;
        }
        let updated = match &synced {
            _ if next.text().len_bytes() > MAX_SOURCE_BYTES => None,
            None => stream.append(&next.text().to_string()).ok(),
            Some(before) => {
                let patch: Patch = next.edits_since(before);
                let edits = patch.edits().iter().map(|edit| {
                    let text: String = next.text_for_range(edit.new.clone()).collect();
                    (edit.old.clone(), text)
                });
                stream.edit(edits).ok()
            }
        };
        if let Some(update) = updated {
            highlights.set(update.highlights);
            synced = Some(next);
        } else {
            (stream, synced) = (SyntaxStream::new(&language), None);
            highlights.set(Arc::default());
        }
    });
    highlights.read_only()
}

#[must_use]
pub fn syntax_spans(
    spans: HighlightLine<'_>,
    theme: &SyntaxTheme,
) -> Vec<(Range<usize>, SpanStyle)> {
    let mut styled = Vec::with_capacity(spans.len());
    for span in spans.iter() {
        let Some(style) = theme.highlight(span.highlight) else {
            continue;
        };
        let foreground = Color::from(style.foreground);
        styled.push((
            span.range,
            SpanStyle {
                color: Some(foreground),
                weight: style.font_style.bold.then_some(700.0),
                italic: style.font_style.italic.then_some(true),
                underline: style.font_style.underline.then_some(Underline {
                    color: foreground,
                    thickness: 1.0,
                }),
                ..SpanStyle::default()
            },
        ));
    }
    styled
}
