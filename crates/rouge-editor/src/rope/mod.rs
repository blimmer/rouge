mod chunk;
mod text_summary;

use crate::EditError;
use crate::position::{Bias, Point, Utf16Point};
use crate::sum_tree::{Cursor, Dimension, SeekTarget, SumTree};
use chunk::{Chunk, ChunkSlice};
use std::fmt;
use std::iter::{from_fn, once};
use std::ops::{Bound, Range, RangeBounds, Sub};

pub(crate) use text_summary::TextSummary;

#[cfg(debug_assertions)]
const MAX_CHUNK_BYTES: usize = 16;

#[cfg(not(debug_assertions))]
const MAX_CHUNK_BYTES: usize = 128;

const MIN_CHUNK_BYTES: usize = MAX_CHUNK_BYTES / 2;

#[derive(Clone, Debug, Default)]
pub struct Rope {
    chunks: SumTree<Chunk>,
}

impl Rope {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len_bytes(&self) -> usize {
        self.chunks.summary().bytes
    }

    pub fn len_chars(&self) -> usize {
        self.chunks.summary().chars
    }

    pub fn len_utf16(&self) -> usize {
        self.chunks.summary().utf16
    }

    pub fn is_empty(&self) -> bool {
        self.len_bytes() == 0
    }

    pub fn line_count(&self) -> usize {
        self.chunks.summary().lines.line + 1
    }

    pub fn longest_line(&self) -> (usize, usize) {
        let s = self.chunks.summary();
        (s.longest_row as usize, s.longest_row_bytes as usize)
    }

    pub fn is_char_boundary(&self, byte: usize) -> bool {
        if byte > self.len_bytes() {
            return false;
        }
        if byte == 0 || byte == self.len_bytes() {
            return true;
        }
        let (start, item) = self.chunks.find::<usize, _>(&byte, Bias::Right);
        item.is_none_or(|chunk| chunk.is_char_boundary(byte - start))
    }

    pub fn eq_str(&self, other: &str) -> bool {
        self.eq_str_in(0..self.len_bytes(), other)
    }

    pub fn eq_str_in(&self, range: Range<usize>, other: &str) -> bool {
        range.end <= self.len_bytes()
            && range.len() == other.len()
            && chunks_eq(self.chunks_in(range), once(other))
    }

    pub fn push_str(&mut self, text: &str) {
        let mut chunks = chunk_iter(text);
        if let Some(first) = chunks.next() {
            self.push_chunk(first.as_slice());
        }
        self.chunks.extend(chunks);
    }

