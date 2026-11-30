use crate::EditError;
use crate::document::Document;
use crate::position::{Anchor, Bias};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SelectionGoal {
    #[default]
    None,
    Column(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
}

impl SelectionRange<usize> {
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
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
        let anchor = |at| doc.anchor_at(at, Bias::Right);
        let ranges = self
            .ranges
            .iter()
            .map(|range| {
                Ok(SelectionRange {
                    anchor: anchor(range.anchor)?,
                    head: anchor(range.head)?,
                    goal: range.goal,
                })
            })
            .collect::<Result<_, EditError>>()?;
        Ok(Selection {
            ranges,
            primary: self.primary,
        })
    }

    pub(crate) fn normalized(self, doc: &Document) -> Result<Self, EditError> {
        for range in &self.ranges {
            doc.text().to_offset(range.anchor)?;
            doc.text().to_offset(range.head)?;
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
            .map(|range| SelectionRange {
                anchor: doc.resolve(range.anchor),
                head: doc.resolve(range.head),
                goal: range.goal,
            })
            .collect();
        Selection {
            ranges,
            primary: self.primary,
        }
        .normalized(doc)
    }
}
