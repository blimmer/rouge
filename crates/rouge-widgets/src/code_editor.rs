use crate::syntax::syntax_spans;
use crate::tokens::{HAIRLINE, Space, UNIT};
use crate::typography::{CODE, UiStyles};
use crate::util::{Name, TestId, chrome, field_name, labelled};
use rouge_core::editor::{BlockId, Editor, Selection, ViewId};
use rouge_core::{
    Apply, BuildCx, DelegateStyle, Div, EditableDocument, IntoProp, Key, KeyEvent, Modifiers, Prop,
    Role, ScrollLinked, StyleDelta, Styled, Theme, View, VirtualListHandle, component, div,
    editable, editable_document, text, virtual_list, virtual_list_handle,
};
use rouge_reactive::{Memo, Selector, Signal, memo, selector};
use rouge_syntax::{DocumentHighlights, SyntaxTheme};
use std::rc::Rc;
use std::sync::Arc;

type Highlights = Rc<Prop<Arc<DocumentHighlights>>>;

pub struct CodeEditor {
    editor: Signal<Editor>,
    view: ViewId,
    highlights: Option<Highlights>,
    syntax: Prop<SyntaxTheme>,
    line_numbers: bool,
    tab_size: u8,
    handle: Option<VirtualListHandle>,
    name: Name,
    test_id: Option<String>,
    style: StyleDelta,
}

#[component]
pub fn code_editor(binding: (Signal<Editor>, ViewId)) -> CodeEditor {
    CodeEditor {
        editor: binding.0,
        view: binding.1,
        highlights: None,
        syntax: Prop::Static(SyntaxTheme::default()),
        line_numbers: true,
        tab_size: TAB_SIZE,
        handle: None,
        name: None,
        test_id: None,
        style: StyleDelta::default(),
    }
}

impl CodeEditor {
    pub fn highlights<T>(mut self, highlights: impl IntoProp<Arc<DocumentHighlights>, T>) -> Self {
        self.highlights = Some(Rc::new(highlights.into_prop()));
        self
    }

    pub fn syntax<T>(mut self, syntax: impl IntoProp<SyntaxTheme, T>) -> Self {
        self.syntax = syntax.into_prop();
        self
    }

    pub fn line_numbers(mut self, shown: bool) -> Self {
        self.line_numbers = shown;
        self
    }

    pub fn tab_size(mut self, columns: u8) -> Self {
        self.tab_size = columns.max(1);
        self
    }

    pub fn handle(mut self, handle: VirtualListHandle) -> Self {
        self.handle = Some(handle);
        self
    }
}

chrome!(CodeEditor);
labelled!(CodeEditor);

#[derive(Clone)]
struct Lines {
    editor: Signal<Editor>,
    highlights: Option<Highlights>,
    syntax: Memo<SyntaxTheme>,
    current: Selector<Option<usize>>,
    gutter: Option<Memo<f32>>,
    handle: VirtualListHandle,
    tab_size: u8,
    test_id: Option<String>,
}

impl View for CodeEditor {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (editor, view, tab_size) = (self.editor, self.view, self.tab_size);
        let count = memo(move || editor.with(|model| model.document().block_count()));
        let caret = memo(move || {
            editor.with(|model| {
                let head = model.selection(view).ok()?.primary().head;
                Some(model.document().text().to_point(head).ok()?.line)
            })
        });
        let syntax = self.syntax;
        let handle = self.handle.unwrap_or_else(virtual_list_handle);
        let lines = Lines {
            editor,
            highlights: self.highlights,
            syntax: memo(move || syntax.get()),
            current: selector(move || caret.get()),
            gutter: self
                .line_numbers
                .then(|| memo(move || gutter_width(count.get()))),
            handle,
            tab_size,
            test_id: self.test_id.clone(),
        };
        let current = lines.current_line(caret);
        let list = virtual_list(move || count.get(), ROW, move |index| lines.row(index))
            .handle(handle)
            .pinned(move || caret.get().into_iter().collect())
            .row_text(move |index| {
                editor.with_untracked(|model| {
                    let block = model.document().block_at(index);
                    block.map_or_default(|block| block.text().to_string())
                })
            })
            .underlay(current)
            .size_full();
        let name = field_name(self.name, Some("Code editor"));
        let document = editable_document((editor, view))
            .size_full()
            .bg(Role::Surface)
            .caret_color(Theme::current().get_untracked().accent)
            .on_key_down(move |event| {
                if indent(editor, view, tab_size, event) {
                    event.stop_propagation();
                }
            })
            .when_some(name, EditableDocument::access_label)
            .when_some(self.test_id, EditableDocument::test_id)
            .child(list);
        self.style.apply(document).build(cx);
    }
}

