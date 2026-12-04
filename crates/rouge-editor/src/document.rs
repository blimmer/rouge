use crate::EditError;
use crate::attrs::{AttrValue, Attrs};
use crate::id::{AtomId, BlockId, ByteId, OpId, ReplicaId, Version};
use crate::line_ending::LineEnding;
use crate::marks::{ATOM_CHAR, Atom, Mark, MarkOp, Ranged, project};
use crate::node::{Fragment, Node};
use crate::position::{Anchor, Bias, Edit, Patch, Point, ToOffset, Utf16Point};
use crate::rope::{Chunks, Rope, TextDimension};
use crate::schema::{KindId, MarkId, MarkSpec, Schema, TextModel};
use crate::selection::Selection;
use crate::sync::{Change, Op, Span, SyncBatch};
use crate::text_crdt::TextCrdt;
use crate::transaction::Transaction;
use crate::tree_map::TreeMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, OnceLock};

pub(crate) static KIND: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from("$kind"));
pub(crate) static DEPTH: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from("$depth"));
static FIRST_NAME: LazyLock<Arc<str>> = LazyLock::new(|| Arc::from(""));

#[derive(Clone, Debug)]
struct Lww {
    id: OpId,
    value: Option<AttrValue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Readiness {
    Ready,
    Seen,
    Waiting,
}

#[derive(Clone, Debug)]
pub struct Document {
    schema: Arc<Schema>,
    replica: ReplicaId,
    lamport: u64,
    version: Version,
    token: Arc<()>,
    line_ending: LineEnding,
    text: TextCrdt,
    attrs: TreeMap<(ByteId, Arc<str>), Lww>,
    marks: Arc<Vec<(OpId, MarkOp)>>,
    ranges: OnceLock<Arc<Vec<Option<Range<usize>>>>>,
    log: TreeMap<(ReplicaId, u64), Op>,
}

impl Document {
    pub fn new(
        replica: ReplicaId,
        schema: Arc<Schema>,
        nodes: impl IntoIterator<Item = Node>,
    ) -> Result<Self, EditError> {
        let mut transaction = Transaction::new(Self::empty(replica, schema));
        transaction.fill(Fragment::from_nodes(nodes))?;
        Ok(transaction.into_document())
    }

    pub fn source(replica: ReplicaId, text: &str) -> Self {
        let mut doc = Self::empty(replica, Schema::source());
        doc.line_ending = LineEnding::detect(text);
        if !text.is_empty() {
            let op = doc.stamp(Change::Insert {
                origin: None,
                text: LineEnding::normalize(text).into(),
            });
            doc.apply(op);
        }
        doc
    }

    pub fn empty(replica: ReplicaId, schema: Arc<Schema>) -> Self {
        Self {
            schema,
            replica,
            lamport: 0,
            version: Version::new(),
            token: Arc::new(()),
            line_ending: LineEnding::default(),
            text: TextCrdt::default(),
            attrs: TreeMap::default(),
            marks: Arc::default(),
            ranges: OnceLock::new(),
            log: TreeMap::default(),
        }
    }

    pub fn fork(&self, replica: ReplicaId) -> Self {
        Self {
            replica,
            token: Arc::new(()),
            ..self.clone()
        }
    }

    pub fn replica(&self) -> ReplicaId {
        self.replica
    }

    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    pub fn version(&self) -> &Version {
        &self.version
    }

    pub fn same_snapshot(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.token, &other.token)
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn text(&self) -> &Rope {
        self.text.rope()
    }

    pub fn text_for_range<T: ToOffset>(&self, range: Range<T>) -> Chunks<'_> {
        self.text().chunks_in(self.clip_range(&range))
    }

    pub fn contains_str_at(&self, at: impl ToOffset, needle: &str) -> bool {
        let at = at.clip_offset(self, Bias::Left);
        self.text().eq_str_in(at..at + needle.len(), needle)
    }

    pub fn clip_offset(&self, at: impl ToOffset, bias: Bias) -> usize {
        at.clip_offset(self, bias)
    }

