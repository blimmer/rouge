use crate::clipboard::ClipboardMedia;
use crate::control::each;
use crate::event::{APPLE, Cursor, FocusEvent, ImeEvent, Key, KeyEvent, PointerButton};
use crate::focus::FocusHandle;
use crate::prop::IntoProp;
use crate::theme::Fill;

use crate::text::{Movement, SpanStyle, TextWrap};
use crate::tree::InputHints as Hints;
use crate::tree::edit::{Bound, EditOp, EditScope, Leaf, Link, Store, TextHandler, block_text};
use crate::tree::{ElementId, Kind};
use crate::view::{BuildCx, Div, Op, Patch, Text, TextOp, View, div};
use crate::window::EditAction;
use crate::{DelegateStyle, Styled};
use rouge_editor::{
    AtomSpec, Attrs, BlockId, Document, Editor, MarkSpec, ReplicaId, Selection, ViewId,
};
use rouge_macros::component;
use rouge_reactive::{ReadSignal, Scope, Signal, effect, memo, on_cleanup, run_in, use_context};
use rouge_render::Color;
use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone, Copy)]
struct DocumentContext {
    scope: ElementId,
    editor: Signal<Editor>,
}

#[derive(Clone, Copy)]
pub enum EditBinding {
    Editor(Signal<Editor>),
    EditorBlock {
        editor: Signal<Editor>,
        block: BlockId,
        view: Option<ViewId>,
    },
    Block {
        block: BlockId,
        live: Option<ReadSignal<BlockId>>,
    },
    Text(Signal<String>),
}

impl From<BlockId> for EditBinding {
    fn from(block: BlockId) -> Self {
        Self::Block { block, live: None }
    }
}

impl From<ReadSignal<BlockId>> for EditBinding {
    fn from(live: ReadSignal<BlockId>) -> Self {
        Self::Block {
            block: live.get_untracked(),
            live: Some(live),
        }
    }
}

impl From<Signal<BlockId>> for EditBinding {
    fn from(block: Signal<BlockId>) -> Self {
        block.read_only().into()
    }
}

impl From<Signal<Editor>> for EditBinding {
    fn from(editor: Signal<Editor>) -> Self {
        Self::Editor(editor)
    }
}

impl From<(Signal<Editor>, BlockId)> for EditBinding {
    fn from((editor, block): (Signal<Editor>, BlockId)) -> Self {
        Self::EditorBlock {
            editor,
            block,
            view: None,
        }
    }
}

impl From<(Signal<Editor>, BlockId, ViewId)> for EditBinding {
    fn from((editor, block, view): (Signal<Editor>, BlockId, ViewId)) -> Self {
        Self::EditorBlock {
            editor,
            block,
            view: Some(view),
        }
    }
}

impl From<Signal<String>> for EditBinding {
    fn from(text: Signal<String>) -> Self {
        Self::Text(text)
    }
}

pub struct EditableDocument {
    div: Div,
    editor: Signal<Editor>,
    view: ViewId,
    scope: EditScope,
    select_all_on_focus: bool,
    on_submit: Option<TextHandler>,
    submit_on_enter: bool,
}

#[component]
pub fn editable_document(binding: (Signal<Editor>, ViewId)) -> EditableDocument {
    let mut scope = EditScope::default();
    (scope.multiline, scope.blocks) = (true, true);
    EditableDocument {
        div: div(),
        editor: binding.0,
        view: binding.1,
        scope,
        select_all_on_focus: false,
        on_submit: None,
        submit_on_enter: false,
    }
}

impl EditableDocument {
    pub fn child(mut self, child: impl View) -> Self {
        self.div = self.div.child(child);
        self
    }

    pub fn submit_on_enter(mut self, submit: bool) -> Self {
        self.submit_on_enter = submit;
        self
    }

    #[track_caller]
    pub fn on_submit(mut self, f: impl Fn(&str) + 'static) -> Self {
        let owner = Scope::current();
        self.on_submit = Some(Rc::new(move |text| {
            run_in(owner, || f(text));
        }));
        self
    }

    pub fn blocks<T: View>(self, block: impl Fn(BlockId) -> T + 'static) -> Self {
        let editor = self.editor;
        let ids = memo(move || {
            editor.with(|model| {
                let blocks = model.document().blocks();
                blocks.map(|block| block.id()).collect::<Vec<_>>()
            })
        });
        self.child(each(ids, |id| *id, move |id| block(id.get_untracked())))
    }
}

