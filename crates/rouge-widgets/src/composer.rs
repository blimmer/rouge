use crate::completion::{Token, Trigger};
use crate::components::{ControlSize, IconButton, Pointer, activate, icon_button, variant_fill};
use crate::effects::{self, Sheen};
use crate::fonts::FontRole;
use crate::icon::{Icon, IconName};
use crate::material::{Material, MaterialExt};
use crate::picker::{SearchPicker, SearchPickerEvent, SearchPickerHandle, search_picker};
use crate::popover::{Hint, POPPED};
use crate::progress::separator;
use crate::tokens::{
    COMPLETION_WIDTH, COMPOSER_MIN_HEIGHT, HAIRLINE, Hold, ICON_SIZE, MotionScale, Pace,
    ROW_HEIGHT, Radius, Space, TINT_ALPHA,
};
use crate::transient::{Transient, transient};
use crate::typography::UiStyles;
use crate::util::{TestId, by_touch, chrome, entry, is_touch};
use rouge_core::editor::{
    ATOM_STR, AtomSpec, Attrs, BlockId, Document, EditError, Editor, Fragment, HistoryMode, KindId,
    Mark, MarkId, MarkSpec, ReplicaId, Selection, Transaction, ViewId,
};
use rouge_core::{
    AnyView, Apply, BackgroundShape, BuildCx, Color, Cursor, DelegateStyle, Div, Ease, Editable,
    EditableDocument, Fill, FocusHandle, FocusPolicy, IntoProp, Key, KeyEvent, Keyframes,
    Modifiers, Motion, Pose, Prop, Role, SpanStyle, StyleDelta, Styled, Theme, Tween, Underline,
    View, access, component, div, dynamic, editable, editable_document, focus_handle, motion, pct,
    scroll, show, switch, text, view,
};
use rouge_markdown::RichText;
use rouge_reactive::{Callback, Memo, Signal, Stored, batch, effect, memo, signal, spawn, stored};
use rouge_theme::{ButtonVariant, ControlState, InteractionState};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub struct ComposerDraft {
    editor: Signal<Editor>,
    view: ViewId,
    rich: Stored<RichText>,
}

impl ComposerDraft {
    pub fn new(rich: RichText) -> Self {
        let doc = Document::empty(ReplicaId::new(1), rich.schema().clone());
        Self::with_document(rich, doc).expect("an empty draft takes a caret at its start")
    }

    pub fn from_markdown(rich: RichText, markdown: &str) -> Result<Self, EditError> {
        let doc = rich.document(ReplicaId::new(1), markdown)?;
        Self::with_document(rich, doc)
    }

    fn with_document(rich: RichText, doc: Document) -> Result<Self, EditError> {
        let end = doc.text().len_bytes();
        let mut model = Editor::new(doc).with_filter(rich.rules());
        let view = model.attach(Selection::caret(end))?;
        Ok(Self {
            editor: signal(model),
            view,
            rich: stored(rich),
        })
    }

    pub fn editor(&self) -> Signal<Editor> {
        self.editor
    }

    pub fn view(&self) -> ViewId {
        self.view
    }

    pub fn rich(&self) -> RichText {
        self.rich.get()
    }

    pub fn markdown(&self) -> String {
        let doc = self.editor.with(|model| model.document().clone());
        self.rich.with(|rich| rich.markdown(&doc))
    }

    pub fn is_empty(&self) -> bool {
        self.editor.with(|model| blank(model.document()))
    }

    pub fn set_markdown(&self, markdown: &str) -> Result<(), EditError> {
        let fragment = self.rich.with(|rich| rich.fragment(markdown));
        self.reset(&fragment)
    }

    pub fn set_document(&self, document: &Document) -> Result<(), EditError> {
        let fragment = document.slice(0..document.text().len_bytes())?;
        self.reset(&fragment)
    }

    pub fn clear(&self) {
        let _ = self.reset(&Fragment::default());
    }

    fn reset(self, fragment: &Fragment) -> Result<(), EditError> {
        let paragraph = self.rich.with(|rich| rich.paragraph);
        let head = fragment.nodes().first();
        let (kind, attrs, depth) = head.map_or((paragraph, Attrs::new(), 0), |node| {
            (node.kind(), node.attrs().clone(), node.depth())
        });
        let reset = |model: &mut Editor| {
            let result = model.edit(self.view, |tx| {
                tx.history(HistoryMode::Skip);
                tx.replace(0..tx.doc().text().len_bytes(), "")?;
                let first = tx
                    .doc()
                    .block_at(0)
                    .ok_or(EditError::InvalidStructure)?
                    .id();
                tx.retype(first, kind, attrs)?;
                tx.set_depth(first, depth)?;
                let end = tx.paste(0..0, fragment)?;
                tx.select(Selection::caret(end));
                Ok(())
            });
            model.clear_history();
            result.map(|_| ())
        };
        self.editor
            .try_update(reset)
            .unwrap_or(Err(EditError::UnknownView))
    }