    pub fn append(&mut self, other: Self) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other;
            return;
        }
        let (Some(l_last), Some(r_first)) = (self.chunks.last(), other.chunks.first()) else {
            self.chunks.append(other.chunks);
            return;
        };
        let crlf_bridge = l_last.ends_with_cr() && r_first.starts_with_lf();
        let need_merge = crlf_bridge
            || l_last.len() < MIN_CHUNK_BYTES
            || l_last.len() + r_first.len() <= MAX_CHUNK_BYTES;
        if !need_merge {
            self.chunks.append(other.chunks);
            return;
        }
        self.push_chunk(r_first.as_slice());
        let mut cursor = other.chunks.cursor::<()>();
        cursor.next();
        cursor.next();
        let suffix = cursor.suffix();
        drop(cursor);
        self.chunks.append(suffix);
    }

    fn push_chunk(&mut self, mut slice: ChunkSlice<'_>) {
        if slice.is_empty() {
            return;
        }
        if let Some(last) = self.chunks.last() {
            let crlf_bridge = last.ends_with_cr() && slice.starts_with_lf();
            if crlf_bridge && last.len() == MAX_CHUNK_BYTES {
                self.chunks.update_last(Chunk::pop_trailing_cr);
                let mut first = Chunk::new("\r");
                if slice.len() < MAX_CHUNK_BYTES {
                    first.append(slice);
                    self.chunks.push(first);
                } else {
                    let mid = advance_split(slice.as_str(), MIN_CHUNK_BYTES);
                    let (left, right) = slice.split_at(mid);
                    first.append(left);
                    self.chunks.push(first);
                    self.chunks.push(right.to_chunk());
                }
                return;
            }
            if crlf_bridge
                || last.len() < MIN_CHUNK_BYTES
                || last.len() + slice.len() <= MAX_CHUNK_BYTES
            {
                let take = if last.len() + slice.len() <= MAX_CHUNK_BYTES {
                    slice.len()
                } else {
                    let target = MIN_CHUNK_BYTES
                        .saturating_sub(last.len())
                        .max(usize::from(crlf_bridge));
                    advance_split(slice.as_str(), target)
                };
                let (head, tail) = slice.split_at(take);
                self.chunks.update_last(|chunk| chunk.append(head));
                slice = tail;
            }
        }
        if !slice.is_empty() {
            self.chunks.push(slice.to_chunk());
        }
    }

    pub fn replace(&mut self, range: Range<usize>, text: &str) -> Result<(), EditError> {
        if range.start > range.end || range.end > self.len_bytes() {
            return Err(EditError::InvalidRange);
        }
        let mut cursor = RopeCursor::new(self, 0)?;
        let mut next = cursor.slice(range.start)?;
        cursor.seek_forward(range.end)?;
        next.push_str(text);
        next.append(cursor.suffix());
        *self = next;
        Ok(())
    }

    pub fn slice(&self, range: impl RangeBounds<usize>) -> Result<Self, EditError> {
        let len = self.len_bytes();
        let start = match range.start_bound() {
            Bound::Included(&n) => n,
            Bound::Excluded(&n) => n.checked_add(1).ok_or(EditError::InvalidRange)?,
            Bound::Unbounded => 0,
        };
        let end = match range.end_bound() {
            Bound::Included(&n) => n.checked_add(1).ok_or(EditError::InvalidRange)?,
            Bound::Excluded(&n) => n,
            Bound::Unbounded => len,
        };
        if start > end || end > len {
            return Err(EditError::InvalidRange);
        }
        if start == 0 && end == len {
            return Ok(self.clone());
        }
        let mut cursor = RopeCursor::new(self, start)?;
        cursor.slice(end)
    }

    pub fn chunks(&self) -> Chunks<'_> {
        self.chunks_in(0..self.len_bytes())
    }

    pub fn chunks_in(&self, range: Range<usize>) -> Chunks<'_> {
        let end = range.end.min(self.len_bytes());
        let start = range.start.min(end);
        let mut cursor = self.chunks.cursor::<usize>();
        if start < end {
            cursor.seek(&start, Bias::Right);
        }
        Chunks { cursor, start, end }
    }

    pub fn to_offset(&self, pos: impl ToOffset) -> Result<usize, EditError> {
        pos.to_offset(self)
    }

    pub fn to_point(&self, pos: impl ToOffset) -> Result<Point, EditError> {
        Ok(self.locate(pos.to_offset(self)?)?.0)
    }

    pub fn to_utf16_point(&self, pos: impl ToOffset) -> Result<Utf16Point, EditError> {
        Ok(self.locate(pos.to_offset(self)?)?.1)
    }

    pub fn clip_offset(&self, pos: impl ToOffset, bias: Bias) -> usize {
        pos.clip_offset(self, bias)
    }

    pub fn clip_point(&self, pos: impl ToOffset, bias: Bias) -> Point {
        self.locate(pos.clip_offset(self, bias))
            .map_or_default(|(point, _)| point)
    }

    pub fn clip_utf16_point(&self, pos: impl ToOffset, bias: Bias) -> Utf16Point {
        self.locate(pos.clip_offset(self, bias))
            .map_or_default(|(_, point)| point)
    }

    pub fn line_range(&self, line: usize) -> Result<Range<usize>, EditError> {
        if line >= self.line_count() {
            return Err(EditError::InvalidPoint);
        }
        let start = self.line_start_byte(line);
        let mut cursor = self.chunks.cursor::<usize>();
        cursor.seek(&start, Bias::Right);
        let mut end = start;
        while let Some(chunk) = cursor.item() {
            let chunk_start = *cursor.start();
            let local_start = start.saturating_sub(chunk_start);
            let (local_end, found_break) = chunk.line_end_excluding_break(local_start);
            end = chunk_start + local_end;
            if found_break {
                break;
            }
            cursor.next();
        }
        Ok(start..end)
    }

    fn line_start_byte(&self, line: usize) -> usize {
        if line == 0 {
            return 0;
        }
        let target = Point::new(line, 0);
        let ((start_point, start_byte), item) =
            self.chunks.find::<(Point, usize), _>(&target, Bias::Left);
        if start_point.line == line {
            return start_byte;
        }
        let Some(chunk) = item else {
            return self.len_bytes();
        };
        let needed = line - start_point.line;
        start_byte + chunk.nth_line_start(needed).unwrap_or(chunk.len())
    }

    fn locate(&self, byte: usize) -> Result<(Point, Utf16Point), EditError> {
        if byte > self.len_bytes() {
            return Err(EditError::InvalidRange);
        }
        let ((chunk_byte, point, utf16), item) = self
            .chunks
            .find::<(usize, Point, Utf16Point), _>(&byte, Bias::Right);
        let Some(chunk) = item else {
            return Ok((point, utf16));
        };
        let local = byte - chunk_byte;
        if !chunk.is_char_boundary(local) {
            return Err(EditError::InvalidRange);
        }
        if chunk.is_mid_crlf(local) {
            return Err(EditError::InvalidPoint);
        }
        let (delta_point, delta_utf16) = chunk.offset_to_points(local);
        Ok((point + delta_point, utf16 + delta_utf16))
    }

    fn seek_point<T: Coordinate>(
        &self,
        target: T,
        resolve: impl Fn(ChunkSlice<'_>, usize) -> Option<usize>,
    ) -> Option<usize> {
        if target.line() >= self.line_count() {
            return None;
        }
        let ((at, base), item) = self.chunks.find::<(T, usize), _>(&target, Bias::Right);
        let Some(chunk) = item else {
            return (at == target).then_some(base);
        };
        let overshoot = target - at;
        let line_start = chunk.nth_line_start(overshoot.line())?;
        let (line_end, _) = chunk.line_end_excluding_break(line_start);
        resolve(chunk.slice(line_start..line_end), overshoot.column())
            .map(|local| base + line_start + local)
    }

    fn clip_byte_offset(&self, byte: usize, bias: Bias) -> usize {
        if byte == 0 {
            return 0;
        }
        if byte >= self.len_bytes() {
            return self.len_bytes();
        }
        let (chunk_start, item) = self.chunks.find::<usize, _>(&byte, Bias::Right);
        let Some(chunk) = item else {
            return self.len_bytes();
        };
        chunk_start + chunk.clip_byte(byte - chunk_start, bias)
    }
}