pub struct Editable {
    text: Text,
    binding: EditBinding,
    scope: EditScope,
    rows: (usize, usize),
    wrap: Option<TextWrap>,
    on_submit: Option<TextHandler>,
    submit_on_enter: bool,
    select_all_on_focus: bool,
}

#[component]
pub fn editable(value: impl Into<EditBinding>) -> Editable {
    Editable {
        text: Text::empty(),
        binding: value.into(),
        scope: EditScope::default(),
        rows: (1, usize::MAX),
        wrap: None,
        on_submit: None,
        submit_on_enter: false,
        select_all_on_focus: false,
    }
}

impl Editable {
    pub fn test_id(mut self, name: impl Into<String>) -> Self {
        self.text.0 = self.text.0.test_id(name.into());
        self
    }

    pub fn autofocus(mut self) -> Self {
        self.text.0 = self.text.0.autofocus();
        self
    }

    pub fn access_label<U>(mut self, label: impl IntoProp<String, U>) -> Self {
        self.text.0 = self.text.0.access_label(label);
        self
    }

    pub fn track_focus(mut self, handle: FocusHandle) -> Self {
        self.text.0 = self.text.0.track_focus(handle);
        self
    }

    pub fn on_key_down(mut self, f: impl Fn(&KeyEvent) + 'static) -> Self {
        self.text.0 = self.text.0.on_key_down(f);
        self
    }

    pub fn on_focus(mut self, f: impl Fn(&FocusEvent) + 'static) -> Self {
        self.text.0 = self.text.0.on_focus(f);
        self
    }

    pub fn on_blur(mut self, f: impl Fn(&FocusEvent) + 'static) -> Self {
        self.text.0 = self.text.0.on_blur(f);
        self
    }

    pub fn selection(mut self, selection: Signal<Range<usize>>) -> Self {
        self.scope.selection_signal = Some(selection);
        self
    }

    pub fn select_all_on_focus(mut self) -> Self {
        self.select_all_on_focus = true;
        self
    }

    pub fn input_hints(mut self, hints: Hints) -> Self {
        self.scope.hints = hints;
        self
    }

    pub fn mark_style(
        mut self,
        f: impl Fn(&MarkSpec, &Attrs) -> Option<SpanStyle> + 'static,
    ) -> Self {
        self.scope.mark_style = Some(Rc::new(f));
        self
    }

    pub fn atom_style(
        mut self,
        f: impl Fn(&AtomSpec, &Attrs) -> Option<SpanStyle> + 'static,
    ) -> Self {
        self.scope.atom_style = Some(Rc::new(f));
        self
    }

    #[track_caller]
    pub fn on_paste(mut self, f: impl Fn(ClipboardMedia) + 'static) -> Self {
        let owner = Scope::current();
        self.scope.on_paste = Some(Rc::new(move |media| {
            run_in(owner, || f(media));
        }));
        self
    }

    pub fn selection_color(mut self, color: Color) -> Self {
        self.scope.selection_color = Some(color);
        self
    }

    pub fn caret_color(mut self, color: Color) -> Self {
        self.scope.caret_color = Some(color);
        self
    }
}

impl EditableDocument {
    pub fn test_id(mut self, name: impl Into<String>) -> Self {
        self.div = self.div.test_id(name.into());
        self
    }

    pub fn autofocus(mut self) -> Self {
        self.div = self.div.autofocus();
        self
    }

    pub fn access_label<U>(mut self, label: impl IntoProp<String, U>) -> Self {
        self.div = self.div.access_label(label);
        self
    }

    pub fn track_focus(mut self, handle: FocusHandle) -> Self {
        self.div = self.div.track_focus(handle);
        self
    }

    pub fn on_key_down(mut self, f: impl Fn(&KeyEvent) + 'static) -> Self {
        self.div = self.div.on_key_down(f);
        self
    }

    pub fn on_focus(mut self, f: impl Fn(&FocusEvent) + 'static) -> Self {
        self.div = self.div.on_focus(f);
        self
    }

    pub fn on_blur(mut self, f: impl Fn(&FocusEvent) + 'static) -> Self {
        self.div = self.div.on_blur(f);
        self
    }

    pub fn selection(mut self, selection: Signal<Range<usize>>) -> Self {
        self.scope.selection_signal = Some(selection);
        self
    }

    pub fn select_all_on_focus(mut self) -> Self {
        self.select_all_on_focus = true;
        self
    }

