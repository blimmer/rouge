use super::MAX_CHUNK_BYTES;
use super::text_summary::TextSummary;
use crate::position::{Bias, Point, Utf16Point};
use crate::sum_tree::Item;
use arrayvec::ArrayString;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Chunk {
    pub(super) text: ArrayString<MAX_CHUNK_BYTES>,
    pub(super) chars: u128,
    pub(super) chars_utf16: u128,
    pub(super) line_breaks: u128,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ChunkSlice<'a> {
    pub(super) text: &'a str,
    pub(super) chars: u128,
    pub(super) chars_utf16: u128,
    pub(super) line_breaks: u128,
}

impl Chunk {
    pub(super) fn new(text: &str) -> Self {
        let mut buf = ArrayString::new();
        buf.push_str(text);
        let raw = text.as_bytes();
        let mut chars = 0u128;
        let mut four_byte = 0u128;
        let mut line_breaks = 0u128;
        for (idx, &byte) in raw.iter().enumerate() {
            let bit = 1u128 << idx;
            if byte.cast_signed() >= -0x40 {
                chars |= bit;
            }
            if byte >= 240 {
                four_byte |= bit;
            }
            if byte == b'\n' || (byte == b'\r' && raw.get(idx + 1) != Some(&b'\n')) {
                line_breaks |= bit;
            }
        }
        Self {
            text: buf,
            chars,
            chars_utf16: chars | (four_byte << 1),
            line_breaks,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.text.len()
    }

    pub(super) fn as_str(&self) -> &str {
        self.text.as_str()
    }

    pub(super) fn as_slice(&self) -> ChunkSlice<'_> {
        ChunkSlice {
            text: self.text.as_str(),
            chars: self.chars,
            chars_utf16: self.chars_utf16,
            line_breaks: self.line_breaks,
        }
    }

    pub(super) fn slice(&self, range: Range<usize>) -> ChunkSlice<'_> {
        self.as_slice().slice(range)
    }

    pub(super) fn append(&mut self, slice: ChunkSlice<'_>) {
        if slice.is_empty() {
            return;
        }
        let base = self.text.len();
        if base > 0 && self.ends_with_cr() && slice.starts_with_lf() {
            self.line_breaks &= !(1u128 << (base - 1));
        }
        self.chars |= slice.chars << base;
        self.chars_utf16 |= slice.chars_utf16 << base;
        self.line_breaks |= slice.line_breaks << base;
        self.text.push_str(slice.text);
    }

    pub(super) fn pop_trailing_cr(&mut self) {
        let idx = self.text.len() - 1;
        let mask = prefix_mask(idx);
        self.text.pop();
        self.chars &= mask;
        self.chars_utf16 &= mask;
        self.line_breaks &= mask;
    }

    pub(super) fn ends_with_cr(&self) -> bool {
        self.text.as_bytes().last() == Some(&b'\r')
    }

    pub(super) fn starts_with_lf(&self) -> bool {
        self.text.as_bytes().first() == Some(&b'\n')
    }

    pub(super) fn is_char_boundary(&self, byte: usize) -> bool {
        self.as_slice().is_char_boundary(byte)
    }

    pub(super) fn is_mid_crlf(&self, byte: usize) -> bool {
        self.as_slice().is_mid_crlf(byte)
    }

    pub(super) fn utf16_in_range(&self, range: Range<usize>) -> usize {
        (self.chars_utf16 & range_mask(range.start, range.end)).count_ones() as usize
    }

    pub(super) fn offset_to_points(&self, byte: usize) -> (Point, Utf16Point) {
        let mask = prefix_mask(byte);
        let breaks_masked = self.line_breaks & mask;
        let breaks = breaks_masked.count_ones() as usize;
        if breaks == 0 {
            return (
                Point::new(0, byte),
                Utf16Point::new(0, (self.chars_utf16 & mask).count_ones() as usize),
            );
        }
        let line_start = 128 - breaks_masked.leading_zeros() as usize;
        (
            Point::new(breaks, byte - line_start),
            Utf16Point::new(breaks, self.utf16_in_range(line_start..byte)),
        )
    }

    pub(super) fn nth_line_start(&self, breaks_needed: usize) -> Option<usize> {
        if breaks_needed == 0 {
            return Some(0);
        }
        if breaks_needed > self.line_breaks.count_ones() as usize {
            return None;
        }
        Some(nth_set_bit(self.line_breaks, breaks_needed) + 1)
    }

    pub(super) fn line_end_excluding_break(&self, line_start: usize) -> (usize, bool) {
        let after = self.line_breaks & !prefix_mask(line_start);
        if after == 0 {
            (self.len(), false)
        } else {
            let term = after.trailing_zeros() as usize;
            let raw = self.text.as_bytes();
            let end = if raw[term] == b'\n' && term > line_start && raw[term - 1] == b'\r' {
                term - 1
            } else {
                term
            };
            (end, true)
        }
    }

    pub(super) fn clip_byte(&self, byte: usize, bias: Bias) -> usize {
        self.as_slice().clip_byte(byte, bias)
    }
}

