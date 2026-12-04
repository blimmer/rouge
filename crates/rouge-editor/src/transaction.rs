use crate::EditError;
use crate::attrs::{AttrValue, Attrs};
use crate::document::{DEPTH, Document, KIND};
use crate::id::{AtomId, BlockId, ByteId, OpId};
use crate::line_ending::LineEnding;
use crate::marks::{ATOM_STR, Atom, Mark};
use crate::node::{Fragment, Node, Place};
use crate::position::{Anchor, ToOffset};
use crate::schema::{KindId, KindSpec, MarkId, TextModel};
use crate::selection::{Selection, SelectionRange};
use crate::sync::{Change, Op};
use crate::text_diff::line_diff;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HistoryMode {
    #[default]
    Separate,
    Merge,
    Skip,
}

#[derive(Debug)]
pub struct Transaction {
    before: Document,
    doc: Document,
    pub(crate) ops: Vec<Op>,
    pub(crate) inverse: Vec<Vec<Change>>,
    pub(crate) selection: Option<Result<Selection<Anchor>, EditError>>,
    pub(crate) stored_marks: Option<Vec<Mark>>,
    pub(crate) history: HistoryMode,
    pub(crate) checkpoint: Option<Checkpoint>,
    view: Option<ViewContext>,
    inserted: Vec<Range<usize>>,
}

#[derive(Debug)]
pub(crate) struct Checkpoint {
    pub(crate) inverse: usize,
    pub(crate) selection: Option<Result<Selection<Anchor>, EditError>>,
}

#[derive(Debug)]
struct ViewContext {
    selection: Selection<Anchor>,
    stored: Option<Vec<Mark>>,
}

struct Shape {
    kind: KindId,
    attrs: Attrs,
    depth: usize,
}

impl Transaction {
    pub(crate) fn new(doc: Document) -> Self {
        Self {
            before: doc.clone(),
            doc,
            ops: Vec::new(),
            inverse: Vec::new(),
            selection: None,
            stored_marks: None,
            history: HistoryMode::default(),
            checkpoint: None,
            view: None,
            inserted: Vec::new(),
        }
    }

    pub(crate) fn for_view(
        doc: Document,
        selection: Selection<Anchor>,
        stored: Option<Vec<Mark>>,
    ) -> Self {
        let mut transaction = Self::new(doc);
        transaction.view = Some(ViewContext { selection, stored });
        transaction
    }

    pub(crate) fn into_document(self) -> Document {
        self.doc
    }