    fn edit(self, f: impl FnOnce(&mut Transaction) -> Result<(), EditError>) {
        self.editor.update(|model| {
            let _ = model.edit(self.view, f);
        });
    }

    fn apply(self, tool: Tool) {
        self.edit(|tx| match tool {
            Tool::Mark(mark) | Tool::Link(mark) => tx.toggle_mark(Mark::new(mark)),
            Tool::Kind(kind) => tx.toggle_kind(kind),
            Tool::Code(mark, block) => {
                let range = tx.selection()?.primary().range();
                let doc = tx.doc();
                let first = doc.block_containing(range.start)?;
                let last = doc.block_containing(range.end)?;
                if first.id() != last.id() || first.kind() == block {
                    tx.toggle_kind(block)
                } else {
                    tx.toggle_mark(Mark::new(mark))
                }
            }
        });
    }

    fn link(self, href: &str) {
        let mark = self.rich.with(|rich| rich.link_mark(href));
        self.edit(|tx| {
            let selected = tx.selection()?.primary().range();
            if !selected.is_empty() {
                return tx.add_mark(selected, mark);
            }
            let at = selected.start;
            tx.replace(at..at, href)?;
            tx.add_mark(at..at + href.len(), mark)?;
            tx.select(Selection::caret(at + href.len()));
            Ok(())
        });
    }

    fn active_marks(self) -> Vec<MarkId> {
        self.editor.with(|model| {
            let marks = model.active_marks(self.view).unwrap_or_default();
            marks.into_iter().map(|mark| mark.kind).collect()
        })
    }

    fn active_kind(self) -> Option<KindId> {
        self.editor.with(|model| {
            let range = model.selection(self.view).ok()?.primary().range();
            model.document().common_kind(range)
        })
    }
}

#[derive(Clone, Debug)]
pub struct ComposerMessage {
    document: Document,
    rich: RichText,
}

impl ComposerMessage {
    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn markdown(&self) -> String {
        self.rich.markdown(&self.document)
    }
}

pub struct Composer {
    draft: ComposerDraft,
    placeholder: Option<String>,
    busy: Prop<bool>,
    attached: Prop<bool>,
    material: Material,
    toolbar: bool,
    chips: Option<AnyView>,
    leading: Vec<AnyView>,
    trailing: Vec<AnyView>,
    triggers: Vec<Trigger>,
    read_only: Option<String>,
    on_send: Callback<(ComposerMessage,)>,
    on_stop: Callback,
    on_escape: Callback,
    test_id: Option<String>,
    style: StyleDelta,
}

#[component]
pub fn composer(draft: ComposerDraft) -> Composer {
    Composer {
        draft,
        placeholder: None,
        busy: Prop::Static(false),
        attached: Prop::Static(false),
        material: Material::Glass,
        toolbar: false,
        chips: None,
        leading: Vec::new(),
        trailing: Vec::new(),
        triggers: Vec::new(),
        read_only: None,
        on_send: Callback::default(),
        on_stop: Callback::default(),
        on_escape: Callback::default(),
        test_id: None,
        style: StyleDelta::default(),
    }
}

impl Composer {
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn busy<T>(mut self, busy: impl IntoProp<bool, T>) -> Self {
        self.busy = busy.into_prop();
        self
    }

    pub fn attached<T>(mut self, attached: impl IntoProp<bool, T>) -> Self {
        self.attached = attached.into_prop();
        self
    }

    pub fn material(mut self, material: Material) -> Self {
        self.material = material;
        self
    }

    pub fn toolbar(mut self) -> Self {
        self.toolbar = true;
        self
    }

    pub fn chips(mut self, chips: impl View) -> Self {
        self.chips = Some(chips.into_any());
        self
    }

    pub fn leading(mut self, action: impl View) -> Self {
        self.leading.push(action.into_any());
        self
    }

    pub fn trailing(mut self, action: impl View) -> Self {
        self.trailing.push(action.into_any());
        self
    }

    pub fn completions(mut self, triggers: impl IntoIterator<Item = Trigger>) -> Self {
        self.triggers = triggers.into_iter().collect();
        self
    }

