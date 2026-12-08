use super::editor::{EditTransaction, InputHints};
use super::events::On;
use super::layers::Slot;
use super::selection::{Origin, SelectionDrag, Unit, drag_range};
use super::{ElementId, TextData, Tree};
use crate::clipboard::{Clipboard, ClipboardMedia, ClipboardTarget, PasteRequest, Pasted};
use crate::compositor::ScrollState;
use crate::style::Dirty;
use crate::text::{
    Granularity, Movement, SpanStyle, TextLayout, TextRect, TextSelection, TextSystem, TextWrap,
    boundary,
};
use crate::ui::Wake;
use crate::view::Patch;
use rouge_editor::{
    ATOM_CHAR, AtomSpec, AttrValue, Attrs, Bias, BlockId, Document, EditError, Editor as Model,
    Fragment, HistoryMode, LineEnding, MarkSpec, Point as TextPoint, ReplicaId, Schema, Selection,
    SelectionGoal, SelectionRange, TransactionId, Update, ViewId,
};
use rouge_reactive::{Signal, batch};
use rouge_render::{Color, Point, Rect};
use std::mem::take;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

pub(crate) const CARET_WIDTH: f32 = 1.5;
const CARET_HALF_PERIOD: f64 = 0.5;
const CARET_IDLE: f64 = 10.0;

pub(crate) type TextHandler = Rc<dyn Fn(&str)>;
pub(crate) type MediaHandler = Rc<dyn Fn(ClipboardMedia)>;
pub(crate) type MarkStyle = Rc<dyn Fn(&MarkSpec, &Attrs) -> Option<SpanStyle>>;
pub(crate) type AtomStyle = Rc<dyn Fn(&AtomSpec, &Attrs) -> Option<SpanStyle>>;
pub(crate) type Spans = Vec<(Range<usize>, SpanStyle)>;

const PEER_COLORS: [u32; 6] = [
    0xf3_8b_a8, 0xa6_e3_a1, 0x89_b4_fa, 0xfa_b3_87, 0xcb_a6_f7, 0x94_e2_d5,
];

pub(crate) struct Copied {
    text: String,
    fragment: Fragment,
    schema: Arc<Schema>,
}

pub(crate) enum EditOp {
    Sync,
    Reset(String),
    Insert(String),
    Erase(Movement),
    Move(Movement, bool),
    SetSelection(TextSelection),
    SelectAll,
    Select(Range<usize>),
    Undo,
    Redo,
    Press {
        position: Point,
        target: Option<ElementId>,
        clicks: u32,
        extend: bool,
    },
    Drag,
    Compose {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    Copy,
    Cut,
    Paste,
    PasteText(String),
    Transact(EditTransaction),
}

#[derive(Clone, Copy)]
pub(crate) struct Link {
    pub view: ViewId,
    pub block: Option<BlockId>,
}

fn span_of(doc: &Document, block: Option<BlockId>) -> Option<Range<usize>> {
    match block {
        Some(block) => doc.block(block).ok().map(|block| block.range()),
        None => Some(0..doc.text().len_bytes()),
    }
}

pub(crate) enum Store {
    Shared(Signal<Model>),
    Owned(Box<Model>, Signal<String>),
}

pub(crate) struct Bound {
    pub store: Store,
    pub link: Link,
}

impl Bound {
    pub(crate) fn read<T>(&self, f: impl FnOnce(&Model, Link) -> T) -> Option<T> {
        match &self.store {
            Store::Shared(editor) => editor
                .is_alive()
                .then(|| editor.with_untracked(|model| f(model, self.link))),
            Store::Owned(model, _) => Some(f(model, self.link)),
        }
    }

    fn write<T>(&mut self, f: impl FnOnce(&mut Model, Link) -> T) -> Option<T> {
        let link = self.link;
        match &mut self.store {
            Store::Shared(editor) => editor.try_update(|model| f(model, link)),
            Store::Owned(model, _) => Some(f(model, link)),
        }
    }

