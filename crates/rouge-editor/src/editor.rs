use crate::EditError;
use crate::document::{Document, Readiness};
use crate::id::{BlockId, ReplicaId, Version};
use crate::marks::Mark;
use crate::position::{Anchor, BlockChange, Patch, Point};
use crate::selection::Selection;
use crate::sync::{Change, Op, PeerPresence, SyncBatch};
use crate::transaction::{HistoryMode, Transaction};
use std::collections::{BTreeMap, HashMap};
use std::mem::{replace, take};
use std::sync::Arc;

const BULK: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ViewId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TransactionId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Local,
    Undo,
    Redo,
    Remote,
}

pub trait Filter: 'static {
    fn filter(&self, transaction: &mut Transaction) -> Result<(), EditError>;
}

#[derive(Clone, Debug)]
pub struct Update {
    before: Document,
    document: Document,
    patch: Patch,
    changes: Arc<[BlockChange]>,
    view: Option<ViewId>,
    origin: Origin,
    transaction: Option<TransactionId>,
}

impl Update {
    fn new(
        before: Document,
        document: Document,
        ops: &[Op],
        view: Option<ViewId>,
        origin: Origin,
    ) -> Self {
        let patch = document.edits_since(&before);
        let rows: Patch<Point> = document.edits_since(&before);
        let mut changes: Vec<BlockChange> = Vec::new();
        let mut push = |change| {
            if !changes.contains(&change) {
                changes.push(change);
            }
        };
        let id = |doc: &Document, line| doc.block_at(line).map(|block| block.id());
        for edit in rows.edits() {
            let line = edit.new.start.line;
            let Some(block) = id(&document, line) else {
                continue;
            };
            push(BlockChange::Text { block });
            let old = edit.old.start.line..edit.old.end.line;
            for from in old.filter_map(|line| id(&before, line + 1)) {
                push(BlockChange::Joined { into: block, from });
            }
            let new = line..edit.new.end.line;
            for new in new.filter_map(|line| id(&document, line + 1)) {
                push(BlockChange::Split { block, new });
            }
        }
        for op in ops {
            match &op.change {
                Change::SetAttr { target, .. } => {
                    let block = document.block(BlockId(*target)).map(|block| block.id());
                    let inline = document.crdt().offset_of(*target);
                    let inline = inline.and_then(|(at, _)| id(&document, document.line_of(at)));
                    match (block, inline) {
                        (Ok(block), _) => push(BlockChange::Attrs { block }),
                        (Err(_), Some(block)) => push(BlockChange::Text { block }),
                        (Err(_), None) => {}
                    }
                }
                Change::Mark(mark) => {
                    let lines = document.line_of(document.resolve(mark.start))
                        ..=document.line_of(document.resolve(mark.end));
                    for block in lines.filter_map(|line| id(&document, line)) {
                        push(BlockChange::Marks { block });
                    }
                }
                Change::Insert { .. } | Change::SetVisible { .. } => {}
            }
        }
        Self {
            before,
            document,
            patch,
            changes: changes.into(),
            view,
            origin,
            transaction: None,
        }
    }

    pub fn before(&self) -> &Document {
        &self.before
    }

    pub fn document(&self) -> &Document {
        &self.document
    }

    pub fn patch(&self) -> &Patch {
        &self.patch
    }

    pub fn changes(&self) -> &[BlockChange] {
        &self.changes
    }

    pub fn view(&self) -> Option<ViewId> {
        self.view
    }

    pub fn origin(&self) -> Origin {
        self.origin
    }

    pub fn transaction(&self) -> Option<TransactionId> {
        self.transaction
    }
}

#[derive(Clone)]
struct ViewState {
    selection: Selection<Anchor>,
    stored_marks: Option<Vec<Mark>>,
}

#[derive(Clone, Debug)]
struct Recorded {
    view: ViewId,
    restore: Selection<Anchor>,
    expect: Selection<Anchor>,
}

#[derive(Clone, Debug)]
struct Entry {
    id: TransactionId,
    changes: Vec<Change>,
    origin: ViewId,
    views: Vec<Recorded>,
}

#[derive(Default)]
struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    sealed: bool,
    next: u64,
}

impl History {
    fn record(
        &mut self,
        changes: Vec<Change>,
        origin: ViewId,
        views: Vec<Recorded>,
        merge: bool,
    ) -> TransactionId {
        self.redo.clear();
        let sealed = take(&mut self.sealed);
        match self.undo.last_mut() {
            Some(last) if merge && !sealed && last.origin == origin => {
                let mut changes = changes;
                changes.append(&mut last.changes);
                last.changes = changes;
                for state in views {
                    match last.views.iter_mut().find(|own| own.view == state.view) {
                        Some(own) => own.expect = state.expect,
                        None => last.views.push(state),
                    }
                }
                last.id
            }
            _ => {
                self.next += 1;
                let id = TransactionId(self.next);
                self.undo.push(Entry {
                    id,
                    changes,
                    origin,
                    views,
                });
                id
            }
        }
    }