    pub fn read_only(mut self, reason: impl Into<String>) -> Self {
        self.read_only = Some(reason.into());
        self
    }

    pub fn on_send(mut self, on_send: impl Into<Callback<(ComposerMessage,)>>) -> Self {
        self.on_send = on_send.into();
        self
    }

    pub fn on_stop(mut self, on_stop: impl Into<Callback>) -> Self {
        self.on_stop = on_stop.into();
        self
    }

    pub fn on_escape(mut self, on_escape: impl Into<Callback>) -> Self {
        self.on_escape = on_escape.into();
        self
    }
}

chrome!(Composer);

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Mark(MarkId),
    Kind(KindId),
    Code(MarkId, KindId),
    Link(MarkId),
}

type Shortcut = Option<(&'static str, bool)>;

impl Tool {
    fn all(rich: &RichText) -> [(IconName, &'static str, Tool, Shortcut); 7] {
        [
            (
                IconName::Bold,
                "Bold",
                Tool::Mark(rich.bold),
                Some(("b", false)),
            ),
            (
                IconName::Italic,
                "Italic",
                Tool::Mark(rich.italic),
                Some(("i", false)),
            ),
            (
                IconName::Strikethrough,
                "Strikethrough",
                Tool::Mark(rich.strike),
                Some(("x", true)),
            ),
            (
                IconName::Link,
                "Link",
                Tool::Link(rich.link),
                Some(("k", false)),
            ),
            (IconName::List, "List", Tool::Kind(rich.bullet), None),
            (IconName::TextQuote, "Quote", Tool::Kind(rich.quote), None),
            (
                IconName::Code,
                "Code",
                Tool::Code(rich.code, rich.code_block),
                Some(("e", false)),
            ),
        ]
    }

    fn shortcut(rich: &RichText, event: &KeyEvent) -> Option<Tool> {
        let Key::Character(key) = &event.key else {
            return None;
        };
        if !event.modifiers.command() || event.modifiers.alt {
            return None;
        }
        let pressed = (key.to_ascii_lowercase(), event.modifiers.shift);
        let tools = Self::all(rich).into_iter();
        tools
            .filter_map(|(_, _, tool, keys)| Some((tool, keys?)))
            .find(|(_, (key, shift))| (*key, *shift) == (pressed.0.as_str(), pressed.1))
            .map(|(tool, _)| tool)
    }

    fn active(self, marks: &[MarkId], kind: Option<KindId>) -> bool {
        match self {
            Tool::Mark(mark) | Tool::Link(mark) => marks.contains(&mark),
            Tool::Kind(block) => kind == Some(block),
            Tool::Code(mark, block) => kind == Some(block) || marks.contains(&mark),
        }
    }
}

#[derive(Clone, Copy)]
struct LinkPrompt {
    open: Signal<bool>,
    url: Signal<String>,
    focus: FocusHandle,
}

impl View for Composer {
    fn build(self, cx: &mut BuildCx<'_>) {
        let id = self.test_id;
        if let Some(reason) = self.read_only {
            let root = view! {
                <div flex items_center gap=Space::X2 min_h=COMPOSER_MIN_HEIGHT px=Space::X4
                     material=self.material test_id?=id>
                    {Icon::new(IconName::Lock, Role::TextMuted)}
                    <text body muted>{reason}</text>
                </div>
            };
            self.style.apply(root).build(cx);
            return;
        }
        let draft = self.draft;
        let (on_send, on_stop, on_escape) = (self.on_send, self.on_stop, self.on_escape);
        let (focus, touch) = (focus_handle(), is_touch());
        let busy = memo(move || self.busy.get());
        let attached = memo(move || self.attached.get());
        let blank = memo(move || draft.editor.with(|model| blank(model.document())));
        let empty = memo(move || blank.get() && !attached.get());
        let launch = Launch::new(draft.rich());
        let send = move || {
            if busy.get_untracked() || empty.get_untracked() {
                return;
            }
            let doc = draft
                .editor
                .with_untracked(|model| model.document().clone());
            let rich = draft.rich();
            let document = trimmed(doc, rich.code_block);
            launch.fire(&document);
            draft.clear();
            on_send.call(ComposerMessage { document, rich });
        };
        let prompt = LinkPrompt {
            open: signal(false),
            url: signal(String::new()),
            focus: focus_handle(),
        };
        let use_tool = move |tool: Tool| match tool {
            Tool::Link(link) if !draft.active_marks().contains(&link) => {
                prompt.open.set(true);
                prompt.focus.focus();
            }
            tool => draft.apply(tool),
        };
        let menu = Menu::new(draft, Rc::from(self.triggers));
        let hinted = memo(move || {
            !launch.lifting.is_shown()
                && draft
                    .editor
                    .with(|model| model.document().block_count() == 1)
        });
        let field = draft_field(draft, self.placeholder.clone(), hinted)
            .track_focus(focus)
            .submit_on_enter(!touch)
            .on_submit(move |_| {
                if !menu.accept() {
                    send();
                }
            })
            .on_key_down(move |event| {
                let handled = match event.key {
                    Key::ArrowDown if event.modifiers == Modifiers::NONE => menu.step(1),
                    Key::ArrowUp if event.modifiers == Modifiers::NONE => menu.step(-1),
                    Key::Tab if event.modifiers == Modifiers::NONE => menu.accept(),
                    Key::Escape => {
                        menu.dismiss() || {
                            on_escape.call();
                            on_escape.is_set()
                        }
                    }
                    _ => {
                        let tool = draft.rich.with(|rich| Tool::shortcut(rich, event));
                        tool.map(use_tool).is_some()
                    }
                };
                if handled {
                    event.stop_propagation();
                }
            })
            .when_some(self.placeholder, EditableDocument::access_label)
            .when_some(id.part("input"), EditableDocument::test_id);
        let field = scroll().w_full().max_h(FIELD_MAX_HEIGHT).child(field);
        let action = send_button(busy, empty, on_stop, launch, id.clone(), send);
        let formatting = signal(false);
        let tools = self.toolbar.then(|| {
            let id = id.part("tool");
            show(
                move || formatting.get(),
                move || toolbar(draft, use_tool, id.clone()),
            )
        });
        let format = self.toolbar.then(|| {
            icon_button(IconName::ALargeSmall, "Formatting".to_owned())
                .selected(move || formatting.get())
                .focus_policy(FocusPolicy::None)
                .on_click(move || formatting.toggle())
                .when_some(id.part("format"), IconButton::test_id)
        });
        let link_row = {
            let id = id.part("link");
            show(
                move || prompt.open.get(),
                move || link_field(draft, prompt, focus, id.clone()),
            )
        };
        let chips = self.chips.map(|chips| {
            view! { <div flex flex_wrap items_center gap=Space::X1>{chips}</div> }
        });
        let bar = view! {
            <div flex items_center gap=Space::X1 min_h=ROW_HEIGHT preserve_focus>
                {..self.leading}
                {format}
                <div flex_1/>
                {..self.trailing}
                {action}
            </div>
        };
        let body = view! {
            <div relative flex col gap=Space::X1 p=Space::X2 min_w=0.0 cursor=Cursor::Text
                 on_pointer_down={move |_| focus.focus()}>
                {chips}
                {tools}
                {link_row}
                <div relative px=Space::X1 pt=Space::X1 min_w=0.0>
                    {field}
                    {launch.ghost()}
                </div>
                {bar}
            </div>
        };
        let body = match self.material {
            Material::Glass => body.focusable_glass(move || focus.is_focused()),
            material => body.material(material),
        };
        let root = view! {
            <div relative flex col test_id?=id.clone()>
                {menu.view(id.part("completions"))}
                {body}
            </div>
        };
        self.style.apply(root).build(cx);
    }
}

#[derive(Clone, PartialEq)]
enum Shape {
    Plain,
    Marker(String, usize),
    Quote,
    Code,
}

fn shape_of(rich: &RichText, doc: &Document, id: BlockId) -> Shape {
    let Ok(block) = doc.block(id) else {
        return Shape::Plain;
    };
    match block.kind() {
        kind if kind == rich.bullet => Shape::Marker("•".to_owned(), block.depth()),
        kind if kind == rich.ordered => {
            Shape::Marker(format!("{}.", rich.ordinal(doc, &block)), block.depth())
        }
        kind if kind == rich.quote => Shape::Quote,
        kind if kind == rich.code_block => Shape::Code,
        _ => Shape::Plain,
    }
}

fn draft_field(draft: ComposerDraft, hint: Option<String>, hinted: Memo<bool>) -> EditableDocument {
    editable_document((draft.editor, draft.view))
        .mark_style(mark_style())
        .atom_style(mention_style(draft))
        .flex()
        .col()
        .w_full()
        .min_w(0.0)
        .blocks(move |block| line(draft, block, hint.clone(), hinted))
}

fn line(draft: ComposerDraft, id: BlockId, hint: Option<String>, hinted: Memo<bool>) -> impl View {
    let shape = memo(move || {
        let doc = draft.editor.with(|model| model.document().clone());
        draft.rich.with(|rich| shape_of(rich, &doc, id))
    });
    dynamic(move || {
        let field = view! { <editable value=id w_full body color=Role::Text/> }.when_some(
            hint.clone(),
            |field, hint| {
                let shown = move || {
                    if hinted.get() {
                        hint.clone()
                    } else {
                        String::new()
                    }
                };
                field.placeholder(shown, Role::TextMuted)
            },
        );
        match shape.get() {
            Shape::Plain => field.into_any(),
            Shape::Marker(label, depth) => view! {
                <div flex items_start gap=Space::X2 w_full pl={Space::X4.px() * depth as f32}>
                    <text body muted min_w=Space::X4>{label}</text>
                    <div flex_1 min_w=0.0>{field}</div>
                </div>
            }
            .into_any(),
            Shape::Quote => view! {
                <div w_full border_l=2.0 border_color=Role::Border pl=Space::X2>{field}</div>
            }
            .into_any(),
            Shape::Code => {
                let field = field.font(FontRole::Code.name());
                let ink = Theme::current().color(Role::Text);
                let tint = move || ink.get().with_alpha(CODE_TINT);
                view! { <div w_full bg=tint px=Space::X2>{field}</div> }.into_any()
            }
        }
    })
}

fn mark_style() -> impl Fn(&MarkSpec, &Attrs) -> Option<SpanStyle> + 'static {
    let theme = Theme::current();
    let (accent, ink) = (
        theme.get_untracked().accent,
        theme.color(Role::Text).get_untracked(),
    );
    let code_font = FontRole::Code.name();
    move |spec, _| {
        let mut style = SpanStyle::default();
        match spec.name() {
            "bold" => style.weight = Some(600.0),
            "italic" => style.italic = Some(true),
            "strike" => style.strikethrough = Some(true),
            "code" => {
                style.background = Some(ink.with_alpha(INLINE_CODE_TINT));
                style.background_shape = Some(PILL);
                style.family = Some(code_font.clone());
            }
            "link" => {
                style.color = Some(accent);
                style.underline = Some(Underline {
                    color: accent,
                    thickness: 1.0,
                });
            }
            _ => return None,
        }
        Some(style)
    }
}

fn mention_style(
    draft: ComposerDraft,
) -> impl Fn(&AtomSpec, &Attrs) -> Option<SpanStyle> + 'static {
    let accent = Theme::current().get_untracked().accent;
    move |_, attrs| {
        Some(SpanStyle {
            color: Some(accent),
            background: Some(accent.with_alpha(TINT_ALPHA)),
            background_shape: Some(PILL),
            weight: Some(500.0),
            replacement: Some(draft.rich.with(|rich| rich.label(attrs).into())),
            ..SpanStyle::default()
        })
    }
}