    fn publish(&self, doc: &Document) {
        if let Store::Owned(_, value) = &self.store
            && value.is_alive()
        {
            let content = block_text(doc, self.link.block);
            batch(|| value.set_if_changed(content));
        }
    }
}

pub(crate) fn block_text(doc: &Document, block: Option<BlockId>) -> String {
    let span = span_of(doc, block);
    span.map_or_else(String::new, |span| doc.text_for_range(span).collect())
}

fn primary(model: &Model, view: ViewId) -> Option<SelectionRange> {
    Some(model.selection(view).ok()?.primary())
}

fn resolve(
    model: &Model,
    link: Link,
    held: SelectionRange,
) -> Option<(Range<usize>, SelectionRange)> {
    let doc = model.document();
    let span = span_of(doc, link.block)?;
    let inside = |at: usize| (span.start..=span.end).contains(&at);
    let at = |local: usize| doc.clip_offset(span.start + local.min(span.len()), Bias::Left);
    let selection = primary(model, link.view)
        .filter(|range| inside(range.anchor) && inside(range.head))
        .unwrap_or_else(|| held.map(at));
    Some((span, selection))
}

fn select(model: &mut Model, view: ViewId, wanted: SelectionRange) {
    if primary(model, view) != Some(wanted) {
        let _ = model.edit(view, |tx| {
            tx.select(Selection::new([wanted], 0)?);
            Ok(())
        });
    }
}

fn transact(
    model: &mut Model,
    link: Link,
    change: &EditTransaction,
    mode: HistoryMode,
    held: SelectionRange,
) -> Option<Update> {
    let clip = |doc: &Document, at: usize| {
        let span = span_of(doc, link.block).ok_or(EditError::InvalidRange)?;
        Ok::<_, EditError>(doc.clip_offset(at.clamp(span.start, span.end), Bias::Left))
    };
    let update = model.edit(link.view, |tx| {
        tx.history(mode);
        let (mut edits, mut caret) = (Vec::new(), None);
        for (range, with) in &change.replacements {
            let from = clip(tx.doc(), range.start)?;
            let to = clip(tx.doc(), range.end)?.max(from);
            if from == to && with.is_empty() {
                continue;
            }
            caret = Some(to);
            if to - from != with.len() || !tx.doc().contains_str_at(from, with) {
                edits.push((from..to, with.as_str()));
            }
        }
        if let (None, Some(caret)) = (change.selection, caret) {
            tx.select(Selection::caret(caret));
        }
        tx.edit(edits)?;
        if let Some(wanted) = change.selection.or(caret.is_none().then_some(held)) {
            let ends = (clip(tx.doc(), wanted.anchor)?, clip(tx.doc(), wanted.head)?);
            let range = SelectionRange::new(ends.0, ends.1).with_goal(wanted.goal);
            tx.select(Selection::new([range], 0)?);
        }
        Ok(())
    });
    update.ok()
}

fn reset(model: &mut Model, link: Link, next: &str) {
    let before = block_text(model.document(), link.block);
    if before == next {
        return;
    }
    let _ = model.edit(link.view, |tx| {
        tx.history(HistoryMode::Skip);
        let span = span_of(tx.doc(), link.block).ok_or(EditError::InvalidRange)?;
        let change = EditTransaction::between(&before, next);
        let at = |range: &Range<usize>| span.start + range.start..span.start + range.end;
        tx.edit(
            change
                .replacements
                .iter()
                .map(|(range, with)| (at(range), with)),
        )
    });
    model.clear_history();
}

fn rebase(
    mut change: EditTransaction,
    base: &Range<usize>,
    selected: &Range<usize>,
    multiline: bool,
) -> EditTransaction {
    let at = |offset: usize| base.start.saturating_add(offset);
    let within = |at: usize| at.clamp(base.start, base.end) - base.start;
    let clamped = within(selected.start)..within(selected.end);
    let outside = selected.start < base.start || selected.end > base.end;
    for (range, with) in &mut change.replacements {
        *with = sanitize(take(with), multiline);
        *range = if outside && *range == clamped {
            selected.clone()
        } else {
            at(range.start)..at(range.end)
        };
    }
    change.selection = change.selection.map(|range| range.map(at));
    change.marked = change.marked.map(|range| at(range.start)..at(range.end));
    change
}

fn sanitize(text: String, multiline: bool) -> String {
    let keep = |c: &char| !c.is_control() || (multiline && matches!(c, '\n' | '\t'));
    let text = if multiline {
        LineEnding::normalize(&text).into_owned()
    } else {
        text.replace(['\r', '\n'], " ")
    };
    text.chars().filter(keep).collect()
}

enum Travel {
    Undo,
    Redo,
    Cancel,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Shown {
    pub range: Range<usize>,
    pub trailing_break: bool,
    pub head: Option<usize>,
    pub upstream: bool,
}

impl Shown {
    fn of(span: &Range<usize>, selection: SelectionRange, upstream: bool) -> Option<Self> {
        let (head, Range { start, end }) = (selection.head, selection.range());
        if end < span.start || start > span.end {
            return None;
        }
        let local = |at: usize| at.clamp(span.start, span.end) - span.start;
        Some(Shown {
            range: local(start)..local(end),
            trailing_break: start < end && end > span.end,
            head: (span.start..=span.end).contains(&head).then(|| local(head)),
            upstream,
        })
    }

