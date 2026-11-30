use crate::document::Document;
use crate::id::{BlockId, ByteId};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::ops::{Add, AddAssign, Range, Sub};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bias {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Anchor {
    pub(crate) byte: Option<ByteId>,
    pub(crate) bias: Bias,
}

impl Anchor {
    pub const START: Self = Self {
        byte: None,
        bias: Bias::Left,
    };

    pub const END: Self = Self {
        byte: None,
        bias: Bias::Right,
    };

    pub fn bias(&self) -> Bias {
        self.bias
    }

    pub fn cmp(&self, other: &Self, doc: &Document) -> Ordering {
        let rank = |anchor: &Self| (doc.resolve(*anchor), anchor.bias == Bias::Left);
        rank(self).cmp(&rank(other))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Point {
    pub line: usize,
    pub column: usize,
}

impl Point {
    pub const fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

impl Add for Point {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        if other.line == 0 {
            Self::new(self.line, self.column + other.column)
        } else {
            Self::new(self.line + other.line, other.column)
        }
    }
}

impl AddAssign for Point {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl Sub for Point {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        if self.line == other.line {
            Self::new(0, self.column - other.column)
        } else {
            Self::new(self.line - other.line, self.column)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Utf16Point {
    pub line: usize,
    pub column: usize,
}

impl Utf16Point {
    pub const fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

impl Add for Utf16Point {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        if other.line == 0 {
            Self::new(self.line, self.column + other.column)
        } else {
            Self::new(self.line + other.line, other.column)
        }
    }
}

impl AddAssign for Utf16Point {
    fn add_assign(&mut self, other: Self) {
        *self = *self + other;
    }
}

impl Sub for Utf16Point {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        if self.line == other.line {
            Self::new(0, self.column - other.column)
        } else {
            Self::new(self.line - other.line, self.column)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch(Arc<[Edit]>);

impl Patch {
    pub(crate) fn new(edits: Vec<Edit>) -> Self {
        Self(edits.into())
    }

    pub fn edits(&self) -> &[Edit] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockChange {
    Text { block: BlockId },
    Split { block: BlockId, new: BlockId },
    Joined { into: BlockId, from: BlockId },
    Attrs { block: BlockId },
    Marks { block: BlockId },
}