impl<'a> ChunkSlice<'a> {
    fn empty() -> Self {
        Self {
            text: "",
            chars: 0,
            chars_utf16: 0,
            line_breaks: 0,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.text.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub(super) fn as_str(&self) -> &'a str {
        self.text
    }

    pub(super) fn starts_with_lf(&self) -> bool {
        self.text.as_bytes().first() == Some(&b'\n')
    }

    pub(super) fn to_chunk(self) -> Chunk {
        let mut text = ArrayString::new();
        text.push_str(self.text);
        Chunk {
            text,
            chars: self.chars,
            chars_utf16: self.chars_utf16,
            line_breaks: self.line_breaks,
        }
    }

    pub(super) fn split_at(self, mid: usize) -> (Self, Self) {
        if mid == 0 {
            return (Self::empty(), self);
        }
        if mid == self.len() {
            return (self, Self::empty());
        }
        let mask = prefix_mask(mid);
        let (left_text, right_text) = self.text.split_at(mid);
        let mut left_breaks = self.line_breaks & mask;
        if left_text.as_bytes().last() == Some(&b'\r') {
            left_breaks |= 1u128 << (mid - 1);
        }
        let left = Self {
            text: left_text,
            chars: self.chars & mask,
            chars_utf16: self.chars_utf16 & mask,
            line_breaks: left_breaks,
        };
        let right = Self {
            text: right_text,
            chars: self.chars >> mid,
            chars_utf16: self.chars_utf16 >> mid,
            line_breaks: self.line_breaks >> mid,
        };
        (left, right)
    }

    pub(super) fn slice(self, range: Range<usize>) -> Self {
        if range.start >= range.end {
            return Self::empty();
        }
        let text = &self.text[range.clone()];
        let mask = range_mask(range.start, range.end);
        let mut line_breaks = (self.line_breaks & mask) >> range.start;
        if text.as_bytes().last() == Some(&b'\r') {
            line_breaks |= 1u128 << (text.len() - 1);
        }
        Self {
            text,
            chars: (self.chars & mask) >> range.start,
            chars_utf16: (self.chars_utf16 & mask) >> range.start,
            line_breaks,
        }
    }

    pub(super) fn is_char_boundary(&self, byte: usize) -> bool {
        byte == self.len() || (byte < self.len() && ((self.chars >> byte) & 1) == 1)
    }

    pub(super) fn is_mid_crlf(&self, byte: usize) -> bool {
        let raw = self.text.as_bytes();
        byte > 0 && byte < raw.len() && raw[byte - 1] == b'\r' && raw[byte] == b'\n'
    }

    pub(super) fn len_utf16(&self) -> usize {
        self.chars_utf16.count_ones() as usize
    }

    pub(super) fn utf16_to_byte(&self, target_utf16: usize) -> Option<usize> {
        let total = self.len_utf16();
        if target_utf16 == 0 {
            return Some(0);
        }
        if target_utf16 == total {
            return Some(self.len());
        }
        if target_utf16 > total {
            return None;
        }
        let pos = nth_set_bit(self.chars_utf16, target_utf16 + 1);
        self.is_char_boundary(pos).then_some(pos)
    }

    pub(super) fn clip_utf16(&self, target_utf16: usize, bias: Bias) -> usize {
        let total = self.len_utf16();
        if target_utf16 == 0 {
            return 0;
        }
        if target_utf16 >= total {
            return self.len();
        }
        let pos = nth_set_bit(self.chars_utf16, target_utf16 + 1);
        if self.is_char_boundary(pos) {
            pos
        } else {
            match bias {
                Bias::Left => pos - 1,
                Bias::Right => pos + 3,
            }
        }
    }

    pub(super) fn clip_byte(&self, byte: usize, bias: Bias) -> usize {
        let clamped = byte.min(self.len());
        if self.is_mid_crlf(clamped) {
            return match bias {
                Bias::Left => clamped - 1,
                Bias::Right => clamped + 1,
            };
        }
        if self.is_char_boundary(clamped) {
            return clamped;
        }
        match bias {
            Bias::Left => {
                let before = self.chars & prefix_mask(clamped);
                if before == 0 {
                    0
                } else {
                    127 - before.leading_zeros() as usize
                }
            }
            Bias::Right => {
                let after = self.chars & !prefix_mask(clamped);
                if after == 0 {
                    self.len()
                } else {
                    after.trailing_zeros() as usize
                }
            }
        }
    }
}

fn prefix_mask(byte: usize) -> u128 {
    if byte == 0 {
        0
    } else if byte >= 128 {
        u128::MAX
    } else {
        (1u128 << byte) - 1
    }
}

fn range_mask(start: usize, end: usize) -> u128 {
    if start >= end {
        0
    } else {
        prefix_mask(end) & !prefix_mask(start)
    }
}

fn nth_set_bit(value: u128, n: usize) -> usize {
    let low = value as u64;
    let high = (value >> 64) as u64;
    let low_count = low.count_ones() as usize;
    if n > low_count {
        64 + nth_set_bit_u64(high, (n - low_count) as u64) as usize
    } else {
        nth_set_bit_u64(low, n as u64) as usize
    }
}

fn nth_set_bit_u64(value: u64, mut rank: u64) -> u64 {
    let bits = value.reverse_bits();
    let mut shift = 64u64;

    let pairs = bits - ((bits >> 1) & (u64::MAX / 3));
    let nibbles = (pairs & (u64::MAX / 5)) + ((pairs >> 2) & (u64::MAX / 5));
    let bytes = (nibbles + (nibbles >> 4)) & (u64::MAX / 0x11);
    let words = (bytes + (bytes >> 8)) & (u64::MAX / 0x101);

    let count = (words >> 32) + (words >> 48);
    shift -= (count.wrapping_sub(rank) & 256) >> 3;
    rank -= count & (count.wrapping_sub(rank) >> 8);

    let count = (words >> (shift - 16)) & 0xff;
    shift -= (count.wrapping_sub(rank) & 256) >> 4;
    rank -= count & (count.wrapping_sub(rank) >> 8);

    let count = (bytes >> (shift - 8)) & 0xf;
    shift -= (count.wrapping_sub(rank) & 256) >> 5;
    rank -= count & (count.wrapping_sub(rank) >> 8);

    let count = (nibbles >> (shift - 4)) & 0x7;
    shift -= (count.wrapping_sub(rank) & 256) >> 6;
    rank -= count & (count.wrapping_sub(rank) >> 8);

    let count = (pairs >> (shift - 2)) & 0x3;
    shift -= (count.wrapping_sub(rank) & 256) >> 7;
    rank -= count & (count.wrapping_sub(rank) >> 8);

    let count = (bits >> (shift - 1)) & 0x1;
    shift -= (count.wrapping_sub(rank) & 256) >> 8;

    64 - shift
}

impl Item for Chunk {
    type Summary = TextSummary;

    fn summary(&self) -> Self::Summary {
        TextSummary::from_chunk(self)
    }
}