    pub fn input_hints(mut self, hints: Hints) -> Self {
        self.scope.hints = hints;
        self
    }

    pub fn mark_style(
        mut self,
        f: impl Fn(&MarkSpec, &Attrs) -> Option<SpanStyle> + 'static,
    ) -> Self {
        self.scope.mark_style = Some(Rc::new(f));
        self
    }

    pub fn atom_style(
        mut self,
        f: impl Fn(&AtomSpec, &Attrs) -> Option<SpanStyle> + 'static,
    ) -> Self {
        self.scope.atom_style = Some(Rc::new(f));
        self
    }

    #[track_caller]
    pub fn on_paste(mut self, f: impl Fn(ClipboardMedia) + 'static) -> Self {
        let owner = Scope::current();
        self.scope.on_paste = Some(Rc::new(move |media| {
            run_in(owner, || f(media));
        }));
        self
    }

    pub fn selection_color(mut self, color: Color) -> Self {
        self.scope.selection_color = Some(color);
        self
    }

    pub fn caret_color(mut self, color: Color) -> Self {
        self.scope.caret_color = Some(color);
        self
    }
}

impl Editable {
    pub fn min_rows(mut self, rows: usize) -> Self {
        self.rows.0 = rows.max(1);
        self
    }

    pub fn max_rows(mut self, rows: usize) -> Self {
        self.rows.1 = rows.max(1);
        self
    }

    pub fn submit_on_enter(mut self, submit: bool) -> Self {
        self.submit_on_enter = submit;
        self
    }

    pub fn multiline(mut self) -> Self {
        self.scope.multiline = true;
        self
    }

    pub fn no_wrap(mut self) -> Self {
        self.wrap = Some(TextWrap::NoWrap);
        self
    }

    pub fn tab_size(mut self, columns: u8) -> Self {
        self.text = self.text.tab_size(columns);
        self
    }

    #[track_caller]
    pub fn on_submit(mut self, f: impl Fn(&str) + 'static) -> Self {
        let owner = Scope::current();
        self.on_submit = Some(Rc::new(move |text| {
            run_in(owner, || f(text));
        }));
        self
    }

    pub fn placeholder<U, V>(
        mut self,
        placeholder: impl IntoProp<String, U>,
        color: impl IntoProp<Fill, V>,
    ) -> Self {
        self.text = self
            .text
            .text_prop(placeholder, TextOp::Placeholder)
            .text_prop(color, TextOp::PlaceholderColor);
        self
    }

    pub fn spans<U>(mut self, spans: impl IntoProp<Vec<(Range<usize>, SpanStyle)>, U>) -> Self {
        self.text = self.text.spans(spans);
        self
    }

    pub fn text_size<U>(mut self, size: impl IntoProp<f32, U>) -> Self {
        self.text = self.text.text_size(size);
        self
    }

    pub fn color<U>(mut self, color: impl IntoProp<Fill, U>) -> Self {
        self.text = self.text.color(color);
        self
    }

    pub fn font<U>(mut self, family: impl IntoProp<Cow<'static, str>, U>) -> Self {
        self.text = self.text.font(family);
        self
    }

    pub fn line_height(mut self, multiple: f32) -> Self {
        self.text = self.text.line_height(multiple);
        self
    }
}

impl DelegateStyle for Editable {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.text.0
    }
}

impl DelegateStyle for EditableDocument {
    fn style_target(&mut self) -> &mut (impl Styled + Default) {
        &mut self.div
    }
}