    fn stack(&mut self, origin: Origin) -> &mut Vec<Entry> {
        match origin {
            Origin::Redo => &mut self.redo,
            Origin::Local | Origin::Undo | Origin::Remote => &mut self.undo,
        }
    }
}

pub struct Editor {
    doc: Document,
    next_view: u64,
    views: HashMap<ViewId, ViewState>,
    peers: BTreeMap<ReplicaId, PeerPresence>,
    history: History,
    filters: Vec<Box<dyn Filter>>,
    pending: Vec<Op>,
}

impl Editor {
    pub fn new(doc: Document) -> Self {
        Self {
            doc,
            next_view: 1,
            views: HashMap::new(),
            peers: BTreeMap::new(),
            history: History::default(),
            filters: Vec::new(),
            pending: Vec::new(),
        }
    }

    pub fn with_filter<T: Filter>(mut self, filter: T) -> Self {
        self.filters.push(Box::new(filter));
        self
    }

    pub fn replica(&self) -> ReplicaId {
        self.doc.replica()
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn version(&self) -> &Version {
        self.doc.version()
    }

    pub fn attach(&mut self, selection: Selection) -> Result<ViewId, EditError> {
        let selection = selection.normalized(&self.doc)?.to_anchors(&self.doc)?;
        let id = ViewId(self.next_view);
        self.next_view += 1;
        let stored_marks = None;
        self.views.insert(
            id,
            ViewState {
                selection,
                stored_marks,
            },
        );
        Ok(id)
    }

    pub fn detach(&mut self, view: ViewId) {
        self.views.remove(&view);
    }

    pub fn selection(&self, view: ViewId) -> Result<Selection, EditError> {
        self.anchor_selection(view)?.resolve(&self.doc)
    }

    pub fn anchor_selection(&self, view: ViewId) -> Result<&Selection<Anchor>, EditError> {
        let state = self.views.get(&view).ok_or(EditError::UnknownView)?;
        Ok(&state.selection)
    }

    pub fn stored_marks(&self, view: ViewId) -> Result<Option<&[Mark]>, EditError> {
        let state = self.views.get(&view).ok_or(EditError::UnknownView)?;
        Ok(state.stored_marks.as_deref())
    }

    pub fn active_marks(&self, view: ViewId) -> Result<Vec<Mark>, EditError> {
        let selection = self.selection(view)?;
        Ok(self.doc.active_marks(&selection, self.stored_marks(view)?))
    }

    pub fn edit(
        &mut self,
        view: ViewId,
        f: impl FnOnce(&mut Transaction) -> Result<(), EditError>,
    ) -> Result<Update, EditError> {
        let state = self.views.get(&view).ok_or(EditError::UnknownView)?;
        let mut transaction = Transaction::for_view(
            self.doc.clone(),
            state.selection.clone(),
            state.stored_marks.clone(),
        );
        f(&mut transaction)?;
        for filter in &self.filters {
            filter.filter(&mut transaction)?;
        }
        let inserted = transaction.inserted();
        let history = transaction.history;
        let (selection, stored_marks, checkpoint) = (
            transaction.selection.take(),
            transaction.stored_marks.take(),
            transaction.checkpoint.take(),
        );
        let (ops, mut inverse) = (take(&mut transaction.ops), take(&mut transaction.inverse));
        let next = transaction.into_document();
        let anchored = |selection: Option<Result<Selection<Anchor>, EditError>>| {
            selection
                .map(|selection| selection?.resolve(&next)?.to_anchors(&next))
                .transpose()
        };
        let selection = anchored(selection)?;
        let checkpoint = checkpoint.filter(|at| at.inverse > 0 && at.inverse < inverse.len());
        let split = checkpoint.as_ref().map_or(0, |at| at.inverse);
        let middle = anchored(checkpoint.and_then(|at| at.selection))?;

        let (mut first, mut second) = (Vec::new(), Vec::with_capacity(self.views.len()));
        for (&id, state) in &mut self.views {
            let restore = state.selection.clone();
            if id == view {
                if let Some(marks) = &stored_marks {
                    state.stored_marks = Some(marks.clone());
                } else if selection.is_some() && !inserted {
                    state.stored_marks = None;
                }
                if let Some(selection) = &selection {
                    state.selection.clone_from(selection);
                }
            }
            let between = middle
                .clone()
                .filter(|_| id == view)
                .unwrap_or(restore.clone());
            first.push(Recorded {
                view: id,
                restore,
                expect: between.clone(),
            });
            second.push(Recorded {
                view: id,
                restore: between,
                expect: state.selection.clone(),
            });
        }
        let later: Vec<Change> = inverse
            .split_off(split)
            .into_iter()
            .rev()
            .flatten()
            .collect();
        let earlier: Vec<Change> = inverse.into_iter().rev().flatten().collect();
        let mut merge = history == HistoryMode::Merge;
        let mut transaction = None;
        for (changes, views) in [(earlier, first), (later, second)] {
            if history != HistoryMode::Skip && !changes.is_empty() {
                transaction = Some(self.history.record(changes, view, views, merge));
                merge = false;
            }
        }
        self.history.sealed |= split > 0;
        let mut update = self.commit(next, &ops, Some(view), Origin::Local);
        update.transaction = transaction;
        Ok(update)
    }

    pub fn undo(&mut self, view: ViewId) -> Option<Update> {
        self.travel(view, Origin::Undo)
    }

    pub fn redo(&mut self, view: ViewId) -> Option<Update> {
        self.travel(view, Origin::Redo)
    }

    pub fn rollback(&mut self, transaction: TransactionId) -> Option<Update> {
        let last = self.history.undo.last();
        let view = last.filter(|entry| entry.id == transaction)?.origin;
        let update = self.travel(view, Origin::Undo)?;
        self.history.redo.pop();
        Some(update)
    }

    pub fn seal_history(&mut self) {
        self.history.sealed = true;
    }

    pub fn clear_history(&mut self) {
        self.history = History {
            next: self.history.next,
            ..History::default()
        };
    }

    pub fn apply_remote(&mut self, batch: SyncBatch) -> Update {
        for op in batch.ops {
            if !self.pending.iter().any(|pending| pending.id == op.id) {
                self.pending.push(op);
            }
        }
        self.pending.sort_by_key(|op| op.id);
        let mut next = self.doc.clone();
        if self.pending.len() > BULK {
            next.forget_ranges();
        }
        let mut applied = Vec::new();
        loop {
            let before = applied.len();
            for op in take(&mut self.pending) {
                match next.readiness(&op) {
                    Readiness::Ready => {
                        next.apply(op.clone());
                        applied.push(op);
                    }
                    Readiness::Waiting => self.pending.push(op),
                    Readiness::Seen => {}
                }
            }
            if applied.len() == before {
                break;
            }
        }
        self.commit(next, &applied, None, Origin::Remote)
    }

    pub fn set_peer_presence(&mut self, peer: ReplicaId, presence: Option<PeerPresence>) {
        match presence {
            Some(presence) => self.peers.insert(peer, presence),
            None => self.peers.remove(&peer),
        };
    }

    pub fn peers(&self) -> impl Iterator<Item = (ReplicaId, &PeerPresence)> {
        self.peers.iter().map(|(&id, presence)| (id, presence))
    }

    fn travel(&mut self, view: ViewId, direction: Origin) -> Option<Update> {
        if !self.views.contains_key(&view) {
            return None;
        }
        let opposite = match direction {
            Origin::Redo => Origin::Undo,
            Origin::Local | Origin::Undo | Origin::Remote => Origin::Redo,
        };
        let entry = self.history.stack(direction).pop()?;
        self.history.sealed = true;
        let mut next = self.doc.clone();
        let mut ops = Vec::new();
        let mut inverse = Vec::new();
        for change in entry.changes {
            let op = next.stamp(change);
            inverse.push(next.invert(&op));
            next.apply(op.clone());
            ops.push(op);
        }
        let mut views = Vec::with_capacity(self.views.len());
        for (&id, state) in &mut self.views {
            let current = state.selection.clone();
            let saved = entry.views.iter().find(|saved| saved.view == id);
            if let Some(saved) = saved
                && (id == entry.origin || id == view || saved.expect == current)
                && saved.restore.resolve(&next).is_ok()
            {
                state.selection.clone_from(&saved.restore);
            }
            views.push(Recorded {
                view: id,
                restore: current,
                expect: state.selection.clone(),
            });
        }
        let changes: Vec<Change> = inverse.into_iter().rev().flatten().collect();
        if !changes.is_empty() {
            self.history.stack(opposite).push(Entry {
                id: entry.id,
                changes,
                origin: entry.origin,
                views,
            });
        }
        let mut update = self.commit(next, &ops, Some(view), direction);
        update.transaction = Some(entry.id);
        Some(update)
    }

    fn commit(
        &mut self,
        next: Document,
        ops: &[Op],
        view: Option<ViewId>,
        origin: Origin,
    ) -> Update {
        let before = replace(&mut self.doc, next);
        Update::new(before, self.doc.clone(), ops, view, origin)
    }
}