fn send_button(
    busy: Memo<bool>,
    empty: Memo<bool>,
    on_stop: Callback,
    launch: Launch,
    id: Option<String>,
    send: impl Fn() + Copy + 'static,
) -> impl View {
    let action = memo(move || {
        if busy.get() {
            Action::STOP
        } else {
            Action::SEND
        }
    });
    let enabled = memo(move || {
        if busy.get() {
            on_stop.is_set()
        } else {
            !empty.get()
        }
    });
    let pointer = Pointer::new();
    let face = memo(move || {
        let filled = busy.get() || enabled.get() || launch.settling.is_shown();
        let pressed = enabled.get() && pointer.pressed.get();
        let highlighted = pressed || (enabled.get() && pointer.hovered.get());
        Face {
            opacity: if filled { 1.0 } else { 0.0 },
            highlighted,
            scale: if !filled {
                GHOST_SCALE
            } else if pressed {
                PRESSED_SCALE
            } else if highlighted {
                HOVER_SCALE
            } else {
                1.0
            },
        }
    });
    let act = move || {
        if busy.get_untracked() {
            on_stop.call();
        } else {
            send();
        }
    };
    let control = by_touch(ControlSize::Large, ControlSize::Medium);
    let (side, _) = control.metrics();
    let root = view! {
        <div relative flex_none size=side scale={move || face.get().scale} transition=Pace::Pop>
            <div absolute inset=0.0 pass_through scale=launch.pop>
                {disc(action, face, side, control.glyph())}
                {sheen(face)}
            </div>
        </div>
    };
    let root = pointer
        .track(root)
        .enabled(move || enabled.get())
        .role(access::Role::Button)
        .access_label(move || action.get().label.to_owned())
        .when_some(id, |root, id| {
            root.test_id(move || format!("{id}-{}", action.get().part))
        });
    activate(root, act.into(), FocusPolicy::None).tooltip(move || action.get().label.to_owned())
}

