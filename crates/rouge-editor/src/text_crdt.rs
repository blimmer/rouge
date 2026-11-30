use crate::id::{ByteId, Locator, OpId, Version};
use crate::position::{Anchor, Bias, Edit};
use crate::rope::Rope;
use crate::sum_tree::{Dimension, Item, SeekTarget, SumTree, Summary};
use crate::sync::Span;
use crate::tree_map::TreeMap;
use smallvec::SmallVec;
use std::cmp::Ordering;
use std::ops::Range;

#[derive(Clone, Debug)]
struct Fragment {
    locator: Locator,
    id: OpId,
    offset: u32,
    len: u32,
    toggles: SmallVec<[(OpId, bool); 1]>,
}

impl Fragment {
    fn end(&self) -> u32 {
        self.offset + self.len
    }

    fn visible(&self) -> bool {
        self.toggles.last().is_none_or(|toggle| toggle.1)
    }

    fn visible_at(&self, version: &Version) -> bool {
        version.observed(self.id)
            && self
                .toggles
                .iter()
                .rev()
                .find(|toggle| version.observed(toggle.0))
                .is_none_or(|toggle| toggle.1)
    }
}

#[derive(Clone, Debug, Default)]
struct FragmentSummary {
    visible: usize,
    deleted: usize,
    max_locator: Locator,
    version: Version,
}

impl Summary for FragmentSummary {
    fn add_summary(&mut self, other: &Self) {
        self.visible += other.visible;
        self.deleted += other.deleted;
        if other.max_locator > self.max_locator {
            self.max_locator.clone_from(&other.max_locator);
        }
        self.version.merge(&other.version);
    }
}

impl Item for Fragment {
    type Summary = FragmentSummary;

    fn summary(&self) -> Self::Summary {
        let len = self.len as usize;
        let (visible, deleted) = if self.visible() { (len, 0) } else { (0, len) };
        let mut version = Version::new();
        version.observe(self.id);
        for toggle in &self.toggles {
            version.observe(toggle.0);
        }
        FragmentSummary {
            visible,
            deleted,
            max_locator: self.locator.clone(),
            version,
        }
    }
}

impl<'a> Dimension<'a, FragmentSummary> for usize {
    fn add_summary(&mut self, summary: &'a FragmentSummary) {
        *self += summary.visible;
    }
}