fn key_op(event: &KeyEvent, multiline: bool) -> Option<EditOp> {
    let modifiers = event.modifiers;
    let (extend, word) = (modifiers.shift, modifiers.word());
    let line = APPLE && modifiers.meta;
    let horizontal = |by_word: Movement, by_line: Movement, by_char: Movement| {
        let movement = if word {
            by_word
        } else if line {
            by_line
        } else {
            by_char
        };
        EditOp::Move(movement, extend)
    };
    if let Some(action) = EditAction::from_key(event) {
        return Some(action.operation());
    }
    Some(match &event.key {
        Key::ArrowLeft => horizontal(Movement::WordLeft, Movement::LineStart, Movement::Left),
        Key::ArrowRight => horizontal(Movement::WordRight, Movement::LineEnd, Movement::Right),
        Key::ArrowUp if line => EditOp::Move(Movement::Start, extend),
        Key::ArrowDown if line => EditOp::Move(Movement::End, extend),
        Key::ArrowUp if multiline => EditOp::Move(Movement::Up, extend),
        Key::ArrowDown if multiline => EditOp::Move(Movement::Down, extend),
        Key::PageUp if multiline => EditOp::Move(Movement::PageUp, extend),
        Key::PageDown if multiline => EditOp::Move(Movement::PageDown, extend),
        Key::Home if modifiers.ctrl => EditOp::Move(Movement::Start, extend),
        Key::End if modifiers.ctrl => EditOp::Move(Movement::End, extend),
        Key::Home => EditOp::Move(Movement::LineStart, extend),
        Key::End => EditOp::Move(Movement::LineEnd, extend),
        Key::Backspace if word => EditOp::Erase(Movement::WordLeft),
        Key::Backspace => EditOp::Erase(Movement::Left),
        Key::Delete if word => EditOp::Erase(Movement::WordRight),
        Key::Delete => EditOp::Erase(Movement::Right),
        Key::Enter if multiline => EditOp::Insert("\n".into()),
        _ => {
            let typed = event
                .text
                .as_ref()
                .filter(|_| !(modifiers.ctrl || modifiers.meta))?;
            let printable = !typed.is_empty() && !typed.chars().any(char::is_control);
            printable.then(|| EditOp::Insert(typed.clone()))?
        }
    })
}

fn attach(editor: Signal<Editor>, block: Option<BlockId>) -> Option<Bound> {
    let attached = editor.try_update(|model| {
        let start = match block {
            Some(block) => model.document().block(block).ok()?.range().start,
            None => 0,
        };
        model.attach(Selection::caret(start)).ok()
    });
    let view = attached.flatten()?;
    on_cleanup(move || {
        editor.try_update(|model| model.detach(view));
    });
    Some(Bound {
        store: Store::Shared(editor),
        link: Link { view, block },
    })
}

fn leaf(div: &mut Div, mut leaf: Leaf, wrap: TextWrap, doc: &Document) {
    if let Kind::Text(data) = &mut div.spec.kind {
        leaf.spans.clone_from(&data.style.spans);
        data.style.wrap = wrap;
        data.content = block_text(doc, leaf.block);
        data.edit = Some(Box::new(leaf));
    }
}

fn mount_leaf(
    mut div: Div,
    block: BlockId,
    live: Option<ReadSignal<BlockId>>,
    wrap: TextWrap,
    cx: &mut BuildCx<'_>,
) {
    let context = use_context::<DocumentContext>();
    let context = context.filter(|context| context.editor.is_alive());
    if let Some(context) = context {
        let leaf = Leaf::new(Some(context.scope), Some(block), None);
        context.editor.with_untracked(|model| {
            self::leaf(&mut div, leaf, wrap, model.document());
        });
        cx.queue.push(Patch::Edit(context.scope, EditOp::Sync));
    }
    let id = div.cursor(Cursor::Text).mount(cx);
    if let (Some(live), Some(_)) = (live, context) {
        let queue = cx.queue.clone();
        effect(move || {
            if let Some(block) = live.try_get() {
                queue.push(Patch::Element(id, Op::Rebind(block)));
            }
        });
    }
}

type Submit = (Option<TextHandler>, bool);