#[derive(Clone, Copy, PartialEq)]
struct Action {
    label: &'static str,
    part: &'static str,
    icon: IconName,
}

impl Action {
    const SEND: Self = Self {
        label: "Send",
        part: "send",
        icon: IconName::ArrowUp,
    };
    const STOP: Self = Self {
        label: "Stop",
        part: "stop",
        icon: IconName::SquareStop,
    };
}

#[derive(Clone, Copy, PartialEq)]
struct Face {
    opacity: f32,
    highlighted: bool,
    scale: f32,
}

fn disc(action: Memo<Action>, face: Memo<Face>, side: f32, glyph_size: f32) -> impl View {
    let rest = variant_fill(ButtonVariant::Primary, InteractionState::Rest, false);
    let hover = variant_fill(ButtonVariant::Primary, InteractionState::Hovered, false);
    let fill = move || {
        let face = face.get();
        let color = if face.highlighted { hover() } else { rest() };
        color.with_alpha(color.a * face.opacity)
    };
    let glyphs = switch(
        move || action.get(),
        move |action| glyph(action, face, glyph_size),
    )
    .enter(
        Pose::new().translate_y(side * GLYPH_RISE).opacity(0.0),
        Pace::Enter,
    )
    .exit(
        Pose::new().translate_y(-side * GLYPH_LEAVE).opacity(0.0),
        Pace::Exit,
    );
    view! {
        <div absolute inset=0.0 rounded=Radius::Full overflow_hidden pass_through bg=fill
             transition=Pace::Press>
            {glyphs}
        </div>
    }
}