    pub fn offset_to_point(&self, at: impl ToOffset) -> Point {
        self.text().points_at(at.clip_offset(self, Bias::Left)).0
    }

    pub fn offset_to_utf16_point(&self, at: impl ToOffset) -> Utf16Point {
        self.text().points_at(at.clip_offset(self, Bias::Left)).1
    }

    pub fn line_range(&self, row: usize) -> Range<usize> {
        let row = row.min(self.text().line_count() - 1);
        self.text().line_range(row).unwrap_or_default()
    }

    pub fn line_len(&self, row: usize) -> usize {
        self.line_range(row).len()
    }

    pub fn block_count(&self) -> usize {
        self.text().line_count()
    }

    pub fn blocks(&self) -> impl DoubleEndedIterator<Item = BlockRef<'_>> {
        (0..self.block_count()).filter_map(|index| self.block_at(index))
    }

    pub fn block_at(&self, index: usize) -> Option<BlockRef<'_>> {
        let range = self.text().line_range(index).ok()?;
        let id = match range.start.checked_sub(1) {
            Some(before) => BlockId(self.text.byte_at(before)?),
            None => BlockId::FIRST,
        };
        Some(BlockRef {
            doc: self,
            id,
            index,
            start: range.start,
            end: range.end,
        })
    }

    pub fn block(&self, id: BlockId) -> Result<BlockRef<'_>, EditError> {
        let start = if id == BlockId::FIRST {
            Some(0)
        } else {
            self.text
                .offset_of(id.0)
                .and_then(|(offset, visible)| visible.then_some(offset + 1))
        };
        start
            .and_then(|start| self.text().offset_to_point(start).ok())
            .filter(|point| point.column == 0)
            .and_then(|point| self.block_at(point.line))
            .ok_or(EditError::UnknownBlock(id))
    }

    pub fn block_containing(&self, at: impl ToOffset) -> Result<BlockRef<'_>, EditError> {
        self.block_at(self.line_of(at.to_offset(self)?))
            .ok_or(EditError::InvalidRange)
    }

    pub fn anchor_before(&self, at: impl ToOffset) -> Anchor {
        self.text
            .anchor_at(at.clip_offset(self, Bias::Left), Bias::Left)
    }

    pub fn anchor_after(&self, at: impl ToOffset) -> Anchor {
        self.text
            .anchor_at(at.clip_offset(self, Bias::Left), Bias::Right)
    }

    pub fn resolve(&self, anchor: Anchor) -> usize {
        self.text.resolve(anchor).unwrap_or(match anchor.bias {
            Bias::Left => 0,
            Bias::Right => self.text().len_bytes(),
        })
    }

    pub fn marks<T: ToOffset>(&self, range: Range<T>) -> Vec<Ranged<Mark>> {
        let range = self.clip_range(&range);
        let mut out: Vec<Ranged<Mark>> = Vec::new();
        for span in self.project(&range) {
            let clip = span.range.start.max(range.start)..span.range.end.min(range.end);
            if clip.is_empty() {
                continue;
            }
            let first = out.len();
            let lines = self.line_of(clip.start)..=self.line_of(clip.end - 1);
            for block in lines.filter_map(|index| self.block_at(index)) {
                if !self.schema.allows_mark(block.kind(), span.value.kind) {
                    continue;
                }
                let next = self.block_at(block.index + 1);
                let stop = clip.end.min(next.map_or(clip.end, |next| next.start));
                let piece = clip.start.max(block.start)..stop;
                match out[first..].last_mut() {
                    Some(last) if last.range.end == piece.start => last.range.end = piece.end,
                    _ => out.push(Ranged::new(piece, span.value.clone())),
                }
            }
        }
        out
    }

    pub fn marks_at(&self, at: impl ToOffset) -> Vec<Mark> {
        let at = at.clip_offset(self, Bias::Left);
        self.inherited(at..at)
    }

    pub fn active_marks(&self, selection: &Selection, stored: Option<&[Mark]>) -> Vec<Mark> {
        let primary = selection.primary();
        if primary.is_caret() {
            return stored.map_or_else(|| self.marks_at(primary.head), <[Mark]>::to_vec);
        }
        let pieces: Vec<(KindId, Range<usize>)> = selection
            .ranges()
            .iter()
            .flat_map(|range| self.text_pieces(range.range()))
            .collect();
        let mut candidates: Vec<Mark> = Vec::new();
        for (_, piece) in &pieces {
            for ranged in self.marks(piece.clone()) {
                if !candidates.contains(&ranged.value) {
                    candidates.push(ranged.value);
                }
            }
        }
        candidates.retain(|mark| {
            let mut allowed = pieces
                .iter()
                .filter(|(kind, _)| self.schema.allows_mark(*kind, mark.kind))
                .peekable();
            allowed.peek().is_some() && allowed.all(|(_, piece)| self.covers(piece.clone(), mark))
        });
        candidates
    }

    pub fn common_kind<T: ToOffset>(&self, range: Range<T>) -> Option<KindId> {
        let mut kinds = self
            .blocks_in(self.clip_range(&range))
            .map(|block| block.kind());
        let first = kinds.next()?;
        kinds.all(|kind| kind == first).then_some(first)
    }

    pub(crate) fn blocks_in(&self, range: Range<usize>) -> impl Iterator<Item = BlockRef<'_>> {
        let lines = self.line_of(range.start)..=self.line_of(range.end);
        lines.filter_map(|index| self.block_at(index))
    }

    pub(crate) fn inherited(&self, range: Range<usize>) -> Vec<Mark> {
        let Ok(block) = self.block_containing(range.start) else {
            return Vec::new();
        };
        if range.start <= block.range().start {
            return Vec::new();
        }
        let before = self.clip_offset(range.start - 1, Bias::Left)..range.start;
        let after = (range.end < block.range().end)
            .then(|| range.end..self.clip_offset(range.end + 1, Bias::Right));
        let following = after.map_or_else(Vec::new, |after| self.marks(after));
        self.marks(before)
            .into_iter()
            .map(|ranged| ranged.value)
            .filter(|mark| {
                self.schema
                    .mark(mark.kind)
                    .is_some_and(MarkSpec::is_inclusive)
                    || following.iter().any(|next| next.value == *mark)
            })
            .collect()
    }

    pub(crate) fn covers(&self, range: Range<usize>, mark: &Mark) -> bool {
        let mut at = range.start;
        let mut spans: Vec<Range<usize>> = self
            .marks(range.clone())
            .into_iter()
            .filter(|ranged| ranged.value == *mark)
            .map(|ranged| ranged.range)
            .collect();
        spans.sort_by_key(|span| span.start);
        for span in spans {
            if span.start > at {
                return false;
            }
            at = at.max(span.end);
        }
        at >= range.end
    }

    pub(crate) fn text_pieces(&self, range: Range<usize>) -> Vec<(KindId, Range<usize>)> {
        if range.is_empty() {
            return Vec::new();
        }
        self.blocks_in(range.clone())
            .map(|block| {
                let span = block.range();
                (
                    block.kind(),
                    span.start.max(range.start)..span.end.min(range.end),
                )
            })
            .filter(|(_, piece)| !piece.is_empty())
            .collect()
    }

    pub fn atoms<T: ToOffset>(&self, range: Range<T>) -> Vec<(usize, Atom)> {
        let range = self.clip_range(&range);
        let mut out = Vec::new();
        let mut at = range.start;
        for chunk in self.text().chunks_in(range.clone()) {
            for (index, _) in chunk.match_indices(ATOM_CHAR) {
                let atom = self.text.byte_at(at + index).and_then(|byte| {
                    let kind = self.schema.atom_id(self.raw(byte, &KIND)?.as_text()?)?;
                    Some(Atom {
                        id: AtomId(byte),
                        kind,
                        attrs: self.attrs_of(byte),
                    })
                });
                out.extend(atom.map(|atom| (at + index, atom)));
            }
            at += chunk.len();
        }
        out
    }

    pub fn slice<T: ToOffset>(&self, range: Range<T>) -> Result<Fragment, EditError> {
        let (start, end) = (range.start.to_offset(self)?, range.end.to_offset(self)?);
        if start > end {
            return Err(EditError::InvalidRange);
        }
        let mut nodes = Vec::new();
        for block in (self.line_of(start)..=self.line_of(end)).filter_map(|i| self.block_at(i)) {
            let part = block.start.max(start)..block.end.min(end);
            nodes.push(Node {
                kind: block.kind(),
                attrs: block.attrs(),
                text: self.text().slice(part.clone())?.to_string(),
                marks: local_marks(self.marks(part.clone()), part.start),
                atoms: local_atoms(self.atoms(part.clone()), part.start),
                depth: block.depth(),
                children: Vec::new(),
            });
        }
        let base = nodes.iter().map(|node| node.depth).min().unwrap_or(0);
        for node in &mut nodes {
            node.depth -= base;
        }
        Ok(Fragment { nodes })
    }

    pub fn edits_since<T: TextDimension>(&self, since: &Document) -> Patch<T> {
        let (old, new) = (since.text(), self.text());
        let edits = self.text.edits_since(since.version()).into_iter();
        let edits = edits.map(|edit| Edit {
            old: T::from_offset(old, edit.old.start)..T::from_offset(old, edit.old.end),
            new: T::from_offset(new, edit.new.start)..T::from_offset(new, edit.new.end),
        });
        Patch::new(edits.collect())
    }

    pub fn ops_since(&self, since: &Version) -> SyncBatch {
        let mut ops: Vec<Op> = Vec::new();
        for (replica, latest) in self.version.entries() {
            let seen = since.get(replica);
            if seen < latest {
                let newer = self.log.iter_from(&(replica, seen + 1));
                ops.extend(
                    newer
                        .take_while(|(key, _)| key.0 == replica)
                        .map(|(_, op)| op.clone()),
                );
            }
        }
        ops.sort_by_key(|op| op.id);
        SyncBatch { ops }
    }

    pub(crate) fn crdt(&self) -> &TextCrdt {
        &self.text
    }

    pub(crate) fn line_of(&self, offset: usize) -> usize {
        self.offset_to_point(offset).line
    }

    fn clip_range<T: ToOffset>(&self, range: &Range<T>) -> Range<usize> {
        let start = range.start.clip_offset(self, Bias::Left);
        start..range.end.clip_offset(self, Bias::Right).max(start)
    }

    pub(crate) fn raw(&self, target: ByteId, name: &Arc<str>) -> Option<&AttrValue> {
        self.attrs.get(&(target, name.clone()))?.value.as_ref()
    }

    pub(crate) fn attrs_of(&self, target: ByteId) -> Attrs {
        let entries = self
            .attrs
            .iter_from(&(target, FIRST_NAME.clone()))
            .take_while(|(key, _)| key.0 == target)
            .filter(|(key, _)| !key.1.starts_with('$'))
            .filter_map(|(key, lww)| Some((key.1.clone(), lww.value.clone()?)))
            .collect();
        Attrs::from_sorted(entries)
    }

    fn kind_of(&self, target: ByteId) -> KindId {
        self.raw(target, &KIND)
            .and_then(AttrValue::as_text)
            .and_then(|name| self.schema.kind_id(name))
            .unwrap_or(self.schema.default_kind())
    }

    fn raw_depth(&self, index: usize) -> usize {
        self.block_at(index)
            .and_then(|block| self.raw(block.id.0, &DEPTH)?.as_int())
            .map_or(0, |depth| usize::try_from(depth).unwrap_or(0))
    }

    fn depth_at(&self, index: usize) -> usize {
        let mut depth = self.raw_depth(index).min(index);
        let mut back = 0;
        while back < depth {
            back += 1;
            depth = depth.min(self.raw_depth(index - back) + back);
        }
        depth
    }

    pub(crate) fn subtree_end(&self, index: usize) -> usize {
        let depth = self.depth_at(index);
        let mut last = index;
        while last + 1 < self.block_count() && self.depth_at(last + 1) > depth {
            last += 1;
        }
        last
    }

    fn project(&self, range: &Range<usize>) -> Vec<Ranged<Mark>> {
        let ranges = self.ranges.get_or_init(|| {
            let resolved = self.marks.iter().map(|(_, op)| resolve(&self.text, op));
            Arc::new(resolved.collect())
        });
        let ops = self.marks.iter().zip(ranges.iter());
        let ops = ops.filter_map(|((_, op), resolved)| {
            let resolved = resolved.clone()?;
            let overlaps = resolved.start < range.end && resolved.end > range.start;
            let kind = overlaps.then(|| self.schema.mark_id(&op.name)).flatten()?;
            Some((resolved, kind, op.attrs.clone()))
        });
        project(ops, &self.schema)
    }

    fn shift(&mut self, edits: &[Edit]) {
        let Some(ranges) = self.ranges.get_mut().filter(|_| !edits.is_empty()) else {
            return;
        };
        for (index, slot) in Arc::make_mut(ranges).iter_mut().enumerate() {
            let mut touched = slot.is_none();
            for edit in edits {
                for end in slot
                    .iter_mut()
                    .flat_map(|range| [&mut range.start, &mut range.end])
                {
                    if *end > edit.old.end {
                        *end = *end - edit.old.len() + edit.new.len();
                    } else if *end >= edit.old.start {
                        touched = true;
                    }
                }
            }
            if touched {
                *slot = resolve(&self.text, &self.marks[index].1);
            }
        }
    }

    pub(crate) fn forget_ranges(&mut self) {
        self.ranges = OnceLock::new();
    }

    pub(crate) fn mark_change(
        &self,
        range: Range<usize>,
        kind: MarkId,
        attrs: Option<Attrs>,
    ) -> Option<Change> {
        let spec = self.schema.mark(kind)?;
        let inclusive = attrs.is_some() && spec.is_inclusive();
        Some(Change::Mark(MarkOp {
            start: self.text.anchor_at(range.start, Bias::Right),
            end: self
                .text
                .anchor_at(range.end, if inclusive { Bias::Right } else { Bias::Left }),
            name: spec.name().into(),
            attrs,
        }))
    }

    pub(crate) fn stamp(&mut self, change: Change) -> Op {
        self.lamport += 1;
        Op {
            id: OpId::new(self.replica, self.lamport),
            prev: self.version.get(self.replica),
            change,
        }
    }

    pub(crate) fn readiness(&self, op: &Op) -> Readiness {
        if self.version.observed(op.id) {
            return Readiness::Seen;
        }
        let ready = self.version.get(op.id.replica) == op.prev
            && match &op.change {
                Change::Insert { origin, .. } => {
                    origin.is_none_or(|origin| self.text.contains(origin))
                }
                Change::SetVisible { spans, .. } => spans.iter().all(|span| {
                    let last = ByteId::new(span.start.op, span.start.offset + span.len - 1);
                    span.len > 0 && self.text.contains(span.start) && self.text.contains(last)
                }),
                Change::SetAttr { .. } | Change::Mark(_) => true,
            };
        if ready {
            Readiness::Ready
        } else {
            Readiness::Waiting
        }
    }

    pub(crate) fn apply(&mut self, op: Op) {
        self.lamport = self.lamport.max(op.id.lamport);
        self.version.observe(op.id);
        self.token = Arc::new(());
        match &op.change {
            Change::Insert { origin, text } => {
                let edit = self.text.insert(op.id, *origin, text);
                self.shift(edit.as_slice());
            }
            Change::SetVisible { spans, visible } => {
                let edits = self.text.set_visible(op.id, spans, *visible);
                self.shift(&edits);
            }
            Change::SetAttr {
                target,
                name,
                value,
            } => {
                let key = (*target, name.clone());
                if self.attrs.get(&key).is_none_or(|lww| lww.id < op.id) {
                    let value = value.clone();
                    self.attrs.insert(key, Lww { id: op.id, value });
                }
            }
            Change::Mark(mark) => {
                let index = self.marks.partition_point(|(id, _)| *id < op.id);
                Arc::make_mut(&mut self.marks).insert(index, (op.id, mark.clone()));
                if let Some(ranges) = self.ranges.get_mut() {
                    Arc::make_mut(ranges).insert(index, resolve(&self.text, mark));
                }
            }
        }
        self.log.insert((op.id.replica, op.id.lamport), op);
    }

    pub(crate) fn invert(&self, op: &Op) -> Vec<Change> {
        match &op.change {
            Change::Insert { text, .. } => vec![Change::SetVisible {
                spans: vec![Span {
                    start: ByteId::new(op.id, 0),
                    len: text.len() as u32,
                }],
                visible: false,
            }],
            Change::SetVisible { spans, visible } => {
                let spans = self.text.spans_where(spans, !visible);
                if spans.is_empty() {
                    return Vec::new();
                }
                vec![Change::SetVisible {
                    spans,
                    visible: !visible,
                }]
            }
            Change::SetAttr { target, name, .. } => vec![Change::SetAttr {
                target: *target,
                name: name.clone(),
                value: self.raw(*target, name).cloned(),
            }],
            Change::Mark(mark) => self.invert_mark(mark).unwrap_or_default(),
        }
    }

    fn invert_mark(&self, mark: &MarkOp) -> Option<Vec<Change>> {
        let kind = self.schema.mark_id(&mark.name)?;
        let range = self.text.resolve(mark.start)?..self.text.resolve(mark.end)?;
        let mut out = Vec::new();
        if mark.attrs.is_some() {
            out.push(Change::Mark(MarkOp {
                attrs: None,
                ..mark.clone()
            }));
        }
        for span in self.project(&range) {
            let clip = span.range.start.max(range.start)..span.range.end.min(range.end);
            let displaced = match mark.attrs {
                Some(_) => self.schema.mark_excludes(kind, span.value.kind),
                None => span.value.kind == kind,
            };
            if displaced && !clip.is_empty() {
                let attrs = Some(span.value.attrs);
                out.extend(self.mark_change(clip, span.value.kind, attrs));
            }
        }
        Some(out)
    }
}

