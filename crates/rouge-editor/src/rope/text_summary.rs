use super::chunk::Chunk;
use crate::position::{Point, Utf16Point};
use crate::sum_tree::{Dimension, SeekTarget, Summary};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TextSummary {
    pub(crate) bytes: usize,
    pub(crate) chars: usize,
    pub(crate) utf16: usize,
    pub(crate) lines: Point,
    pub(crate) first_line_bytes: usize,
    pub(crate) last_line_utf16: usize,
    pub(crate) longest_row: u32,
    pub(crate) longest_row_bytes: u32,
}

impl TextSummary {
    pub(super) fn from_chunk(chunk: &Chunk) -> Self {
        let bytes = chunk.len();
        if bytes == 0 {
            return Self::default();
        }
        let raw = chunk.text.as_bytes();
        let chars = chunk.chars.count_ones() as usize;
        let utf16 = chunk.chars_utf16.count_ones() as usize;
        let line_count = chunk.line_breaks.count_ones() as usize;

        if line_count == 0 {
            return Self {
                bytes,
                chars,
                utf16,
                lines: Point::new(0, bytes),
                first_line_bytes: bytes,
                last_line_utf16: utf16,
                longest_row: 0,
                longest_row_bytes: bytes as u32,
            };
        }

        let mut bits = chunk.line_breaks;
        let mut line_start = 0usize;
        let mut row = 0u32;
        let mut first_line_bytes = 0usize;
        let mut longest_row = 0u32;
        let mut longest_row_bytes = 0u32;

        while bits != 0 {
            let term = bits.trailing_zeros() as usize;
            let content_end = if raw[term] == b'\n' && term > line_start && raw[term - 1] == b'\r' {
                term - 1
            } else {
                term
            };
            let line_len = content_end - line_start;
            if row == 0 {
                first_line_bytes = line_len;
            }
            if line_len as u32 > longest_row_bytes {
                longest_row_bytes = line_len as u32;
                longest_row = row;
            }
            line_start = term + 1;
            row += 1;
            bits &= bits - 1;
        }

        let last_line_bytes = bytes - line_start;
        let last_line_utf16 = chunk.utf16_in_range(line_start..bytes);
        if last_line_bytes as u32 > longest_row_bytes {
            longest_row_bytes = last_line_bytes as u32;
            longest_row = row;
        }

        Self {
            bytes,
            chars,
            utf16,
            lines: Point::new(line_count, last_line_bytes),
            first_line_bytes,
            last_line_utf16,
            longest_row,
            longest_row_bytes,
        }
    }

    pub(crate) fn lines_utf16(&self) -> Utf16Point {
        Utf16Point::new(self.lines.line, self.last_line_utf16)
    }
}

impl Summary for TextSummary {
    fn add_summary(&mut self, other: &Self) {
        let joined_bytes = self.lines.column + other.first_line_bytes;
        if self.lines.line == 0 {
            self.first_line_bytes = joined_bytes;
        }
        if joined_bytes as u32 > self.longest_row_bytes {
            self.longest_row_bytes = joined_bytes as u32;
            self.longest_row = self.lines.line as u32;
        }
        if other.longest_row_bytes > self.longest_row_bytes {
            self.longest_row_bytes = other.longest_row_bytes;
            self.longest_row = self.lines.line as u32 + other.longest_row;
        }
        if other.lines.line == 0 {
            self.last_line_utf16 += other.last_line_utf16;
        } else {
            self.last_line_utf16 = other.last_line_utf16;
        }
        self.lines += other.lines;
        self.bytes += other.bytes;
        self.chars += other.chars;
        self.utf16 += other.utf16;
    }
}

impl<'a> Dimension<'a, TextSummary> for usize {
    fn add_summary(&mut self, summary: &'a TextSummary) {
        *self += summary.bytes;
    }
}

impl SeekTarget<'_, TextSummary, usize> for usize {
    fn cmp(&self, cursor_location: &usize) -> Ordering {
        Ord::cmp(self, cursor_location)
    }
}

impl<'a> Dimension<'a, TextSummary> for Point {
    fn add_summary(&mut self, summary: &'a TextSummary) {
        *self += summary.lines;
    }
}

impl SeekTarget<'_, TextSummary, Point> for Point {
    fn cmp(&self, cursor_location: &Point) -> Ordering {
        Ord::cmp(self, cursor_location)
    }
}

impl<'a> Dimension<'a, TextSummary> for Utf16Point {
    fn add_summary(&mut self, summary: &'a TextSummary) {
        *self += summary.lines_utf16();
    }
}

impl SeekTarget<'_, TextSummary, Utf16Point> for Utf16Point {
    fn cmp(&self, cursor_location: &Utf16Point) -> Ordering {
        Ord::cmp(self, cursor_location)
    }
}