    pub(super) fn ends(&self) -> (usize, usize) {
        let head = self.head.unwrap_or(self.range.end);
        let anchor = if head == self.range.start {
            self.range.end
        } else {
            self.range.start
        };
        (anchor, head)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Pulled {
    Same,
    Paint,
    Layout,
    Content,
}

#[derive(Default)]
pub(crate) struct Leaf {
    pub scope: Option<ElementId>,
    pub block: Option<BlockId>,
    pub rows: Option<(usize, usize)>,
    pub spans: Spans,
    pub(super) shown: Option<Shown>,
    pub(super) compose: Option<Range<usize>>,
    pub(super) peers: Vec<(Shown, Color)>,
    pub(super) scroll: Point,
    marks: Spans,
    synced: Option<Document>,
}

impl Leaf {
    pub(crate) fn new(
        scope: Option<ElementId>,
        block: Option<BlockId>,
        rows: Option<(usize, usize)>,
    ) -> Self {
        Leaf {
            scope,
            block,
            rows,
            ..Leaf::default()
        }
    }

    pub(super) fn set_spans(&mut self, spans: Spans) -> Spans {
        self.spans = spans;
        self.styled_spans()
    }

    fn styled_spans(&self) -> Spans {
        self.marks.iter().chain(&self.spans).cloned().collect()
    }
}

impl TextData {
    pub(super) fn field(&self) -> Option<&Leaf> {
        self.edit.as_deref().filter(|leaf| leaf.scope.is_none())
    }

    pub(super) fn shown(&self, layout: &TextLayout) -> Option<TextSelection> {
        let (anchor, head) = self.edit.as_ref()?.shown.as_ref()?.ends();
        Some(layout.select(
            boundary(&self.content, anchor),
            boundary(&self.content, head),
        ))
    }

    pub(super) fn caret(&self, layout: &TextLayout) -> Option<TextSelection> {
        let shown = self.edit.as_ref()?.shown.as_ref()?;
        Some(layout.caret_at(boundary(&self.content, shown.head?), shown.upstream))
    }

    fn pull(
        &mut self,
        model: &Model,
        styles: (Option<&MarkStyle>, Option<&AtomStyle>),
        selection: SelectionRange,
        upstream: bool,
        compose: Option<&Range<usize>>,
    ) -> Pulled {
        let doc = model.document();
        let Some(leaf) = self.edit.as_deref_mut() else {
            return Pulled::Same;
        };
        let Some(span) = span_of(doc, leaf.block) else {
            return Pulled::Same;
        };
        let mut pulled = Pulled::Same;
        let behind = |synced: &Document| !synced.same_snapshot(doc);
        if leaf.synced.as_ref().is_none_or(behind) {
            if !doc.text().eq_str_in(span.clone(), &self.content) {
                self.content = doc.text().chunks_in(span.clone()).collect();
                pulled = Pulled::Content;
            }
            let marks = mark_spans(doc, &span, styles);
            if marks != leaf.marks {
                leaf.marks = marks;
                self.style.spans = leaf.styled_spans();
                pulled = pulled.max(Pulled::Layout);
            }
            leaf.synced = Some(doc.clone());
        }
        if pulled >= Pulled::Layout {
            self.layout = None;
        }
        let shown = Shown::of(&span, selection, upstream);
        let compose = compose.and_then(|compose| {
            let (from, to) = (compose.start.max(span.start), compose.end.min(span.end));
            (from < to).then(|| from - span.start..to - span.start)
        });
        let peers = peer_carets(model, &span);
        if (&leaf.shown, &leaf.compose, &leaf.peers) != (&shown, &compose, &peers) {
            (leaf.shown, leaf.compose, leaf.peers) = (shown, compose, peers);
            pulled = pulled.max(Pulled::Paint);
        }
        pulled
    }

    pub(super) fn scroll_to_caret(&mut self) -> bool {
        if self.edit.as_ref().is_none_or(|leaf| leaf.scope.is_some()) {
            return false;
        }
        let Some(layout) = &self.layout else {
            return false;
        };
        let Some(caret) = self.caret(layout) else {
            return false;
        };
        let caret = layout.caret(caret, CARET_WIDTH);
        let (width, height) = layout.size();
        let size = self.content_size;
        let viewport = (size.width - CARET_WIDTH).max(0.0);
        let multiline = self.style.wrap == TextWrap::Wrap;
        let Some(leaf) = self.edit.as_deref_mut() else {
            return false;
        };
        let previous = leaf.scroll;
        if multiline {
            let bottom = caret.y + caret.height;
            let limit = (height.max(bottom) - size.height).max(0.0);
            let y = leaf.scroll.y.max(bottom - size.height).min(caret.y);
            leaf.scroll.y = y.clamp(0.0, limit);
        } else {
            let x = leaf.scroll.x.max(caret.x - viewport).min(caret.x);
            leaf.scroll.x = x.clamp(0.0, (width - viewport).max(0.0));
        }
        leaf.scroll != previous
    }
}

#[derive(Default)]
#[expect(clippy::struct_excessive_bools)]
pub(crate) struct EditScope {
    pub bound: Option<Bound>,
    pub blocks: bool,
    pub multiline: bool,
    pub hints: InputHints,
    pub selection_signal: Option<Signal<Range<usize>>>,
    pub selection_color: Option<Color>,
    pub caret_color: Option<Color>,
    pub on_paste: Option<MediaHandler>,
    pub mark_style: Option<MarkStyle>,
    pub atom_style: Option<AtomStyle>,
    pub(super) caret_hidden: bool,
    pub(super) activity: f64,
    compose: Option<Range<usize>>,
    composition: Option<(Document, TransactionId)>,
    held: SelectionRange,
    upstream: Option<usize>,
    typing: bool,
    revealing: bool,
}

impl EditScope {
    pub(super) fn clear_history(&mut self) {
        self.composition = None;
        self.compose = None;
        self.typing = false;
    }

    pub(super) fn selection_range(&self) -> Range<usize> {
        self.held.range()
    }

    pub(super) fn collapsed(&self) -> bool {
        self.held.is_caret()
    }

    fn restore(&mut self, previous: EditScope, same_content: bool) {
        let held = previous.held;
        self.held = held;
        let Some(bound) = &mut self.bound else { return };
        if same_content {
            (self.compose, self.composition) = (previous.compose, previous.composition);
            if let (Store::Owned(model, _), Some(old)) = (&mut bound.store, previous.bound)
                && let Store::Owned(carried, _) = old.store
            {
                *model = carried;
                bound.link = old.link;
            }
        }
        bound.write(|model, link| {
            if let Some((span, _)) = resolve(model, link, held) {
                let doc = model.document();
                let at = |local: usize| doc.clip_offset(span.start + local, Bias::Left);
                let wanted = held.map(|local| at(local).min(span.end));
                select(model, link.view, wanted);
            }
        });
    }
}

impl EditTransaction {
    fn types_at(&self, caret: usize) -> bool {
        self.marked.is_none()
            && self.selection.is_none_or(|range| range.is_caret())
            && matches!(
                self.replacements.as_slice(),
                [(range, with)] if range.is_empty()
                    && range.start == caret
                    && !with.is_empty()
                    && !with.contains('\n')
            )
    }

    fn touches(&self) -> bool {
        let replaces =
            |(range, with): &(Range<usize>, String)| !range.is_empty() || !with.is_empty();
        self.selection.is_some() || self.marked.is_some() || self.replacements.iter().any(replaces)
    }
}

type Synced = (Document, Range<usize>, SelectionRange);

struct Hit {
    leaf: ElementId,
    offset: usize,
    upstream: bool,
    word: (usize, usize),
    line: (usize, usize),
}

impl Hit {
    fn span(&self, unit: Unit) -> (usize, usize) {
        match unit {
            Unit::Caret => (self.offset, self.offset),
            Unit::Word => self.word,
            Unit::Leaf => self.line,
        }
    }
}

impl Tree {
    fn scope(&self, id: ElementId) -> Option<&EditScope> {
        self.elements.get(id)?.edit_scope()
    }

    fn scope_mut(&mut self, id: ElementId) -> Option<&mut EditScope> {
        self.elements.get_mut(id)?.edit_scope_mut()
    }

    pub(super) fn edit_leaves(&self, scope: ElementId) -> Vec<(ElementId, bool)> {
        let mut leaves = Vec::new();
        let mut pending = vec![(scope, true)];
        while let Some((id, visible)) = pending.pop() {
            let Some(element) = self.elements.get(id) else {
                continue;
            };
            if id != scope && (element.flags.unselectable || element.edit_scope().is_some()) {
                continue;
            }
            let visible = visible && !element.unseen();
            let leaf = element.kind.text().and_then(|text| text.edit.as_ref());
            if leaf.is_some_and(|leaf| leaf.scope.unwrap_or(id) == scope) {
                leaves.push((id, visible));
            }
            pending.extend(element.children.iter().rev().map(|child| (*child, visible)));
        }
        leaves
    }

    fn leaf_at(
        &self,
        scope: ElementId,
        doc: &Document,
        at: usize,
    ) -> Option<(ElementId, Range<usize>)> {
        self.edit_leaves(scope).into_iter().find_map(|(leaf, _)| {
            let span = self.leaf_span(leaf, doc)?;
            (span.start..=span.end)
                .contains(&at)
                .then_some((leaf, span))
        })
    }

    fn leaf_span(&self, leaf: ElementId, doc: &Document) -> Option<Range<usize>> {
        let text = self.elements.get(leaf)?.kind.text()?;
        span_of(doc, text.edit.as_ref()?.block)
    }

    pub(super) fn head_leaf(&self, scope: ElementId) -> Option<ElementId> {
        let leaves = self.edit_leaves(scope).into_iter();
        leaves.map(|(leaf, _)| leaf).find(|leaf| {
            let text = self.elements[*leaf].kind.text();
            let shown = text.and_then(|text| text.edit.as_ref()?.shown.as_ref());
            shown.is_some_and(|shown| shown.head.is_some())
        })
    }

    fn caret_rect(&self, scope: ElementId) -> Option<Rect> {
        let leaf = self.head_leaf(scope)?;
        let text = self.elements.get(leaf)?.kind.text()?;
        let layout = text.layout.as_ref()?;
        let caret = layout.caret(text.caret(layout)?, CARET_WIDTH);
        Some(self.text_rect(leaf, text, caret))
    }

    fn laid_out(&mut self, leaf: ElementId, system: &mut TextSystem) -> Option<&TextData> {
        let text = self.elements.get_mut(leaf)?.kind.text_mut()?;
        let width = text.wrap_width;
        text.laid_out(system, width);
        Some(text)
    }

    fn edit_hit(
        &mut self,
        scope: ElementId,
        doc: &Document,
        position: Point,
        target: Option<ElementId>,
        system: &mut TextSystem,
    ) -> Option<Hit> {
        let leaves = self.edit_leaves(scope).into_iter();
        let visible = leaves.filter(|(_, visible)| *visible);
        let leaf = self.nearest(visible.map(|(leaf, _)| (leaf, leaf)), position, target)?;
        let span = self.leaf_span(leaf, doc)?;
        let local = self.to_local(leaf, position);
        let text = self.laid_out(leaf, system)?;
        let (layout, local) = (text.layout.as_ref()?, local - text.offset());
        let at = |granularity| layout.select_at(local.x, local.y, granularity);
        let within = |offset: usize| span.start + offset.min(span.len());
        let ends = |range: Range<usize>| (within(range.start), within(range.end));
        let caret = at(Granularity::Caret);
        Some(Hit {
            leaf,
            offset: within(caret.focus()),
            upstream: caret.upstream(),
            word: ends(at(Granularity::Word).range()),
            line: ends(at(Granularity::Line).range()),
        })
    }

    fn hit_line(
        &mut self,
        (leaf, span): (ElementId, &Range<usize>),
        x: f32,
        y: impl FnOnce(&TextLayout) -> f32,
        system: &mut TextSystem,
    ) -> Option<(usize, bool)> {
        let x = self.to_local(leaf, Point::new(x, 0.0)).x;
        let text = self.laid_out(leaf, system)?;
        let layout = text.layout.as_ref()?;
        let hit = layout.select_at(x - text.offset().x, y(layout), Granularity::Caret);
        Some((span.start + hit.focus().min(span.len()), hit.upstream()))
    }

    fn step(
        &mut self,
        scope: ElementId,
        doc: &Document,
        limit: &Range<usize>,
        (head, movement): (usize, Movement),
        goal: &mut SelectionGoal,
        system: &mut TextSystem,
    ) -> Option<(usize, bool)> {
        let up = match movement {
            Movement::Start => return Some((limit.start, false)),
            Movement::End => return Some((limit.end, false)),
            Movement::PageUp | Movement::PageDown => {
                let up = movement == Movement::PageUp;
                return self.page(scope, doc, limit, (head, up), goal, system);
            }
            movement => movement == Movement::Up,
        };
        let (leaf, span) = self.leaf_at(scope, doc, head)?;
        let upstream = self.scope(scope)?.upstream == Some(head);
        let local = head - span.start;
        let text = self.laid_out(leaf, system)?;
        let layout = text.layout.as_ref()?;
        let from = layout.caret_at(boundary(&text.content, local), upstream);
        let moved = layout.move_selection(from, movement, false);
        let (before, after) = (
            layout.caret(from, CARET_WIDTH),
            layout.caret(moved, CARET_WIDTH),
        );
        let landed = (span.start + moved.focus().min(span.len()), moved.upstream());
        match movement {
            Movement::Left | Movement::WordLeft if local == 0 => {
                return Some((head.saturating_sub(1).max(limit.start), false));
            }
            Movement::Right | Movement::WordRight if local == span.len() => {
                return Some(((head + 1).min(limit.end), false));
            }
            Movement::Up | Movement::Down => {}
            _ => return Some(landed),
        }
        let x = self.goal_x(leaf, before, goal)?;
        if (after.y - before.y).abs() > 0.5 {
            let line = self.hit_line((leaf, &span), x, |_| after.y + 1.0, system);
            return line.or(Some(landed));
        }
        let edge = if up { limit.start } else { limit.end };
        let next = if up {
            span.start.checked_sub(1)
        } else {
            Some(span.end + 1)
        };
        let Some(next) = next.filter(|next| limit.contains(next) || *next == limit.end) else {
            return Some((edge, false));
        };
        let Some((leaf, span)) = self.leaf_at(scope, doc, next) else {
            return Some((next, false));
        };
        let y = |layout: &TextLayout| {
            let mut tops = layout.line_tops();
            let top = if up { tops.last() } else { tops.next() };
            top.unwrap_or(0.0) + 1.0
        };
        let line = self.hit_line((leaf, &span), x, y, system);
        line.or(Some((next, false)))
    }

    fn page(
        &mut self,
        scope: ElementId,
        doc: &Document,
        limit: &Range<usize>,
        (head, up): (usize, bool),
        goal: &mut SelectionGoal,
        system: &mut TextSystem,
    ) -> Option<(usize, bool)> {
        let (leaf, span) = self.leaf_at(scope, doc, head)?;
        let upstream = self.scope(scope)?.upstream == Some(head);
        let caret = self.leaf_caret(leaf, &span, head, upstream, system)?;
        let x = self.goal_x(leaf, caret, goal)?;
        let text = self.laid_out(leaf, system)?;
        let (height, fallback) = (text.layout.as_ref()?.size().1, text.content_size.height);
        let scroller = self.scroller(leaf);
        let viewport = scroller.map_or(fallback, |(_, state)| state.extent.viewport.height);
        let pitch = caret.height.max(1.0);
        let rows = ((viewport / pitch).floor() as usize).max(1);
        let travel = rows as f32 * pitch * if up { -1.0 } else { 1.0 };
        if let Some((scroller, state)) = scroller {
            let target = state.extent.clamp(state.offset + Point::new(0.0, travel));
            self.scroll_to(scroller, target, false);
        }
        let within = caret.y + travel;
        if (0.0..height).contains(&within) {
            let hit = self.hit_line((leaf, &span), x, |_| within + 1.0, system);
            return hit.or(Some((head, upstream)));
        }
        let at = doc.offset_to_point(head);
        let (first, last) = (
            doc.offset_to_point(limit.start),
            doc.offset_to_point(limit.end),
        );
        let line = if up {
            at.line.saturating_sub(rows).max(first.line)
        } else {
            at.line.saturating_add(rows).min(last.line)
        };
        let edge = if up { limit.start } else { limit.end };
        if line == at.line {
            return Some((edge, false));
        }
        let start = doc.clip_offset(TextPoint::new(line, 0), Bias::Left);
        if let Some((leaf, span)) = self.leaf_at(scope, doc, start) {
            let y = self.leaf_caret(leaf, &span, start, false, system)?.y + 1.0;
            if let Some(hit) = self.hit_line((leaf, &span), x, |_| y, system) {
                return Some(hit);
            }
        }
        let column = doc.clip_offset(TextPoint::new(line, at.column), Bias::Left);
        Some((column.clamp(limit.start, limit.end), false))
    }

    fn leaf_caret(
        &mut self,
        leaf: ElementId,
        span: &Range<usize>,
        at: usize,
        upstream: bool,
        system: &mut TextSystem,
    ) -> Option<TextRect> {
        let text = self.laid_out(leaf, system)?;
        let layout = text.layout.as_ref()?;
        let caret = layout.caret_at(boundary(&text.content, at - span.start), upstream);
        Some(layout.caret(caret, CARET_WIDTH))
    }

    fn goal_x(&self, leaf: ElementId, caret: TextRect, goal: &mut SelectionGoal) -> Option<f32> {
        let x = if let Some(x) = goal.horizontal_position() {
            x
        } else {
            let text = self.elements[leaf].kind.text()?;
            self.text_rect(leaf, text, caret).origin.x
        };
        *goal = SelectionGoal::HorizontalPosition(x);
        Some(x)
    }

    fn scroller(&self, leaf: ElementId) -> Option<(ElementId, ScrollState)> {
        self.chain(leaf).into_iter().rev().skip(1).find_map(|id| {
            let layer = self.layer_id(id, Slot::Content)?;
            Some((id, self.layers.read().scroll(layer, self.now())?))
        })
    }

    pub(crate) fn rebind_leaf(&mut self, id: ElementId, block: BlockId) {
        let text = self.elements.get_mut(id).and_then(|e| e.kind.text_mut());
        let Some(leaf) = text.and_then(|text| text.edit.as_deref_mut()) else {
            return;
        };
        if leaf.block == Some(block) {
            return;
        }
        (leaf.block, leaf.synced) = (Some(block), None);
        if let Some(scope) = leaf.scope {
            self.queue.push(Patch::Edit(scope, EditOp::Sync));
        }
    }

    fn sync_edit(&mut self, id: ElementId, bound: &Bound, local: bool) -> Option<Synced> {
        let scope = self.scope(id)?;
        let (marks, atoms) = (scope.mark_style.clone(), scope.atom_style.clone());
        let compose = scope.compose.clone();
        let (held, affinity, signal) = (scope.held, scope.upstream, scope.selection_signal);
        let leaves = self.edit_leaves(id);
        let (synced, pulls) = bound.read(|model, link| {
            let (limit, selection) = resolve(model, link, held)?;
            let upstream = affinity == Some(selection.head);
            let pull = |(leaf, _): &(ElementId, bool)| {
                let text = self.elements.get_mut(*leaf)?.kind.text_mut()?;
                let styles = (marks.as_ref(), atoms.as_ref());
                let pulled = text.pull(model, styles, selection, upstream, compose.as_ref());
                Some((*leaf, pulled))
            };
            let pulls: Vec<_> = leaves.iter().filter_map(pull).collect();
            Some(((model.document().clone(), limit, selection), pulls))
        })??;
        let mut changed = false;
        for (leaf, pulled) in pulls {
            match pulled {
                Pulled::Same => continue,
                Pulled::Paint => self.mark_element(leaf, Dirty::Paint),
                Pulled::Layout | Pulled::Content => {
                    self.invalidate_layout(leaf);
                    self.mark_element(leaf, Dirty::Layout);
                }
            }
            changed |= pulled == Pulled::Content;
            self.mark_access(leaf);
        }
        let (start, selection) = (synced.1.start, synced.2);
        let scope = self.scope_mut(id)?;
        scope.held = selection.map(|at| at - start);
        if changed && !local {
            let composed = scope.compose.is_some();
            scope.clear_history();
            if composed {
                return self.sync_edit(id, bound, true);
            }
        }
        let range = scope.selection_range();
        if changed {
            bound.publish(&synced.0);
            self.mark_access(id);
            if self.focused == Some(id) {
                Rc::make_mut(&mut self.clipboard_target);
            }
        }
        if let Some(signal) = signal.filter(Signal::is_alive) {
            signal.set_if_changed(range);
        }
        Some(synced)
    }

    fn mark_revealing(&mut self, id: ElementId) {
        let Some(scope) = self.scope_mut(id) else {
            return;
        };
        scope.revealing = true;
        if !self.revealing_edits.contains(&id) {
            self.revealing_edits.push(id);
        }
    }

    fn settle(&mut self, id: ElementId, reveal: bool, system: &mut TextSystem) {
        let head = self.head_leaf(id);
        let Some(scope) = self.scope_mut(id) else {
            return;
        };
        let reveal = reveal || take(&mut scope.revealing);
        let Some(leaf) = head else {
            if reveal {
                self.mark_revealing(id);
            }
            return;
        };
        let Some(text) = self.elements[leaf].kind.text_mut() else {
            return;
        };
        let width = text.wrap_width;
        text.laid_out(system, width);
        if text.scroll_to_caret() {
            self.mark_access(leaf);
        }
        self.mark_element(leaf, Dirty::Paint);
        if reveal {
            if self.dirty.needs_layout() {
                self.mark_revealing(id);
            } else {
                self.reveal_with(leaf, |tree| tree.caret_rect(id));
            }
        }
    }

    pub(super) fn reveal_edits(&mut self) {
        if self.revealing_edits.is_empty() {
            return;
        }
        for id in take(&mut self.revealing_edits) {
            if !self
                .elements
                .get(id)
                .and_then(|element| element.edit_scope())
                .is_some_and(|scope| scope.revealing)
            {
                continue;
            }
            let Some(leaf) = self.head_leaf(id) else {
                self.revealing_edits.push(id);
                continue;
            };
            if let Some(scope) = self.scope_mut(id) {
                scope.revealing = false;
            }
            self.reveal_with(leaf, |tree| tree.caret_rect(id));
        }
    }

    fn with_bound(&mut self, id: ElementId, f: impl FnOnce(&mut Self, &mut Bound)) {
        let Some(mut bound) = self.scope_mut(id).and_then(|scope| scope.bound.take()) else {
            return;
        };
        f(self, &mut bound);
        if let Some(scope) = self.scope_mut(id) {
            scope.bound = Some(bound);
        }
    }

    pub(crate) fn edit(&mut self, id: ElementId, op: EditOp, system: &mut TextSystem) {
        self.with_bound(id, |tree, bound| tree.apply(id, bound, op, system));
    }

    pub(super) fn restore_edit(&mut self, id: ElementId, previous: EditScope, same: bool) {
        if let Some(scope) = self.scope_mut(id) {
            scope.restore(previous, same);
        }
        self.with_bound(id, |tree, bound| {
            tree.sync_edit(id, bound, true);
        });
    }

    fn apply(&mut self, id: ElementId, bound: &mut Bound, op: EditOp, system: &mut TextSystem) {
        match &op {
            EditOp::Paste => {
                let request = PasteRequest {
                    element: id,
                    target: ClipboardTarget(self.clipboard_target.clone()),
                    media: self.scope(id).is_some_and(|scope| scope.on_paste.is_some()),
                    queue: self.queue.clone(),
                };
                return self.clipboard.read(request);
            }
            EditOp::Reset(next) => {
                bound.write(|model, link| reset(model, link, next));
            }
            _ => {}
        }
        let Some((doc, limit, selection)) = self.sync_edit(id, bound, false) else {
            return;
        };
        let (anchor, head, range) = (selection.anchor, selection.head, selection.range());
        let idle = match &op {
            EditOp::Sync | EditOp::Reset(_) => true,
            EditOp::Select(next) => *next == (range.start - limit.start..range.end - limit.start),
            EditOp::Compose { text, .. } if text.is_empty() => self
                .scope(id)
                .is_some_and(|scope| scope.composition.is_none()),
            _ => false,
        };
        if idle {
            return self.settle(id, false, system);
        }
        let (time, focused) = (self.time, self.focused == Some(id));
        let Some(scope) = self.scope_mut(id) else {
            return;
        };
        if time - scope.activity > 1.0 {
            scope.typing = false;
        }
        (scope.activity, scope.caret_hidden, scope.revealing) = (time, false, false);
        let (multiline, atom_style) = (scope.multiline, scope.atom_style.clone());
        let (composing, composed) = (scope.composition.is_some(), scope.compose.is_some());
        let composition = scope
            .composition
            .as_ref()
            .map(|(_, transaction)| *transaction);
        let was_typing = scope.typing;
        let target = scope.compose.clone().unwrap_or(range.clone());
        if focused {
            Rc::make_mut(&mut self.clipboard_target);
        }
        let head_leaf = self.leaf_at(id, &doc, head);
        let base = head_leaf.map_or(limit.clone(), |(_, span)| span);
        let clip = |at: usize| {
            let at = at.clamp(limit.start, limit.end);
            doc.text().clip_offset(at, Bias::Left)
        };
        let erase = |range: Range<usize>| {
            (!range.is_empty()).then(|| EditTransaction::new().replace(range, ""))
        };
        let (mut travel, mut change, mut next) = (None, None, None::<SelectionRange>);
        let (mut upstream, mut pointer) = (false, false);
        let ends = |(anchor, head): (usize, usize)| SelectionRange::new(anchor, head);
        match op {
            EditOp::Sync | EditOp::Reset(_) | EditOp::Paste => {}
            EditOp::Undo => travel = Some(Travel::Undo),
            EditOp::Redo => travel = Some(Travel::Redo),
            EditOp::Compose { text, .. } if text.is_empty() => travel = Some(Travel::Cancel),
            EditOp::SelectAll => next = Some(ends((limit.start, limit.end))),
            EditOp::Select(range) => {
                let at = |local: usize| clip(limit.start.saturating_add(local));
                next = Some(ends((at(range.start), at(range.end))));
            }
            EditOp::SetSelection(selection) => {
                let at = |local: usize| clip(base.start + local.min(base.len()));
                next = Some(ends((at(selection.anchor()), at(selection.focus()))));
            }
            EditOp::Move(Movement::Left, false) if anchor != head => {
                next = Some(SelectionRange::caret(range.start));
            }
            EditOp::Move(Movement::Right, false) if anchor != head => {
                next = Some(SelectionRange::caret(range.end));
            }
            EditOp::Move(movement, extend) => {
                let mut goal = if movement.is_vertical() {
                    selection.goal
                } else {
                    SelectionGoal::None
                };
                let stepped = self.step(id, &doc, &limit, (head, movement), &mut goal, system);
                let to;
                (to, upstream) = stepped.unwrap_or((head, false));
                next = Some(ends((if extend { anchor } else { to }, to)).with_goal(goal));
            }
            EditOp::Press {
                position,
                target,
                clicks,
                extend,
            } => {
                pointer = true;
                if let Some(hit) = self.edit_hit(id, &doc, position, target, system) {
                    let unit = Unit::of(clicks, extend);
                    let origin = if extend {
                        (anchor, anchor)
                    } else {
                        hit.span(unit)
                    };
                    let scroller = self.scroll_ancestor(hit.leaf);
                    let drag =
                        SelectionDrag::new(id, scroller, position, unit, Origin::Edit(origin));
                    self.selection_drag = Some(drag);
                    upstream = hit.upstream;
                    next = Some(ends(drag_range(origin, hit.offset, hit.span(unit))));
                }
            }
            EditOp::Drag => {
                pointer = true;
                if let Some(drag) = self.selection_drag
                    && let Origin::Edit(origin) = drag.origin
                    && let Some(hit) = self.edit_hit(id, &doc, drag.position, None, system)
                {
                    upstream = hit.upstream;
                    next = Some(ends(drag_range(origin, hit.offset, hit.span(drag.unit))));
                }
            }
            EditOp::Copy | EditOp::Cut if range.is_empty() => {}
            EditOp::Copy | EditOp::Cut => {
                let copied = shown_text(&doc, range.clone(), atom_style.as_ref());
                self.clipboard.write(&copied);
                self.copied = rich(bound)
                    .then(|| doc.slice(range.clone()).ok())
                    .flatten()
                    .map(|fragment| Copied {
                        text: copied,
                        fragment,
                        schema: doc.schema().clone(),
                    });
                if matches!(op, EditOp::Cut) {
                    change = erase(range.clone());
                }
            }
            EditOp::Erase(_) if !range.is_empty() => change = erase(range.clone()),
            EditOp::Erase(movement) => {
                let mut goal = SelectionGoal::None;
                let stepped = self.step(id, &doc, &limit, (head, movement), &mut goal, system);
                let to = stepped.map_or(head, |(to, _)| to);
                change = erase(head.min(to)..head.max(to));
            }
            EditOp::Insert(text) => {
                change = Some(EditTransaction::new().replace(target, sanitize(text, multiline)));
            }
            EditOp::PasteText(text)
                if rich(bound)
                    && self.copied.as_ref().is_some_and(|copied| {
                        copied.text == text && Arc::ptr_eq(&copied.schema, doc.schema())
                    }) =>
            {
                let fragment = self.copied.as_ref().map(|copied| copied.fragment.clone());
                if let Some(fragment) = fragment {
                    let pasted = bound
                        .write(|model, link| paste(model, link.view, range.clone(), &fragment))
                        .flatten();
                    if pasted.is_some() {
                        self.sync_edit(id, bound, true);
                    }
                }
                return self.settle(id, true, system);
            }
            EditOp::PasteText(text) => {
                change = Some(sanitize(text, multiline))
                    .filter(|text| !text.is_empty())
                    .map(|text| EditTransaction::new().replace(range.clone(), text));
            }
            EditOp::Compose { text, cursor } => {
                let text = sanitize(text, multiline);
                let end = cursor.map_or(text.len(), |(_, end)| boundary(&text, end));
                let (caret, marked) = (target.start + end, target.start..target.start + text.len());
                change = Some(
                    EditTransaction::new()
                        .replace(target, text)
                        .mark(marked)
                        .select(caret, caret),
                );
            }
            EditOp::Transact(transaction) => {
                change = Some(rebase(transaction, &base, &range, multiline));
            }
        }
        if let Some(travel) = travel {
            let moved = bound.write(|model, link| match travel {
                Travel::Undo => model.undo(link.view).is_some(),
                Travel::Redo => model.redo(link.view).is_some(),
                Travel::Cancel => composition.and_then(|id| model.rollback(id)).is_some(),
            });
            if moved == Some(true) {
                if let Some(scope) = self.scope_mut(id) {
                    scope.clear_history();
                }
                self.sync_edit(id, bound, false);
            }
            return self.settle(id, true, system);
        }
        let Some(change) = change else {
            let wanted = next.unwrap_or(SelectionRange::new(anchor, head));
            if let Some(scope) = self.scope_mut(id) {
                scope.typing = false;
                scope.upstream = upstream.then_some(wanted.head);
            }
            bound.write(|model, link| select(model, link.view, wanted));
            self.sync_edit(id, bound, true);
            return self.settle(id, !pointer, system);
        };
        let typing = !composed && anchor == head && change.types_at(head);
        let (marking, touches) = (change.marked.is_some(), change.touches());
        let mode = if (composing && touches) || (typing && was_typing) {
            HistoryMode::Merge
        } else {
            HistoryMode::Separate
        };
        let update = bound
            .write(|model, link| transact(model, link, &change, mode, selection))
            .flatten();
        let mut commit = None;
        if let Some(update) = update {
            if let Some(scope) = self.scope_mut(id) {
                let edited = !update.patch().is_empty();
                if edited && marking && !composing {
                    scope.composition = update.transaction().map(|id| (doc, id));
                }
                if touches {
                    scope.compose = change.marked.filter(|range| range.start < range.end);
                    commit = scope.composition.take_if(|_| !marking);
                }
            }
            self.sync_edit(id, bound, true);
        }
        if let Some((before, transaction)) = &commit {
            let block = bound.link.block;
            bound.write(|model, link| {
                let wanted = primary(model, link.view);
                if same_text(model.document(), before, block)
                    && model.rollback(*transaction).is_some()
                    && let Some(wanted) = wanted
                {
                    select(model, link.view, wanted);
                }
            });
            self.sync_edit(id, bound, true);
        }
        if let Some(scope) = self.scope_mut(id) {
            scope.typing = typing && commit.is_none();
            scope.upstream = None;
        }
        self.settle(id, true, system);
    }

    pub(crate) fn press_edit(
        &mut self,
        path: &[ElementId],
        position: Point,
        clicks: u32,
        extend: bool,
        system: &mut TextSystem,
    ) {
        let Some(depth) = path.iter().rposition(|id| self.scope(*id).is_some()) else {
            return;
        };
        let scope = path[depth];
        let claimed = path[depth + 1..].iter().any(|id| {
            self.elements.get(*id).is_some_and(|element| {
                element.flags.unselectable
                    || element.disabled()
                    || !element.listeners(On::Drag).is_empty()
                    || !element.listeners(On::Click).is_empty()
                    || element
                        .extras()
                        .is_some_and(|extras| extras.focus.is_some())
            })
        });
        let captured = self.capture.as_ref();
        if claimed
            || self.is_disabled(scope)
            || captured.is_some_and(|path| path.last() != Some(&scope))
        {
            return;
        }
        let op = EditOp::Press {
            position,
            target: path.last().copied(),
            clicks,
            extend,
        };
        self.edit(scope, op, system);
    }

    pub(crate) fn caret_wake(&self, now: f64) -> Wake {
        let Some(scope) = self.focused.and_then(|id| self.scope(id)) else {
            return Wake::Idle;
        };
        let elapsed = (now - scope.activity).max(0.0);
        if caret_visible(elapsed) == scope.caret_hidden {
            return Wake::Now;
        }
        if elapsed >= CARET_IDLE {
            return Wake::Idle;
        }
        let next = (caret_phase(elapsed) + 1) as f64 * CARET_HALF_PERIOD;
        Wake::At(scope.activity + next.min(CARET_IDLE))
    }

    pub(crate) fn tick_caret(&mut self, now: f64) {
        self.time = now;
        let Some(id) = self.focused else { return };
        let Some(scope) = self.scope_mut(id) else {
            return;
        };
        let hidden = !caret_visible((now - scope.activity).max(0.0));
        if scope.caret_hidden != hidden {
            scope.caret_hidden = hidden;
            if let Some(leaf) = self.head_leaf(id) {
                self.mark_element(leaf, Dirty::Paint);
            }
        }
    }

    pub(crate) fn is_composing(&self) -> bool {
        let scope = self.focused.and_then(|id| self.scope(id));
        scope.is_some_and(|scope| scope.composition.is_some())
    }

    pub(crate) fn paste(
        &mut self,
        id: ElementId,
        target: &ClipboardTarget,
        pasted: Pasted,
        system: &mut TextSystem,
    ) {
        if self.focused != Some(id)
            || self.is_composing()
            || !Rc::ptr_eq(&self.clipboard_target, &target.0)
        {
            return;
        }
        match pasted {
            Pasted::Text(text) => self.edit(id, EditOp::PasteText(text), system),
            Pasted::Media(media) => {
                let on_paste = self.scope(id).and_then(|scope| scope.on_paste.clone());
                if let Some(on_paste) = on_paste {
                    batch(|| on_paste(media));
                }
            }
        }
    }

    pub(crate) fn set_clipboard(&mut self, clipboard: Box<dyn Clipboard>) {
        self.clipboard = clipboard;
    }

    pub(crate) fn copy_text(&mut self, text: &str) {
        self.copied = None;
        self.clipboard.write(text);
    }

    pub(crate) fn caret_area(&self) -> Option<Rect> {
        self.caret_rect(self.focused?)
    }
}

fn rich(bound: &Bound) -> bool {
    matches!(bound.store, Store::Shared(_)) && bound.link.block.is_none()
}

fn paste(
    model: &mut Model,
    view: ViewId,
    range: Range<usize>,
    fragment: &Fragment,
) -> Option<Update> {
    model
        .edit(view, |tx| {
            let end = tx.paste(range, fragment)?;
            tx.select(Selection::caret(end));
            Ok(())
        })
        .ok()
}

fn same_text(doc: &Document, other: &Document, block: Option<BlockId>) -> bool {
    block_text(doc, block) == block_text(other, block)
}

fn peer_carets(model: &Model, span: &Range<usize>) -> Vec<(Shown, Color)> {
    let doc = model.document();
    let peers = model.peers().filter_map(|(replica, presence)| {
        let primary = presence
            .selection
            .primary()
            .map(|anchor| doc.resolve(anchor));
        Some((
            Shown::of(span, primary, false)?,
            peer_color(replica, &presence.metadata),
        ))
    });
    peers.collect()
}

fn peer_color(replica: ReplicaId, metadata: &Attrs) -> Color {
    if let Some(AttrValue::Int(rgb)) = metadata.get("color") {
        return Color::rgb(u32::try_from(*rgb).unwrap_or_default());
    }
    let index = usize::try_from(replica.raw()).unwrap_or_default() % PEER_COLORS.len();
    Color::rgb(PEER_COLORS[index])
}

fn mark_spans(
    doc: &Document,
    span: &Range<usize>,
    (marks, atoms): (Option<&MarkStyle>, Option<&AtomStyle>),
) -> Spans {
    let styled = doc.marks(span.clone()).into_iter().filter_map(|ranged| {
        let (spec, attrs) = (doc.schema().mark(ranged.value.kind)?, &ranged.value.attrs);
        let style = marks.map_or_else(|| default_mark_style(spec), |style| style(spec, attrs));
        let local = ranged.range.start - span.start..ranged.range.end - span.start;
        Some((local, style?))
    });
    let atoms = doc
        .atoms(span.clone())
        .into_iter()
        .filter_map(|(at, atom)| {
            let style = atoms?(doc.schema().atom(atom.kind)?, &atom.attrs)?;
            let local = at - span.start;
            Some((local..local + ATOM_CHAR.len_utf8(), style))
        });
    styled.chain(atoms).collect()
}

fn shown_text(doc: &Document, range: Range<usize>, atoms: Option<&AtomStyle>) -> String {
    let mut text: String = doc.text_for_range(range.clone()).collect();
    for (at, atom) in doc.atoms(range.clone()).into_iter().rev() {
        let spec = doc.schema().atom(atom.kind);
        let style = atoms
            .zip(spec)
            .and_then(|(style, spec)| style(spec, &atom.attrs));
        if let Some(shown) = style.and_then(|style| style.replacement) {
            let at = at - range.start;
            text.replace_range(at..at + ATOM_CHAR.len_utf8(), &shown);
        }
    }
    text
}

fn default_mark_style(spec: &MarkSpec) -> Option<SpanStyle> {
    let style = match spec.name() {
        "bold" | "strong" => SpanStyle {
            weight: Some(700.0),
            ..SpanStyle::default()
        },
        "italic" | "em" | "emphasis" => SpanStyle {
            italic: Some(true),
            ..SpanStyle::default()
        },
        "strike" | "strikethrough" => SpanStyle {
            strikethrough: Some(true),
            ..SpanStyle::default()
        },
        _ => return None,
    };
    Some(style)
}

fn caret_phase(elapsed: f64) -> u64 {
    (elapsed / CARET_HALF_PERIOD + 1.0e-6).floor() as u64
}

fn caret_visible(elapsed: f64) -> bool {
    elapsed + 1.0e-6 * CARET_HALF_PERIOD >= CARET_IDLE || caret_phase(elapsed).is_multiple_of(2)
}