impl Lines {
    fn row(&self, index: usize) -> Div {
        let editor = self.editor;
        let line = memo(move || {
            editor.with(|model| {
                let block = model.document().block_at(index)?;
                Some((block.id(), block.range().len()))
            })
        });
        let first = line.get_untracked().map_or(BlockId::FIRST, |(id, _)| id);
        let block = memo(move || line.get().map_or(first, |(id, _)| id));
        let mut leaf = editable(block)
            .no_wrap()
            .tab_size(self.tab_size)
            .code()
            .color(Role::Text)
            .flex_grow(1.0)
            .flex_shrink(0.0)
            .h(ROW);
        if let Some(highlights) = self.highlights.clone() {
            let syntax = self.syntax;
            let spans = memo(move || {
                let len = line.get().map_or(0, |(_, len)| len);
                let highlights = highlights.get();
                let line = highlights.line(index).unwrap_or_default().clipped(len);
                syntax.with(|syntax| syntax_spans(line, syntax))
            });
            leaf = leaf.spans(spans);
        }
        let row = div()
            .relative()
            .flex()
            .h(ROW)
            .layer()
            .when_some(self.gutter, Styled::pl)
            .child(leaf)
            .child(self.gutter.map(|width| self.number(index, width)));
        row.when_some(self.test_id.row("line"), Div::test_id)
    }

    fn number(&self, index: usize, width: Memo<f32>) -> Div {
        let current = self.current.is(Some(index));
        let color = move || {
            if current.get() {
                Role::Text
            } else {
                Role::TextMuted
            }
        };
        let label = text((index + 1).to_string())
            .code()
            .no_wrap()
            .color(color)
            .access_hidden(true);
        div()
            .absolute()
            .left(0.0)
            .top(0.0)
            .h(ROW)
            .w(move || width.get())
            .flex()
            .items_center()
            .justify_end()
            .pr(Space::X3)
            .bg(Role::Surface)
            .border_r(HAIRLINE)
            .border_color(Role::BorderSubtle)
            .unselectable()
            .access_hidden(true)
            .scroll_linked(self.handle.scroll_state(), FIXED_X)
            .child(label)
            .when_some(self.test_id.row("gutter"), Div::test_id)
    }

    fn current_line(&self, caret: Memo<Option<usize>>) -> Div {
        let top = move || caret.get().map_or(0.0, |line| line as f32 * ROW);
        div()
            .absolute()
            .left(0.0)
            .right(0.0)
            .top(top)
            .h(ROW)
            .bg(Role::SurfaceHover)
            .pass_through()
            .when(move || caret.get().is_none(), Styled::invisible)
            .scroll_linked(self.handle.scroll_state(), FIXED_X)
    }
}

fn indent(editor: Signal<Editor>, view: ViewId, columns: u8, event: &KeyEvent) -> bool {
    if event.key != Key::Tab || event.modifiers != Modifiers::NONE {
        return false;
    }
    let spaces = " ".repeat(usize::from(columns));
    let edited = editor.try_update(|model| {
        let range = model.selection(view).ok()?.primary();
        let (start, end) = (range.start(), range.end());
        let caret = start + spaces.len();
        let edit = model.edit(view, |tx| {
            tx.replace(start..end, &spaces)?;
            tx.select(Selection::caret(caret));
            Ok(())
        });
        edit.ok()
    });
    edited.flatten().is_some()
}

fn gutter_width(lines: usize) -> f32 {
    let digits = lines.max(1).ilog10() as f32 + 1.0;
    digits.max(MIN_DIGITS) * CODE.size * DIGIT_ADVANCE + Space::X3.px() * 2.0
}

const TAB_SIZE: u8 = 4;
const FIXED_X: ScrollLinked = ScrollLinked::Fixed { x: true, y: false };
const ROW: f32 = 5.0 * UNIT;
const MIN_DIGITS: f32 = 2.0;
const DIGIT_ADVANCE: f32 = 0.6;