fn glyph(action: Action, face: Memo<Face>, size: f32) -> impl View {
    let ink = Theme::control_style(ButtonVariant::Primary, ControlState::default()).foreground;
    view! {
        <div absolute inset=0.0 flex items_center justify_center pass_through>
            {Icon::new(action.icon, Fill::Role(Role::TextMuted)).size(size)}
            <div absolute inset=0.0 flex items_center justify_center pass_through
                 opacity={move || face.get().opacity} transition=Pace::Press>
                {Icon::new(action.icon, ink).size(size)}
            </div>
        </div>
    }
}

fn sheen(face: Memo<Face>) -> Div {
    effects::overlay(Radius::Full)
        .effect(Sheen {
            light: Color::WHITE.with_alpha(SHEEN_LIGHT),
            shade: Color::BLACK.with_alpha(SHEEN_SHADE),
        })
        .opacity(move || face.get().opacity)
        .transition(Pace::Press)
}

#[derive(Clone, Copy)]
struct Launch {
    ghost: ComposerDraft,
    lifting: Transient<()>,
    settling: Transient<()>,
    pop: Motion,
    animated: bool,
}

impl Launch {
    fn new(rich: RichText) -> Self {
        Launch {
            ghost: ComposerDraft::new(rich),
            lifting: transient(Hold::seconds(LIFT_SECONDS)),
            settling: transient(Hold::seconds(SETTLE_SECONDS)),
            pop: motion(1.0),
            animated: MotionScale::current() == MotionScale::Full,
        }
    }

    fn fire(self, document: &Document) {
        if !self.animated {
            return;
        }
        if self.ghost.set_document(document).is_ok() {
            self.lifting.flash(());
        }
        self.settling.flash(());
        let (pop, dip) = (
            self.pop,
            self.pop.animate_to(POP_DIP, Tween::ms(POP_DIP_MS)),
        );
        spawn(async move {
            if dip.await {
                pop.animate_to(1.0, Pace::Pop);
            }
        });
    }

    fn ghost(self) -> impl View {
        let ghost = self.ghost;
        self.lifting.each(move |()| {
            let text = draft_field(ghost, None, memo(|| false));
            let rise = Keyframes::new()
                .at(0.0, |pose| pose.translate_y(0.0).opacity(1.0))
                .at(1.0, |pose| pose.translate_y(-LIFT_RISE).opacity(0.0))
                .duration(LIFT_SECONDS)
                .ease(LIFT_EASE);
            view! {
                <div absolute top=Space::X1 left=Space::X1 right=Space::X1 pass_through>{text}</div>
            }
            .animate(rise)
        })
    }
}

