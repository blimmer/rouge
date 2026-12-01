use crate::EditError;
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
pub struct Edit<T = usize> {
    pub old: Range<T>,
    pub new: Range<T>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch<T = usize>(Arc<[Edit<T>]>);

impl<T> Default for Patch<T> {
    fn default() -> Self {
        Self(Arc::new([]))
    }
}

impl<T> Patch<T> {
    pub(crate) fn new(edits: Vec<Edit<T>>) -> Self {
        Self(edits.into())
    }

    pub fn edits(&self) -> &[Edit<T>] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub trait ToOffset {
    fn to_offset(&self, doc: &Document) -> Result<usize, EditError>;

    fn clip_offset(&self, doc: &Document, bias: Bias) -> usize;
}

impl<T: ToOffset> ToOffset for &T {
    fn to_offset(&self, doc: &Document) -> Result<usize, EditError> {
        (*self).to_offset(doc)
    }

    fn clip_offset(&self, doc: &Document, bias: Bias) -> usize {
        (*self).clip_offset(doc, bias)
    }
}

impl ToOffset for usize {
    fn to_offset(&self, doc: &Document) -> Result<usize, EditError> {
        if doc.text().is_char_boundary(*self) {
            Ok(*self)
        } else {
            Err(EditError::InvalidRange)
        }
    }

    fn clip_offset(&self, doc: &Document, bias: Bias) -> usize {
        doc.text().clip_offset(*self, bias)
    }
}

impl ToOffset for Point {
    fn to_offset(&self, doc: &Document) -> Result<usize, EditError> {
        doc.text().point_to_offset(*self)
    }

    fn clip_offset(&self, doc: &Document, bias: Bias) -> usize {
        doc.text().clip_point_offset(*self, bias)
    }
}

impl ToOffset for Utf16Point {
    fn to_offset(&self, doc: &Document) -> Result<usize, EditError> {
        doc.text().utf16_point_to_offset(*self)
    }

    fn clip_offset(&self, doc: &Document, bias: Bias) -> usize {
        doc.text().clip_utf16_point_offset(*self, bias)
    }
}

impl ToOffset for Anchor {
    fn to_offset(&self, doc: &Document) -> Result<usize, EditError> {
        Ok(doc.resolve(*self))
    }

    fn clip_offset(&self, doc: &Document, _bias: Bias) -> usize {
        doc.resolve(*self)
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
