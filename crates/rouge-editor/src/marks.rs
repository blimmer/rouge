use crate::attrs::Attrs;
use crate::id::AtomId;
use crate::position::Anchor;
use crate::schema::{AtomKindId, MarkId, Schema};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

pub const ATOM_CHAR: char = '\u{FFFC}';
pub const ATOM_STR: &str = "\u{FFFC}";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Mark {
    pub kind: MarkId,
    pub attrs: Attrs,
}

impl Mark {
    pub fn new(kind: MarkId) -> Self {
        Self {
            kind,
            attrs: Attrs::new(),
        }
    }

    pub fn with_attrs(mut self, attrs: Attrs) -> Self {
        self.attrs = attrs;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Atom {
    pub id: AtomId,
    pub kind: AtomKindId,
    pub attrs: Attrs,
}

impl Atom {
    pub fn new(kind: AtomKindId) -> Self {
        Self {
            id: AtomId::default(),
            kind,
            attrs: Attrs::new(),
        }
    }

    pub fn with_attrs(mut self, attrs: Attrs) -> Self {
        self.attrs = attrs;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ranged<T> {
    pub range: Range<usize>,
    pub value: T,
}

impl<T> Ranged<T> {
    pub fn new(range: Range<usize>, value: T) -> Self {
        Self { range, value }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct MarkOp {
    pub(crate) start: Anchor,
    pub(crate) end: Anchor,
    pub(crate) name: Arc<str>,
    pub(crate) attrs: Option<Attrs>,
}

type Spans = BTreeMap<usize, (usize, Attrs)>;

pub(crate) fn project(
    ops: impl IntoIterator<Item = (Range<usize>, MarkId, Option<Attrs>)>,
    schema: &Schema,
) -> Vec<Ranged<Mark>> {
    let mut kinds: BTreeMap<MarkId, Spans> = BTreeMap::new();
    for (range, kind, attrs) in ops {
        if range.is_empty() {
            continue;
        }
        for (&other, spans) in &mut kinds {
            let excluded = match attrs {
                Some(_) => schema.mark_excludes(kind, other),
                None => other == kind,
            };
            if excluded {
                carve(spans, &range);
            }
        }
        if let Some(attrs) = attrs {
            let spans = kinds.entry(kind).or_default();
            spans.insert(range.start, (range.end, attrs));
        }
    }
    let mut merged: Vec<Ranged<Mark>> = Vec::new();
    for (kind, spans) in kinds {
        let first = merged.len();
        for (start, (end, attrs)) in spans {
            match merged[first..].last_mut() {
                Some(last) if last.range.end == start && last.value.attrs == attrs => {
                    last.range.end = end;
                }
                _ => merged.push(Ranged::new(start..end, Mark { kind, attrs })),
            }
        }
    }
    merged.sort_by_key(|span| (span.range.start, span.range.end));
    merged
}

fn carve(spans: &mut Spans, range: &Range<usize>) {
    let overlapping = spans.range(..range.end).rev();
    let hit: Vec<usize> = overlapping
        .take_while(|(_, (end, _))| *end > range.start)
        .map(|(start, _)| *start)
        .collect();
    for start in hit {
        let Some((end, attrs)) = spans.remove(&start) else {
            continue;
        };
        if end > range.end {
            spans.insert(range.end, (end, attrs.clone()));
        }
        if start < range.start {
            spans.insert(start, (range.start, attrs));
        }
    }
}