struct RopeCursor<'a> {
    rope_len: usize,
    chunks: Cursor<'a, Chunk, usize>,
    offset: usize,
}

impl<'a> RopeCursor<'a> {
    fn new(rope: &'a Rope, offset: usize) -> Result<Self, EditError> {
        let rope_len = rope.len_bytes();
        if offset > rope_len {
            return Err(EditError::InvalidRange);
        }
        let mut chunks = rope.chunks.cursor::<usize>();
        chunks.seek(&offset, Bias::Right);
        if let Some(chunk) = chunks.item()
            && !chunk.is_char_boundary(offset - *chunks.start())
        {
            return Err(EditError::InvalidRange);
        }
        Ok(Self {
            rope_len,
            chunks,
            offset,
        })
    }

    fn seek_forward(&mut self, end_offset: usize) -> Result<(), EditError> {
        if end_offset < self.offset || end_offset > self.rope_len {
            return Err(EditError::InvalidRange);
        }
        if end_offset >= self.chunks.end() {
            self.chunks.seek_forward(&end_offset, Bias::Right);
        }
        if let Some(chunk) = self.chunks.item()
            && !chunk.is_char_boundary(end_offset - *self.chunks.start())
        {
            return Err(EditError::InvalidRange);
        }
        self.offset = end_offset;
        Ok(())
    }