const GHOST_SCALE: f32 = 0.86;
const HOVER_SCALE: f32 = 1.06;
const PRESSED_SCALE: f32 = 0.9;
const GLYPH_RISE: f32 = 0.6;
const GLYPH_LEAVE: f32 = 0.9;
const SHEEN_LIGHT: f32 = 0.12;
const SHEEN_SHADE: f32 = 0.07;
const SETTLE_SECONDS: f32 = 0.35;
const POP_DIP: f32 = 0.93;
const POP_DIP_MS: f32 = 70.0;
const LIFT_SECONDS: f32 = 0.26;
const LIFT_EASE: Ease = Ease::cubic_bezier(0.3, 0.2, 0.5, 1.0);
const LIFT_RISE: f32 = 14.0;

#[derive(Clone, Copy)]
struct Menu {
    token: Memo<Option<Token>>,
    picker: SearchPickerHandle,
    empty: Memo<String>,
    dismissed: Signal<Option<usize>>,
}

impl Menu {
    fn new(draft: ComposerDraft, triggers: Rc<[Trigger]>) -> Self {
        let dismissed = signal(None::<usize>);
        let typed = {
            let triggers = triggers.clone();
            memo(move || {
                draft
                    .editor
                    .with(|model| caret_token(model, draft.view, &triggers))
            })
        };
        effect(move || {
            let start = typed.with(|token| token.as_ref().map(|token| token.range.start));
            if start != dismissed.get_untracked() {
                dismissed.set_if_changed(None);
            }
        });
        let token = memo(move || {
            typed
                .get()
                .filter(|token| dismissed.get() != Some(token.range.start))
        });
        let inserts = signal(Vec::<(String, String)>::new());
        let chosen = triggers.clone();
        let picker = SearchPickerHandle::new(Vec::new(), move |event| {
            let (SearchPickerEvent::Chose(index), Some(token)) = (event, token.get_untracked())
            else {
                return;
            };
            let Some((id, label)) = inserts.with_untracked(|inserts| inserts.get(index).cloned())
            else {
                return;
            };
            let trigger = &chosen[token.trigger];
            let shown = format!("{}{label}", trigger.character);
            let atom = draft.rich.with(|rich| rich.mention_atom(&id, &shown));
            let (start, mention) = (token.range.start, trigger.mention);
            draft.edit(|tx| {
                if mention {
                    tx.replace(token.range, " ")?;
                    tx.insert_atom(start, atom)?;
                    tx.select(Selection::caret(start + ATOM_STR.len() + 1));
                } else {
                    tx.replace(token.range, &format!("{id} "))?;
                    tx.select(Selection::caret(start + id.len() + 1));
                }
                Ok(())
            });
        })
        .max_matches(MAX_MATCHES);
        let source = memo(move || token.with(|token| token.as_ref().map(|token| token.trigger)));
        let offered = triggers.clone();
        effect(move || {
            let Some(trigger) = source.get() else { return };
            let items = (offered[trigger].items)();
            inserts.set(
                items
                    .iter()
                    .map(|item| (item.id().to_owned(), item.label().to_owned()))
                    .collect(),
            );
            picker.set_items(items);
        });
        effect(move || {
            if let Some(token) = token.get() {
                let query = draft.editor.with_untracked(|model| {
                    let word: String = model
                        .document()
                        .text_for_range(token.range.clone())
                        .collect();
                    word.chars().skip(1).collect::<String>()
                });
                batch(|| picker.query().set(query));
            }
        });
        let empty = memo(move || {
            source
                .get()
                .map_or_else(String::new, |trigger| triggers[trigger].empty.clone())
        });
        Menu {
            token,
            picker,
            empty,
            dismissed,
        }
    }

    fn open(self) -> bool {
        self.token.with_untracked(Option::is_some) && self.picker.current().is_some()
    }

    fn step(self, by: isize) -> bool {
        let open = self.open();
        if open {
            self.picker.move_highlight(by);
        }
        open
    }

    fn accept(self) -> bool {
        let open = self.open();
        self.picker.choose();
        open
    }

    fn dismiss(self) -> bool {
        let Some(token) = self.token.get_untracked() else {
            return false;
        };
        self.dismissed.set(Some(token.range.start));
        true
    }

    fn view(self, test_id: Option<String>) -> impl View {
        let menu = move || {
            search_picker(self.picker)
                .passive()
                .empty(self.empty.get_untracked())
                .material(Material::Glass)
                .when_some(test_id.clone(), SearchPicker::test_id)
                .absolute()
                .bottom(pct(100.0))
                .left(0.0)
                .mb(Space::X2)
                .w(COMPLETION_WIDTH)
                .rounded(Radius::Floating)
        };
        show(move || self.token.with(Option::is_some), menu)
            .enter(POPPED, Pace::Enter)
            .exit(POPPED, Pace::Exit)
    }
}