    pub fn before(&self) -> &Document {
        &self.before
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn has_changes(&self) -> bool {
        !self.ops.is_empty()
    }

    pub fn inserted(&self) -> bool {
        !self.inserted.is_empty()
    }

    pub fn inserted_ranges(&self) -> &[Range<usize>] {
        &self.inserted
    }

    pub fn revert(&mut self) {
        let view = self.view.take();
        *self = Self::new(self.before.clone());
        self.view = view;
    }

    pub fn selection(&self) -> Result<Selection, EditError> {
        match (&self.selection, &self.view) {
            (Some(pending), _) => pending.clone()?.resolve(&self.doc),
            (None, Some(view)) => view.selection.resolve(&self.doc),
            (None, None) => Err(EditError::UnknownView),
        }
    }

    pub fn stored_marks(&self) -> Option<&[Mark]> {
        match (&self.stored_marks, &self.view) {
            (Some(pending), _) => Some(pending),
            (None, Some(view)) => view.stored.as_deref(),
            (None, None) => None,
        }
    }

    pub fn active_marks(&self) -> Result<Vec<Mark>, EditError> {
        let selection = self.selection()?;
        Ok(self.doc.active_marks(&selection, self.stored_marks()))
    }

    pub fn toggle_mark(&mut self, mark: Mark) -> Result<(), EditError> {
        let selection = self.selection()?;
        let active = self.active_marks()?;
        let on = active.iter().any(|held| held.kind == mark.kind);
        if selection.primary().is_caret() {
            let mut stored: Vec<Mark> = active
                .into_iter()
                .filter(|held| held.kind != mark.kind)
                .collect();
            if !on {
                stored.push(mark);
            }
            self.set_stored_marks(stored);
            return Ok(());
        }
        let mut changed = false;
        for range in selection.ranges().iter().map(SelectionRange::range) {
            for (kind, piece) in self.doc.text_pieces(range) {
                if !self.doc.schema().allows_mark(kind, mark.kind) {
                    continue;
                }
                if on {
                    self.remove_mark(piece, mark.kind)?;
                } else {
                    self.add_mark(piece, mark.clone())?;
                }
                changed = true;
            }
        }
        if changed {
            Ok(())
        } else {
            Err(EditError::InvalidStructure)
        }
    }

    pub fn toggle_kind(&mut self, kind: KindId) -> Result<(), EditError> {
        let selection = self.selection()?;
        let mut blocks: Vec<(BlockId, KindId)> = selection
            .ranges()
            .iter()
            .flat_map(|range| self.doc.blocks_in(range.range()))
            .map(|block| (block.id(), block.kind()))
            .collect();
        blocks.dedup();
        let target = if blocks.iter().all(|(_, held)| *held == kind) {
            self.doc.schema().default_kind()
        } else {
            kind
        };
        let attrs = self.doc.schema().default_attrs(target);
        for (block, _) in blocks {
            self.retype(block, target, attrs.clone())?;
        }
        Ok(())
    }

    pub fn checkpoint(&mut self) {
        let selection = self
            .selection
            .clone()
            .or_else(|| self.view.as_ref().map(|view| Ok(view.selection.clone())));
        self.checkpoint = Some(Checkpoint {
            inverse: self.inverse.len(),
            selection,
        });
    }

    pub fn select(&mut self, selection: Selection) {
        self.selection = Some(selection.to_anchors(&self.doc));
    }

    pub fn set_stored_marks(&mut self, marks: Vec<Mark>) {
        self.stored_marks = Some(marks);
    }

    pub fn history(&mut self, history: HistoryMode) {
        self.history = history;
    }

    pub fn edit<T: ToOffset, S: AsRef<str>>(
        &mut self,
        edits: impl IntoIterator<Item = (Range<T>, S)>,
    ) -> Result<(), EditError> {
        let mut resolved = Vec::new();
        for (range, text) in edits {
            let (start, end) = (
                range.start.to_offset(&self.doc)?,
                range.end.to_offset(&self.doc)?,
            );
            if start > end {
                return Err(EditError::InvalidRange);
            }
            resolved.push((start..end, text));
        }
        resolved.sort_by_key(|(range, _)| (range.start, range.end));
        if resolved
            .windows(2)
            .any(|pair| pair[1].0.start < pair[0].0.end)
        {
            return Err(EditError::InvalidRange);
        }
        let (mut added, mut removed) = (0, 0);
        for (range, text) in resolved {
            let text = LineEnding::normalize(text.as_ref());
            let start = range.start + added - removed;
            self.replace_one(start, start + range.len(), &text)?;
            (added, removed) = (added + text.len(), removed + range.len());
        }
        Ok(())
    }

    pub fn replace<T: ToOffset>(&mut self, range: Range<T>, text: &str) -> Result<(), EditError> {
        self.edit([(range, text)])
    }

    pub fn set_text(&mut self, text: &str) -> Result<(), EditError> {
        let text = LineEnding::normalize(text);
        let old = self.doc.text().to_string();
        let hunks = line_diff(&old, &text);
        self.edit(hunks.into_iter().map(|hunk| (hunk.old, &text[hunk.new])))
    }

    pub fn insert_atom(&mut self, at: impl ToOffset, atom: Atom) -> Result<AtomId, EditError> {
        let at = at.to_offset(&self.doc)?;
        let schema = self.doc.schema().clone();
        let spec = schema.atom(atom.kind).ok_or(EditError::InvalidStructure)?;
        schema.check_atom_attrs(atom.kind, &atom.attrs)?;
        self.shift_inserted(at, at, ATOM_STR.len());
        let byte = ByteId::new(self.insert(at, ATOM_STR), 0);
        self.set(byte, &KIND, Some(spec.name().into()));
        for (name, value) in atom.attrs.iter() {
            self.set(byte, &name.into(), Some(value.clone()));
        }
        Ok(AtomId(byte))
    }

    pub fn add_mark<T: ToOffset>(&mut self, range: Range<T>, mark: Mark) -> Result<(), EditError> {
        self.doc.schema().check_mark_attrs(mark.kind, &mark.attrs)?;
        self.mark(range, mark.kind, Some(mark.attrs))
    }

    pub fn remove_mark<T: ToOffset>(
        &mut self,
        range: Range<T>,
        mark: MarkId,
    ) -> Result<(), EditError> {
        self.mark(range, mark, None)
    }

    pub fn split(&mut self, at: impl ToOffset) -> Result<BlockId, EditError> {
        let at = at.to_offset(&self.doc)?;
        let Shape { kind, attrs, .. } = self.split_shape(at)?;
        self.split_as(at, kind, attrs)
    }

    pub fn split_as(
        &mut self,
        at: impl ToOffset,
        kind: KindId,
        attrs: Attrs,
    ) -> Result<BlockId, EditError> {
        let at = at.to_offset(&self.doc)?;
        let depth = self.doc.block_containing(at)?.depth();
        self.check(kind, &attrs, true)?;
        let byte = ByteId::new(self.insert(at, "\n"), 0);
        self.shape(byte, &Shape { kind, attrs, depth });
        Ok(BlockId(byte))
    }

    pub fn join(&mut self, block: BlockId) -> Result<(), EditError> {
        let block = self.doc.block(block)?;
        let index = block.index().checked_sub(1);
        let before = index.and_then(|index| self.doc.block_at(index));
        let before = before.ok_or(EditError::InvalidStructure)?;
        self.replace(before.range().end..block.range().start, "")
    }

    pub fn insert_block(&mut self, node: Node, place: Place) -> Result<BlockId, EditError> {
        let (index, depth) = self.slot(place)?;
        let mut nodes = Vec::new();
        node.flatten(depth, &mut nodes);
        let blocks = self.insert_lines(index, &nodes)?;
        blocks.first().copied().ok_or(EditError::InvalidStructure)
    }

    pub fn remove_block(&mut self, block: BlockId) -> Result<(), EditError> {
        let block = self.doc.block(block)?;
        let last = self.doc.subtree_end(block.index());
        let after = self.doc.block_at(last + 1);
        let before = block.index().checked_sub(1);
        let before = before.and_then(|index| self.doc.block_at(index));
        let end = self.doc.block_at(last).map_or(0, |last| last.range().end);
        match (before, after) {
            (Some(before), _) => self.replace(before.range().end..end, ""),
            (None, Some(after)) => {
                let shape = self.shape_of(after.id());
                self.replace(0..after.range().start, "")?;
                self.shape(BlockId::FIRST.0, &shape);
                Ok(())
            }
            (None, None) => Err(EditError::InvalidStructure),
        }
    }

    pub fn move_block(&mut self, block: BlockId, place: Place) -> Result<BlockId, EditError> {
        let source = self.doc.block(block)?;
        let (first, last) = (source.index(), self.doc.subtree_end(source.index()));
        let (index, depth) = self.slot(place)?;
        let inside = match place {
            Place::Before(id) | Place::After(id) if id == block => return Ok(block),
            Place::Before(id) | Place::After(id) | Place::In(id) => {
                (first..=last).contains(&self.doc.block(id)?.index())
            }
            Place::End => false,
        };
        if inside {
            return Err(EditError::InvalidStructure);
        }
        if (first..=last + 1).contains(&index) && depth == source.depth() {
            return Ok(block);
        }
        let end = self.doc.block_at(last).map_or(0, |last| last.range().end);
        let mut nodes = self.doc.slice(source.range().start..end)?.nodes;
        for node in &mut nodes {
            node.depth += depth;
        }
        self.remove_block(block)?;
        let index = if index > last {
            index - (last + 1 - first)
        } else {
            index.min(first)
        };
        let blocks = self.insert_lines(index, &nodes)?;
        blocks.first().copied().ok_or(EditError::InvalidStructure)
    }

    pub fn retype(&mut self, block: BlockId, kind: KindId, attrs: Attrs) -> Result<(), EditError> {
        let depth = self.doc.block(block)?.depth();
        self.check(kind, &attrs, false)?;
        self.shape(block.0, &Shape { kind, attrs, depth });
        Ok(())
    }

    pub fn set_attr(
        &mut self,
        block: BlockId,
        name: impl Into<Arc<str>>,
        value: Option<AttrValue>,
    ) -> Result<(), EditError> {
        let (name, kind) = (name.into(), self.doc.block(block)?.kind());
        if let Some(value) = &value {
            let attrs = Attrs::new().with(name.clone(), value.clone());
            self.doc.schema().check_kind_attrs(kind, &attrs)?;
        }
        self.set(block.0, &name, value);
        Ok(())
    }

    pub fn set_depth(&mut self, block: BlockId, depth: usize) -> Result<(), EditError> {
        self.doc.block(block)?;
        self.set(block.0, &DEPTH, depth_value(depth));
        Ok(())
    }

    pub fn paste<T: ToOffset>(
        &mut self,
        range: Range<T>,
        fragment: &Fragment,
    ) -> Result<usize, EditError> {
        let at = range.start.to_offset(&self.doc)?;
        let end = range.end.to_offset(&self.doc)?;
        self.replace(at..end, "")?;
        let (depth, before) = (
            self.doc.block_containing(at)?.depth(),
            self.doc.text().len_bytes(),
        );
        let mut nodes = fragment.nodes.clone();
        for node in &mut nodes {
            node.depth += depth;
        }
        self.splice(at, &nodes, "", "", false)?;
        Ok(at + self.doc.text().len_bytes() - before)
    }

    pub(crate) fn fill(&mut self, fragment: Fragment) -> Result<(), EditError> {
        self.splice(0, &fragment.nodes, "", "", true).map(|_| ())
    }

    fn style_typed(&mut self, typed: Range<usize>) {
        if self.view.is_none() {
            return;
        }
        let stored = self.stored_marks().map(<[Mark]>::to_vec);
        for (_, piece) in self.doc.text_pieces(typed.clone()) {
            let wanted = stored
                .clone()
                .unwrap_or_else(|| self.doc.inherited(piece.clone()));
            for held in self.doc.marks(piece.clone()) {
                if !wanted.contains(&held.value) {
                    let _ = self.mark(piece.clone(), held.value.kind, None);
                }
            }
            for mark in wanted {
                if !self.doc.covers(piece.clone(), &mark) {
                    let _ = self.mark(piece.clone(), mark.kind, Some(mark.attrs));
                }
            }
        }
        let newline = typed.end.saturating_sub(1);
        if stored.is_none()
            && self.doc.text().is_char_boundary(newline)
            && self.doc.contains_str_at(newline, "\n")
        {
            let carried = self.doc.inherited(newline..newline);
            if !carried.is_empty() {
                self.stored_marks = Some(carried);
            }
        }
    }

    fn shift_inserted(&mut self, start: usize, end: usize, added: usize) {
        let shifted = |at: usize| at - (end - start) + added;
        let head = |at: usize| match at {
            at if at < start => at,
            at if at >= end => shifted(at),
            _ => start + added,
        };
        let tail = |at: usize| match at {
            at if at <= start => at,
            at if at >= end => shifted(at),
            _ => start,
        };
        for range in &mut self.inserted {
            *range = head(range.start)..tail(range.end).max(head(range.start));
        }
        self.inserted.retain(|range| !range.is_empty());
    }

    fn replace_one(&mut self, start: usize, end: usize, text: &str) -> Result<(), EditError> {
        let start_block = self.doc.block_containing(start)?;
        let end_block = self.doc.block_containing(end)?;
        let textless = self.doc.schema().text_model(start_block.kind())? == TextModel::None;
        let reshape = if textless && !text.is_empty() && !text.starts_with('\n') {
            if start < end
                && start_block.index() < end_block.index()
                && self.doc.schema().text_model(end_block.kind())? == TextModel::Text
            {
                Some((start_block.id(), self.shape_of(end_block.id())))
            } else {
                return Err(EditError::InvalidStructure);
            }
        } else {
            None
        };
        self.shift_inserted(start, end, text.len());
        if start < end {
            let spans = self.doc.crdt().spans_in(start..end);
            self.run(Change::SetVisible {
                spans,
                visible: false,
            });
        }
        if let Some((target, shape)) = reshape {
            self.shape(target.0, &shape);
        }
        if text.is_empty() {
            return Ok(());
        }
        let shape = if text.contains('\n') {
            Some(self.split_shape(start)?).filter(|shape| !self.is_plain(shape))
        } else {
            None
        };
        if let Some(shape) = &shape {
            self.check(shape.kind, &shape.attrs, true)?;
        }
        let op = self.insert(start, text);
        if let Some(shape) = shape {
            for (at, _) in text.match_indices('\n') {
                self.shape(ByteId::new(op, at as u32), &shape);
            }
        }
        self.inserted.push(start..start + text.len());
        self.style_typed(start..start + text.len());
        Ok(())
    }

    fn split_shape(&self, at: usize) -> Result<Shape, EditError> {
        let block = self.doc.block_containing(at)?;
        let kind = self.doc.schema().split_target(block.kind());
        let attrs = if kind == block.kind() {
            block.attrs()
        } else {
            self.doc.schema().default_attrs(kind)
        };
        Ok(Shape {
            kind,
            attrs,
            depth: block.depth(),
        })
    }

    fn is_plain(&self, shape: &Shape) -> bool {
        shape.kind == self.doc.schema().default_kind() && shape.attrs.is_empty() && shape.depth == 0
    }

    fn run(&mut self, change: Change) -> OpId {
        let op = self.doc.stamp(change);
        let inverse = self.doc.invert(&op);
        self.doc.apply(op.clone());
        if !inverse.is_empty() {
            self.inverse.push(inverse);
        }
        self.ops.push(op);
        self.ops.last().map_or(OpId::default(), |op| op.id)
    }

    fn insert(&mut self, at: usize, text: &str) -> OpId {
        let origin = at.checked_sub(1).and_then(|at| self.doc.crdt().byte_at(at));
        self.run(Change::Insert {
            origin,
            text: text.into(),
        })
    }

    fn set(&mut self, target: ByteId, name: &Arc<str>, value: Option<AttrValue>) {
        if self.doc.raw(target, name) != value.as_ref() {
            let name = name.clone();
            self.run(Change::SetAttr {
                target,
                name,
                value,
            });
        }
    }

    fn mark<T: ToOffset>(
        &mut self,
        range: Range<T>,
        kind: MarkId,
        attrs: Option<Attrs>,
    ) -> Result<(), EditError> {
        let (start, end) = (
            range.start.to_offset(&self.doc)?,
            range.end.to_offset(&self.doc)?,
        );
        if start > end {
            return Err(EditError::InvalidRange);
        }
        let last = if start < end { end - 1 } else { start };
        let lines = self.doc.line_of(start)..=self.doc.line_of(last);
        let allowed = lines
            .filter_map(|index| self.doc.block_at(index))
            .any(|block| self.doc.schema().allows_mark(block.kind(), kind));
        if !allowed {
            return Err(EditError::InvalidStructure);
        }
        if start < end
            && let Some(change) = self.doc.mark_change(start..end, kind, attrs)
        {
            self.run(change);
        }
        Ok(())
    }

    fn check(&self, kind: KindId, attrs: &Attrs, needs_text: bool) -> Result<(), EditError> {
        let schema = self.doc.schema();
        schema.check_kind_attrs(kind, attrs)?;
        if needs_text && schema.text_model(kind)? == TextModel::None {
            return Err(EditError::InvalidStructure);
        }
        Ok(())
    }

    fn shape_of(&self, block: BlockId) -> Shape {
        let found = self.doc.block(block).ok();
        Shape {
            kind: found.map_or(self.doc.schema().default_kind(), |block| block.kind()),
            attrs: found.map_or_default(|block| block.attrs()),
            depth: found.map_or(0, |block| block.depth()),
        }
    }

    fn shape(&mut self, target: ByteId, shape: &Shape) {
        let name = self.doc.schema().kind(shape.kind).map(KindSpec::name);
        self.set(target, &KIND, name.map(AttrValue::from));
        self.set(target, &DEPTH, depth_value(shape.depth));
        for (name, _) in self.doc.attrs_of(target).iter() {
            if shape.attrs.get(name).is_none() {
                self.set(target, &name.into(), None);
            }
        }
        for (name, value) in shape.attrs.iter() {
            self.set(target, &name.into(), Some(value.clone()));
        }
    }

    fn slot(&self, place: Place) -> Result<(usize, usize), EditError> {
        Ok(match place {
            Place::Before(id) => {
                let block = self.doc.block(id)?;
                (block.index(), block.depth())
            }
            Place::After(id) | Place::In(id) => {
                let block = self.doc.block(id)?;
                let nested = usize::from(matches!(place, Place::In(_)));
                let after = self.doc.subtree_end(block.index()) + 1;
                (after, block.depth() + nested)
            }
            Place::End => (self.doc.block_count(), 0),
        })
    }

    fn insert_lines(&mut self, index: usize, nodes: &[Node]) -> Result<Vec<BlockId>, EditError> {
        let before = index.checked_sub(1);
        if let Some(before) = before.and_then(|index| self.doc.block_at(index)) {
            return self.splice(before.range().end, nodes, "\n", "", true);
        }
        let first = self.shape_of(BlockId::FIRST);
        let blocks = self.splice(0, nodes, "", "\n", true)?;
        let len: usize = nodes.iter().map(|node| node.text.len() + 1).sum();
        let moved = self.doc.block_containing(len)?.id();
        self.shape(moved.0, &first);
        Ok(blocks)
    }

    fn splice(
        &mut self,
        at: usize,
        nodes: &[Node],
        lead: &str,
        trail: &str,
        shape_head: bool,
    ) -> Result<Vec<BlockId>, EditError> {
        if nodes.is_empty() {
            return Ok(Vec::new());
        }
        let mut payload = String::from(lead);
        for (index, node) in nodes.iter().enumerate() {
            self.check(node.kind, &node.attrs, !node.text.is_empty())?;
            payload.push_str(if index > 0 { "\n" } else { "" });
            payload.push_str(&node.text);
        }
        payload.push_str(trail);
        self.insert(at, &payload);
        let mut blocks = Vec::with_capacity(nodes.len());
        let mut start = at + lead.len();
        for (index, node) in nodes.iter().enumerate() {
            let end = start + node.text.len();
            let lines = self.doc.line_of(start)..=self.doc.line_of(end);
            let shape = Shape {
                kind: node.kind,
                attrs: node.attrs.clone(),
                depth: node.depth,
            };
            for (line, block) in lines.enumerate() {
                let id = self.doc.block_at(block).map(|block| block.id());
                let id = id.ok_or(EditError::InvalidRange)?;
                if line > 0 || index > 0 || shape_head {
                    self.shape(id.0, &shape);
                }
                if line == 0 {
                    blocks.push(id);
                }
            }
            for (offset, atom) in &node.atoms {
                let spec = self.doc.schema().atom(atom.kind);
                let name = spec.ok_or(EditError::InvalidStructure)?.name().into();
                let byte = self.doc.crdt().byte_at(start + offset);
                let byte = byte.ok_or(EditError::InvalidRange)?;
                self.set(byte, &KIND, Some(AttrValue::Text(name)));
                for (name, value) in atom.attrs.iter() {
                    self.set(byte, &name.into(), Some(value.clone()));
                }
            }
            for mark in &node.marks {
                let range = start + mark.range.start..start + mark.range.end;
                if range.end > end {
                    return Err(EditError::InvalidRange);
                }
                self.add_mark(range, mark.value.clone())?;
            }
            start = end + 1;
        }
        Ok(blocks)
    }
}

fn depth_value(depth: usize) -> Option<AttrValue> {
    (depth > 0).then(|| AttrValue::from(i64::try_from(depth).unwrap_or(i64::MAX)))
}