fn mount_scope(
    mut div: Div,
    mut scope: EditScope,
    bound: Bound,
    select_all_on_focus: bool,
    submit: Submit,
    cx: &mut BuildCx<'_>,
) {
    let source = match &bound.store {
        Store::Shared(editor) => Ok(*editor),
        Store::Owned(_, value) => Err(*value),
    };
    let block = bound.link.block;
    let read = move || match source {
        Ok(editor) if editor.is_alive() => {
            editor.with_untracked(|model| block_text(model.document(), block))
        }
        Ok(_) => String::new(),
        Err(value) => value.get_untracked(),
    };
    let (submit, on_enter) = submit;
    let submit = submit.map(|submit| move || submit(&read()));
    let (multiline, blocks, selection) = (scope.multiline, scope.blocks, scope.selection_signal);
    scope.bound = Some(bound);
    div.spec.extras().edit_scope = Some(Box::new(scope));
    let target = Rc::new(Cell::new(None));
    let (element, queue) = (target.clone(), cx.queue.clone());
    let edit: Rc<dyn Fn(EditOp)> = Rc::new(move |op| {
        if let Some(id) = element.get() {
            queue.push(Patch::Edit(id, op));
        }
    });
    let (select, keys, ime, actions) = (edit.clone(), edit.clone(), edit.clone(), edit);
    let id = div
        .focusable()
        .cursor(Cursor::Text)
        .on_action(move |action: &EditAction| {
            actions(action.operation());
        })
        .on_focus(move |_| {
            if select_all_on_focus {
                select(EditOp::SelectAll);
            }
        })
        .on_key_down(move |event| {
            if event.stopped.get() {
                return;
            }
            let enter = event.key == Key::Enter;
            let submit = submit.as_ref();
            if enter && !event.modifiers.shift && on_enter {
                if let Some(submit) = submit {
                    submit();
                    event.stop_propagation();
                }
            } else if let Some(op) = key_op(event, multiline) {
                keys(op);
                event.stop_propagation();
            } else if let (true, Some(submit)) = (enter, submit) {
                submit();
                event.stop_propagation();
            }
        })
        .on_ime(move |event| {
            ime(match event.clone() {
                ImeEvent::Preedit { text, cursor } => EditOp::Compose { text, cursor },
                ImeEvent::Commit(text) => EditOp::Insert(text),
            });
        })
        .on_pointer_down(move |event| {
            if event.button == PointerButton::Primary && !blocks {
                event.capture();
            }
        })
        .mount(cx);
    target.set(Some(id));
    let queue = cx.queue.clone();
    effect(move || match source {
        Ok(editor) if editor.is_alive() => {
            editor.with(|_| ());
            queue.push(Patch::Edit(id, EditOp::Sync));
        }
        Ok(_) => {}
        Err(value) => {
            if let Some(next) = value.try_get() {
                queue.push(Patch::Edit(id, EditOp::Reset(next)));
            }
        }
    });
    if let Some(selection) = selection {
        let queue = cx.queue.clone();
        effect(move || {
            let range = selection.get();
            queue.push(Patch::Edit(id, EditOp::Select(range)));
        });
    }
}

impl View for EditableDocument {
    fn build(self, cx: &mut BuildCx<'_>) {
        let (editor, view) = (self.editor, self.view);
        if !editor.is_alive() {
            self.div.mount(cx);
            return;
        }
        let context = move |scope| DocumentContext { scope, editor };
        let bound = Bound {
            store: Store::Shared(editor),
            link: Link { view, block: None },
        };
        let div = self.div.provide_with_id(context);
        let submit = (self.on_submit, self.submit_on_enter);
        mount_scope(div, self.scope, bound, self.select_all_on_focus, submit, cx);
    }
}

impl View for Editable {
    fn build(self, cx: &mut BuildCx<'_>) {
        let Text(mut div) = self.text;
        let scope = self.scope;
        let shared = |editor: Signal<Editor>, link| Bound {
            store: Store::Shared(editor),
            link,
        };
        let bound = match self.binding {
            EditBinding::Block { block, live } => {
                let wrap = self.wrap.unwrap_or(TextWrap::Wrap);
                return mount_leaf(div, block, live, wrap, cx);
            }
            EditBinding::Editor(editor) => attach(editor, None),
            EditBinding::EditorBlock {
                editor,
                block,
                view: None,
            } => attach(editor, Some(block)),
            EditBinding::EditorBlock {
                editor,
                block,
                view: Some(view),
            } => {
                let block = Some(block);
                (editor.is_alive()).then(|| shared(editor, Link { view, block }))
            }
            EditBinding::Text(value) => {
                let source = Document::source(ReplicaId::new(1), &value.get_untracked());
                let mut model = Editor::new(source);
                let view = model.attach(Selection::caret(0)).ok();
                view.map(|view| Bound {
                    store: Store::Owned(Box::new(model), value),
                    link: Link { view, block: None },
                })
            }
        };
        let Some(bound) = bound else {
            div.mount(cx);
            return;
        };
        let (multiline, leaf) = (
            scope.multiline,
            Leaf::new(None, bound.link.block, Some(self.rows)),
        );
        let wrap = self.wrap.unwrap_or(if multiline {
            TextWrap::Wrap
        } else {
            TextWrap::NoWrap
        });
        bound.read(|model, _| self::leaf(&mut div, leaf, wrap, model.document()));
        let submit = (self.on_submit, self.submit_on_enter || !multiline);
        mount_scope(div, scope, bound, self.select_all_on_focus, submit, cx);
    }
}