fn caret_token(model: &Editor, view: ViewId, triggers: &[Trigger]) -> Option<Token> {
    let caret = model.selection(view).ok()?.primary();
    if !caret.is_caret() {
        return None;
    }
    let doc = model.document();
    let start = doc.block_containing(caret.head).ok()?.range().start;
    let text: String = doc.text_for_range(start..caret.head).collect();
    let token = Token::at(&text, text.len(), triggers)?;
    Some(Token {
        trigger: token.trigger,
        range: start + token.range.start..start + token.range.end,
    })
}

fn toolbar(
    draft: ComposerDraft,
    use_tool: impl Fn(Tool) + Copy + 'static,
    id: Option<String>,
) -> Div {
    let marks = memo(move || draft.active_marks());
    let kind = memo(move || draft.active_kind());
    let all = draft.rich.with(Tool::all);
    let tools = all
        .into_iter()
        .enumerate()
        .flat_map(|(index, (icon, label, tool, _))| {
            let button = icon_button(icon, label.to_owned())
                .control_size(ControlSize::Small)
                .focus_policy(FocusPolicy::None)
                .selected(move || marks.with(|marks| tool.active(marks, kind.get())))
                .on_click(move || use_tool(tool))
                .when_some(id.part(label.to_lowercase()), IconButton::test_id);
            let rule = (index == INLINE_TOOLS).then(|| {
                separator()
                    .vertical()
                    .h(ICON_SIZE)
                    .self_center()
                    .mx(Space::X1)
                    .border_color(Role::BorderSubtle)
                    .into_any()
            });
            rule.into_iter().chain([button.into_any()])
        });
    view! {
        <div flex items_center preserve_focus>
            {..tools}
        </div>
    }
}

fn link_field(
    draft: ComposerDraft,
    prompt: LinkPrompt,
    field: FocusHandle,
    id: Option<String>,
) -> impl View {
    let close = move || {
        batch(|| {
            prompt.open.set(false);
            prompt.url.set(String::new());
        });
        field.focus();
    };
    let input = entry(prompt.url, prompt.focus, None, Some("Link"))
        .autofocus()
        .placeholder("Paste a link and press Enter", Role::TextMuted)
        .on_submit(move |typed| {
            let href = typed.trim();
            if !href.is_empty() {
                draft.link(href);
            }
            close();
        })
        .on_key_down(move |event| {
            if event.key == Key::Escape {
                close();
                event.stop_propagation();
            }
        })
        .when_some(id, Editable::test_id);
    view! {
        <div flex items_center gap=Space::X2 px=Space::X1>
            {Icon::new(IconName::Link, Role::TextMuted)}
            <div flex_1 min_w=0.0>{input}</div>
        </div>
    }
}

fn blank(doc: &Document) -> bool {
    doc.text()
        .chunks_in(0..doc.text().len_bytes())
        .all(|chunk| chunk.trim().is_empty())
}

fn trimmed(doc: Document, code_block: KindId) -> Document {
    let mut model = Editor::new(doc);
    let Ok(view) = model.attach(Selection::caret(0)) else {
        return model.document().clone();
    };
    let _ = model.edit(view, |tx| {
        let doc = tx.doc();
        let (text, len) = (doc.text().to_string(), doc.text().len_bytes());
        let end = text.trim_end().len();
        let start = (len - text.trim_start().len()).min(end);
        let (first, last) = (doc.block_containing(start)?, doc.block_containing(end)?);
        let start = if first.kind() == code_block {
            first.range().start
        } else {
            start
        };
        let end = if last.kind() == code_block {
            last.range().end
        } else {
            end
        };
        let (kind, attrs, depth) = (first.kind(), first.attrs(), first.depth());
        tx.replace(end..len, "")?;
        tx.replace(0..start, "")?;
        let head = tx
            .doc()
            .block_at(0)
            .ok_or(EditError::InvalidStructure)?
            .id();
        tx.retype(head, kind, attrs)?;
        tx.set_depth(head, depth)
    });
    model.document().clone()
}

const FIELD_MAX_HEIGHT: f32 = 6.0 * 20.0;
const MAX_MATCHES: usize = 50;
const INLINE_TOOLS: usize = 3;
const CODE_TINT: f32 = 0.04;
const INLINE_CODE_TINT: f32 = 0.07;
const PILL: BackgroundShape = BackgroundShape {
    radius: Radius::Inner.px(),
    outset: 2.0 * HAIRLINE,
};