fn resolve(text: &TextCrdt, mark: &MarkOp) -> Option<Range<usize>> {
    Some(text.resolve(mark.start)?..text.resolve(mark.end)?)
}

#[derive(Clone, Copy, Debug)]
pub struct BlockRef<'a> {
    doc: &'a Document,
    id: BlockId,
    index: usize,
    start: usize,
    end: usize,
}

impl BlockRef<'_> {
    pub fn id(&self) -> BlockId {
        self.id
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }

    pub fn kind(&self) -> KindId {
        self.doc.kind_of(self.id.0)
    }

    pub fn depth(&self) -> usize {
        self.doc.depth_at(self.index)
    }

    pub fn attrs(&self) -> Attrs {
        self.doc.attrs_of(self.id.0)
    }

    pub fn text(&self) -> Rope {
        let has_text = self.doc.schema.text_model(self.kind()) == Ok(TextModel::Text);
        has_text
            .then(|| self.doc.text().slice(self.range()).ok())
            .flatten()
            .unwrap_or_default()
    }

    pub fn marks(&self) -> Vec<Ranged<Mark>> {
        local_marks(self.doc.marks(self.range()), self.start)
    }

    pub fn atoms(&self) -> Vec<(usize, Atom)> {
        local_atoms(self.doc.atoms(self.range()), self.start)
    }
}

fn local_marks(marks: Vec<Ranged<Mark>>, start: usize) -> Vec<Ranged<Mark>> {
    let local = |ranged: Ranged<Mark>| {
        Ranged::new(
            ranged.range.start - start..ranged.range.end - start,
            ranged.value,
        )
    };
    marks.into_iter().map(local).collect()
}

fn local_atoms(atoms: Vec<(usize, Atom)>, start: usize) -> Vec<(usize, Atom)> {
    atoms
        .into_iter()
        .map(|(at, atom)| (at - start, atom))
        .collect()
}
