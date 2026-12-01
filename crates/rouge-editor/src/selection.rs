use crate::EditError;
use crate::document::Document;
use crate::position::{Anchor, ToOffset};
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub enum SelectionGoal {
    #[default]
    None,
    HorizontalPosition(f32),
}

impl SelectionGoal {
    pub fn horizontal_position(self) -> Option<f32> {
        match self {
            Self::None => None,
            Self::HorizontalPosition(x) => Some(x),
        }
    }

    fn key(self) -> Option<u32> {
        self.horizontal_position().map(f32::to_bits)
    }
}

impl PartialEq for SelectionGoal {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for SelectionGoal {}

impl Hash for SelectionGoal {
    fn hash<T: Hasher>(&self, state: &mut T) {
        self.key().hash(state);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SelectionRange<T = usize> {
    pub anchor: T,
    pub head: T,
    pub goal: SelectionGoal,
}

impl<T: Copy + PartialEq> SelectionRange<T> {
    pub const fn new(anchor: T, head: T) -> Self {
        Self {
            anchor,
            head,
            goal: SelectionGoal::None,
        }
    }

    pub const fn caret(at: T) -> Self {
        Self::new(at, at)
    }

    pub const fn with_goal(mut self, goal: SelectionGoal) -> Self {
        self.goal = goal;
        self
    }

    pub fn is_caret(&self) -> bool {
        self.anchor == self.head
    }

    pub fn map<U>(self, mut f: impl FnMut(T) -> U) -> SelectionRange<U> {
        SelectionRange {
            anchor: f(self.anchor),
            head: f(self.head),
            goal: self.goal,
        }
    }
}

impl SelectionRange<usize> {
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    pub fn is_reversed(&self) -> bool {
        self.head < self.anchor
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection<T = usize> {
    ranges: Vec<SelectionRange<T>>,
    primary: usize,
}

impl<T: Copy + PartialEq> Selection<T> {
    pub fn caret(at: T) -> Self {
        Self::range(at, at)
    }

    pub fn range(anchor: T, head: T) -> Self {
        Self {
            ranges: vec![SelectionRange::new(anchor, head)],
            primary: 0,
        }
    }

    pub fn new(
        ranges: impl IntoIterator<Item = SelectionRange<T>>,
        primary: usize,
    ) -> Result<Self, EditError> {
        let ranges: Vec<_> = ranges.into_iter().collect();
        if primary >= ranges.len() {
            return Err(EditError::InvalidSelection);
        }
        Ok(Self { ranges, primary })
    }

    pub fn ranges(&self) -> &[SelectionRange<T>] {
        &self.ranges
    }

    pub fn primary(&self) -> SelectionRange<T> {
        self.ranges[self.primary]
    }

    pub fn primary_index(&self) -> usize {
        self.primary
    }
}

impl Selection<usize> {
    pub fn to_anchors(&self, doc: &Document) -> Result<Selection<Anchor>, EditError> {
        let mut ranges = Vec::with_capacity(self.ranges.len());
        for range in &self.ranges {
            range.anchor.to_offset(doc)?;
            range.head.to_offset(doc)?;
            ranges.push(range.map(|at| doc.anchor_after(at)));
        }
        Ok(Selection {
            ranges,
            primary: self.primary,
        })
    }

    pub(crate) fn normalized(self, doc: &Document) -> Result<Self, EditError> {
        for range in &self.ranges {
            range.anchor.to_offset(doc)?;
            range.head.to_offset(doc)?;
        }
        let mut order: Vec<usize> = (0..self.ranges.len()).collect();
        order.sort_by_key(|&index| (self.ranges[index].start(), self.ranges[index].end()));
        let mut merged: Vec<(SelectionRange, bool)> = Vec::with_capacity(order.len());
        for index in order {
            let (next, primary) = (self.ranges[index], index == self.primary);
            match merged.last_mut() {
                Some((last, last_primary))
                    if next.start() < last.end()
                        || (next.start() == last.end() && (last.is_caret() || next.is_caret())) =>
                {
                    let (start, end) = (last.start(), last.end().max(next.end()));
                    let lead = if primary && !next.is_caret() {
                        next
                    } else {
                        *last
                    };
                    let goal = if primary { next.goal } else { last.goal };
                    let (anchor, head) = if lead.is_reversed() {
                        (end, start)
                    } else {
                        (start, end)
                    };
                    *last = SelectionRange { anchor, head, goal };
                    *last_primary |= primary;
                }
                _ => merged.push((next, primary)),
            }
        }
        Ok(Self {
            primary: merged.iter().position(|(_, primary)| *primary).unwrap_or(0),
            ranges: merged.into_iter().map(|(range, _)| range).collect(),
        })
    }
}

impl Selection<Anchor> {
    pub fn resolve(&self, doc: &Document) -> Result<Selection<usize>, EditError> {
        if self.primary >= self.ranges.len() {
            return Err(EditError::InvalidSelection);
        }
        let ranges = self
            .ranges
            .iter()
            .map(|range| range.map(|anchor| doc.resolve(anchor)))
            .collect();
        Selection {
            ranges,
            primary: self.primary,
        }
        .normalized(doc)
    }
}