    fn slice(&mut self, end_offset: usize) -> Result<Rope, EditError> {
        if end_offset < self.offset || end_offset > self.rope_len {
            return Err(EditError::InvalidRange);
        }
        if end_offset == self.offset {
            return Ok(Rope::new());
        }
        let mut out = Rope::new();
        if let Some(start_chunk) = self.chunks.item() {
            let chunk_start = *self.chunks.start();
            let chunk_end = chunk_start + start_chunk.len();
            let start_ix = self.offset - chunk_start;
            if end_offset <= chunk_end {
                let end_ix = end_offset - chunk_start;
                if !start_chunk.is_char_boundary(end_ix) {
                    return Err(EditError::InvalidRange);
                }
                out.push_chunk(start_chunk.slice(start_ix..end_ix));
                if end_offset == chunk_end {
                    self.chunks.next();
                }
                self.offset = end_offset;
                return Ok(out);
            }
            if start_ix == 0 {
                out.chunks.push(start_chunk.clone());
            } else {
                out.push_chunk(start_chunk.slice(start_ix..start_chunk.len()));
            }
            self.chunks.next();
        }
        let middle = self.chunks.slice(&end_offset, Bias::Right);
        out.append(Rope { chunks: middle });
        if let Some(end_chunk) = self.chunks.item() {
            let end_ix = end_offset - *self.chunks.start();
            if end_ix > 0 {
                if !end_chunk.is_char_boundary(end_ix) {
                    return Err(EditError::InvalidRange);
                }
                out.push_chunk(end_chunk.slice(0..end_ix));
            }
        }
        self.offset = end_offset;
        Ok(out)
    }

    fn suffix(mut self) -> Rope {
        if self.offset >= self.rope_len {
            return Rope::new();
        }
        let mut out = Rope::new();
        if let Some(start_chunk) = self.chunks.item() {
            let start_ix = self.offset - *self.chunks.start();
            if start_ix == 0 {
                return Rope {
                    chunks: self.chunks.suffix(),
                };
            }
            out.push_chunk(start_chunk.slice(start_ix..start_chunk.len()));
            self.chunks.next();
        }
        out.append(Rope {
            chunks: self.chunks.suffix(),
        });
        out
    }
}

trait Coordinate:
    for<'a> Dimension<'a, TextSummary>
    + for<'a> SeekTarget<'a, TextSummary, Self>
    + Sub<Output = Self>
    + Copy
    + PartialEq
{
    fn line(&self) -> usize;

    fn column(&self) -> usize;
}

impl Coordinate for Point {
    fn line(&self) -> usize {
        self.line
    }

    fn column(&self) -> usize {
        self.column
    }
}

impl Coordinate for Utf16Point {
    fn line(&self) -> usize {
        self.line
    }

    fn column(&self) -> usize {
        self.column
    }
}

pub trait ToOffset {
    fn to_offset(&self, rope: &Rope) -> Result<usize, EditError>;

    fn clip_offset(&self, rope: &Rope, bias: Bias) -> usize;
}

impl ToOffset for usize {
    fn to_offset(&self, rope: &Rope) -> Result<usize, EditError> {
        if rope.is_char_boundary(*self) {
            Ok(*self)
        } else {
            Err(EditError::InvalidRange)
        }
    }

    fn clip_offset(&self, rope: &Rope, bias: Bias) -> usize {
        rope.clip_byte_offset(*self, bias)
    }
}

impl ToOffset for Point {
    fn to_offset(&self, rope: &Rope) -> Result<usize, EditError> {
        rope.seek_point(*self, |line, needed| {
            (needed <= line.len() && line.is_char_boundary(needed)).then_some(needed)
        })
        .ok_or(EditError::InvalidPoint)
    }

    fn clip_offset(&self, rope: &Rope, bias: Bias) -> usize {
        rope.seek_point(*self, |line, needed| {
            Some(line.clip_byte(needed.min(line.len()), bias))
        })
        .unwrap_or(rope.len_bytes())
    }
}