impl SeekTarget<'_, FragmentSummary, usize> for usize {
    fn cmp(&self, position: &usize) -> Ordering {
        Ord::cmp(self, position)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Deleted(usize);

impl<'a> Dimension<'a, FragmentSummary> for Deleted {
    fn add_summary(&mut self, summary: &'a FragmentSummary) {
        self.0 += summary.deleted;
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct LocatorRef<'a>(Option<&'a Locator>);

impl<'a> Dimension<'a, FragmentSummary> for LocatorRef<'a> {
    fn add_summary(&mut self, summary: &'a FragmentSummary) {
        if self.0.is_none_or(|current| summary.max_locator > *current) {
            self.0 = Some(&summary.max_locator);
        }
    }
}

impl<'a> SeekTarget<'a, FragmentSummary, LocatorRef<'a>> for Locator {
    fn cmp(&self, position: &LocatorRef<'a>) -> Ordering {
        position
            .0
            .map_or(Ordering::Greater, |locator| Ord::cmp(self, locator))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TextCrdt {
    visible: Rope,
    deleted: Rope,
    fragments: SumTree<Fragment>,
    pieces: TreeMap<(OpId, u32), Locator>,
}

impl TextCrdt {
    pub(crate) fn rope(&self) -> &Rope {
        &self.visible
    }

    fn find(&self, byte: ByteId) -> Option<(&Fragment, usize, usize)> {
        let (key, locator) = self.pieces.get_le(&(byte.op, byte.offset))?;
        if key.0 != byte.op {
            return None;
        }
        let ((_, visible, deleted), fragment) = self
            .fragments
            .find::<(LocatorRef<'_>, usize, Deleted), _>(locator, Bias::Left);
        let fragment = fragment?;
        (byte.offset < fragment.end()).then_some((fragment, visible, deleted.0))
    }

    pub(crate) fn contains(&self, byte: ByteId) -> bool {
        self.find(byte).is_some()
    }

    pub(crate) fn offset_of(&self, byte: ByteId) -> Option<(usize, bool)> {
        let (fragment, start, _) = self.find(byte)?;
        Some(if fragment.visible() {
            (start + (byte.offset - fragment.offset) as usize, true)
        } else {
            (start, false)
        })
    }

    pub(crate) fn byte_at(&self, offset: usize) -> Option<ByteId> {
        let (start, fragment) = self.fragments.find::<usize, _>(&offset, Bias::Right);
        let fragment = fragment?;
        let local = (offset - start) as u32;
        Some(ByteId::new(fragment.id, fragment.offset + local))
    }

    pub(crate) fn anchor_at(&self, offset: usize, bias: Bias) -> Anchor {
        let byte = match bias {
            Bias::Left => offset.checked_sub(1).and_then(|at| self.byte_at(at)),
            Bias::Right => self.byte_at(offset),
        };
        Anchor { byte, bias }
    }

    pub(crate) fn resolve(&self, anchor: Anchor) -> Option<usize> {
        let Some(byte) = anchor.byte else {
            return Some(match anchor.bias {
                Bias::Left => 0,
                Bias::Right => self.visible.len_bytes(),
            });
        };
        let (offset, visible) = self.offset_of(byte)?;
        Some(offset + usize::from(visible && anchor.bias == Bias::Left))
    }

    pub(crate) fn spans_in(&self, range: Range<usize>) -> Vec<Span> {
        let mut spans = Vec::new();
        let mut cursor = self.fragments.cursor::<usize>();
        cursor.seek(&range.start, Bias::Right);
        while let Some(fragment) = cursor.item() {
            let start = *cursor.start();
            if start >= range.end {
                break;
            }
            if fragment.visible() {
                let from = range.start.max(start) - start;
                let to = range.end.min(start + fragment.len as usize) - start;
                let byte = ByteId::new(fragment.id, fragment.offset + from as u32);
                push_span(&mut spans, byte, (to - from) as u32);
            }
            cursor.next();
        }
        spans
    }

    pub(crate) fn spans_where(&self, spans: &[Span], visible: bool) -> Vec<Span> {
        let mut out = Vec::new();
        for span in spans {
            let end = span.start.offset + span.len;
            let mut offset = span.start.offset;
            while offset < end {
                let byte = ByteId::new(span.start.op, offset);
                let Some((fragment, ..)) = self.find(byte) else {
                    break;
                };
                let stop = fragment.end().min(end);
                if fragment.visible() == visible {
                    push_span(&mut out, byte, stop - offset);
                }
                offset = stop;
            }
        }
        out
    }

    pub(crate) fn insert(&mut self, id: OpId, origin: Option<ByteId>, text: &str) -> Option<Edit> {
        if text.is_empty() || self.pieces.get(&(id, 0)).is_some() {
            return None;
        }
        let after = match origin {
            Some(origin) => {
                self.split(ByteId::new(origin.op, origin.offset + 1));
                let (fragment, ..) = self.find(origin)?;
                Some(fragment.locator.clone())
            }
            None => None,
        };
        let mut cursor = self.fragments.cursor::<LocatorRef<'_>>();
        let mut next = match &after {
            Some(locator) => {
                let mut prefix = cursor.slice(locator, Bias::Left);
                prefix.extend(cursor.item().cloned());
                prefix
            }
            None => SumTree::default(),
        };
        cursor.next();
        while let Some(fragment) = cursor.item()
            && fragment.id > id
        {
            next.push(fragment.clone());
            cursor.next();
        }
        let at = next.summary().visible;
        let left = next
            .last()
            .map_or_else(Locator::min, |fragment| fragment.locator.clone());
        let right = cursor
            .item()
            .map_or_else(Locator::max, |fragment| fragment.locator.clone());
        let locator = Locator::between(&left, &right);
        self.pieces.insert((id, 0), locator.clone());
        next.push(Fragment {
            locator,
            id,
            offset: 0,
            len: text.len() as u32,
            toggles: SmallVec::new(),
        });
        next.append(cursor.suffix());
        drop(cursor);
        self.fragments = next;
        let _ = self.visible.replace(at..at, text);
        Some(Edit {
            old: at..at,
            new: at..at + text.len(),
        })
    }

    pub(crate) fn set_visible(&mut self, id: OpId, spans: &[Span], visible: bool) -> Vec<Edit> {
        let mut edits = Vec::new();
        for span in spans {
            let end = span.start.offset + span.len;
            self.split(span.start);
            self.split(ByteId::new(span.start.op, end));
            let mut offset = span.start.offset;
            while offset < end {
                let Some((fragment, ..)) = self.find(ByteId::new(span.start.op, offset)) else {
                    break;
                };
                let (locator, stop) = (fragment.locator.clone(), fragment.end());
                edits.extend(self.toggle(&locator, id, visible));
                offset = stop;
            }
        }
        edits
    }

    fn split(&mut self, byte: ByteId) {
        let Some((fragment, ..)) = self.find(byte) else {
            return;
        };
        if fragment.offset == byte.offset {
            return;
        }
        let locator = fragment.locator.clone();
        let mut cursor = self.fragments.cursor::<LocatorRef<'_>>();
        let mut next = cursor.slice(&locator, Bias::Left);
        let Some(mut left) = cursor.item().cloned() else {
            return;
        };
        cursor.next();
        let after = cursor
            .item()
            .map_or_else(Locator::max, |fragment| fragment.locator.clone());
        let mut right = left.clone();
        right.locator = Locator::between(&left.locator, &after);
        right.offset = byte.offset;
        right.len = left.end() - byte.offset;
        left.len = byte.offset - left.offset;
        self.pieces
            .insert((byte.op, byte.offset), right.locator.clone());
        next.push(left);
        next.push(right);
        next.append(cursor.suffix());
        drop(cursor);
        self.fragments = next;
    }

    fn toggle(&mut self, locator: &Locator, id: OpId, visible: bool) -> Option<Edit> {
        let mut cursor = self.fragments.cursor::<(LocatorRef<'_>, usize, Deleted)>();
        let mut next = cursor.slice(locator, Bias::Left);
        let mut fragment = cursor.item()?.clone();
        let (at, gone) = (cursor.start().1, cursor.start().2.0);
        cursor.next();
        let index = fragment.toggles.partition_point(|toggle| toggle.0 < id);
        if fragment
            .toggles
            .get(index)
            .is_some_and(|toggle| toggle.0 == id)
        {
            return None;
        }
        let was = fragment.visible();
        fragment.toggles.insert(index, (id, visible));
        let now = fragment.visible();
        let len = fragment.len as usize;
        next.push(fragment);
        next.append(cursor.suffix());
        drop(cursor);
        self.fragments = next;
        if was && !now {
            transfer(&mut self.visible, at..at + len, &mut self.deleted, gone);
            return Some(Edit {
                old: at..at + len,
                new: at..at,
            });
        }
        if now && !was {
            transfer(&mut self.deleted, gone..gone + len, &mut self.visible, at);
            return Some(Edit {
                old: at..at,
                new: at..at + len,
            });
        }
        None
    }

    pub(crate) fn edits_since(&self, since: &Version) -> Vec<Edit> {
        let stale = |summary: &FragmentSummary| !since.dominates(&summary.version);
        let mut edits: Vec<Edit> = Vec::new();
        let (mut removed, mut added) = (0, 0);
        let mut cursor = self.fragments.cursor::<usize>();
        cursor.next_matching(stale);
        while let Some(fragment) = cursor.item() {
            let new = *cursor.start();
            let old = new + removed - added;
            let len = fragment.len as usize;
            let edit = match (fragment.visible_at(since), fragment.visible()) {
                (true, false) => {
                    removed += len;
                    Some(Edit {
                        old: old..old + len,
                        new: new..new,
                    })
                }
                (false, true) => {
                    added += len;
                    Some(Edit {
                        old: old..old,
                        new: new..new + len,
                    })
                }
                (true, true) | (false, false) => None,
            };
            match (edits.last_mut(), edit) {
                (Some(last), Some(edit))
                    if last.old.end == edit.old.start && last.new.end == edit.new.start =>
                {
                    last.old.end = edit.old.end;
                    last.new.end = edit.new.end;
                }
                (_, Some(edit)) => edits.push(edit),
                (_, None) => {}
            }
            cursor.next_matching(stale);
        }
        edits
    }
}

fn push_span(spans: &mut Vec<Span>, start: ByteId, len: u32) {
    match spans.last_mut() {
        Some(last) if last.start.op == start.op && last.start.offset + last.len == start.offset => {
            last.len += len;
        }
        _ => spans.push(Span { start, len }),
    }
}

fn transfer(from: &mut Rope, range: Range<usize>, to: &mut Rope, at: usize) {
    if let Ok(text) = from.slice(range.clone()) {
        let _ = from.replace(range, "");
        let _ = to.replace(at..at, &text.to_string());
    }
}