impl ToOffset for Utf16Point {
    fn to_offset(&self, rope: &Rope) -> Result<usize, EditError> {
        rope.seek_point(*self, |line, needed| line.utf16_to_byte(needed))
            .ok_or(EditError::InvalidPoint)
    }

    fn clip_offset(&self, rope: &Rope, bias: Bias) -> usize {
        rope.seek_point(*self, |line, needed| Some(line.clip_utf16(needed, bias)))
            .unwrap_or(rope.len_bytes())
    }
}

pub struct Chunks<'a> {
    cursor: Cursor<'a, Chunk, usize>,
    start: usize,
    end: usize,
}

impl<'a> Iterator for Chunks<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        if self.start >= self.end {
            return None;
        }
        while let Some(chunk) = self.cursor.item() {
            let chunk_start = *self.cursor.start();
            if chunk_start >= self.end {
                return None;
            }
            let lo = self.start.saturating_sub(chunk_start);
            let hi = (self.end - chunk_start).min(chunk.len());
            self.cursor.next();
            if lo < hi {
                return Some(&chunk.as_str()[lo..hi]);
            }
        }
        None
    }
}

impl From<&str> for Rope {
    fn from(value: &str) -> Self {
        let mut rope = Self::new();
        rope.push_str(value);
        rope
    }
}

impl From<String> for Rope {
    fn from(value: String) -> Self {
        Self::from(value.as_str())
    }
}

impl PartialEq for Rope {
    fn eq(&self, other: &Self) -> bool {
        self.len_bytes() == other.len_bytes() && chunks_eq(self.chunks(), other.chunks())
    }
}

impl Eq for Rope {}

impl PartialEq<str> for Rope {
    fn eq(&self, other: &str) -> bool {
        self.eq_str(other)
    }
}

impl PartialEq<&str> for Rope {
    fn eq(&self, other: &&str) -> bool {
        self.eq_str(other)
    }
}

impl fmt::Display for Rope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for chunk in self.chunks() {
            f.write_str(chunk)?;
        }
        Ok(())
    }
}

fn chunks_eq<'a>(
    left: impl Iterator<Item = &'a str>,
    right: impl Iterator<Item = &'a str>,
) -> bool {
    let mut left = left.map(str::as_bytes);
    let mut right = right.map(str::as_bytes);
    let (mut l, mut r): (&[u8], &[u8]) = (&[], &[]);
    loop {
        if l.is_empty() {
            l = left.next().unwrap_or_default();
        }
        if r.is_empty() {
            r = right.next().unwrap_or_default();
        }
        if l.is_empty() || r.is_empty() {
            return l.is_empty() && r.is_empty();
        }
        let take = l.len().min(r.len());
        if l[..take] != r[..take] {
            return false;
        }
        l = &l[take..];
        r = &r[take..];
    }
}

fn chunk_iter(mut text: &str) -> impl Iterator<Item = Chunk> + '_ {
    from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let split = choose_chunk_split(text);
        let (head, tail) = text.split_at(split);
        text = tail;
        Some(Chunk::new(head))
    })
}

fn choose_chunk_split(text: &str) -> usize {
    if text.len() <= MAX_CHUNK_BYTES {
        return text.len();
    }
    let raw = text.as_bytes();
    let target = if text.len() <= MAX_CHUNK_BYTES + MIN_CHUNK_BYTES {
        text.len() / 2
    } else {
        MAX_CHUNK_BYTES
    };
    let mut end = target.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    if end > 0 && end < raw.len() && raw[end - 1] == b'\r' && raw[end] == b'\n' {
        end -= 1;
    }
    if end == 0 {
        if raw.len() >= 2 && raw[0] == b'\r' && raw[1] == b'\n' {
            return 2;
        }
        return text.chars().next().map_or(text.len(), char::len_utf8);
    }
    end
}

fn advance_split(text: &str, mut offset: usize) -> usize {
    let raw = text.as_bytes();
    while offset < raw.len() && !text.is_char_boundary(offset) {
        offset += 1;
    }
    if offset > 0 && offset < raw.len() && raw[offset - 1] == b'\r' && raw[offset] == b'\n' {
        offset += 1;
    }
    offset
}
