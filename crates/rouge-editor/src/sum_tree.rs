use crate::position::Bias;
use arrayvec::ArrayVec;
use smallvec::SmallVec;
use std::cmp::Ordering;
use std::fmt::Debug;
use std::iter::once;
use std::mem;
use std::sync::Arc;

const TREE_BASE: usize = if cfg!(debug_assertions) { 2 } else { 6 };
const MAX: usize = 2 * TREE_BASE;

pub(crate) trait Summary: Clone + Debug + Default {
    fn add_summary(&mut self, other: &Self);
}

pub(crate) trait Item: Clone + Debug {
    type Summary: Summary;

    fn summary(&self) -> Self::Summary;
}

pub(crate) trait Dimension<'a, T: Summary>: Clone + Debug + Default {
    fn add_summary(&mut self, summary: &'a T);
}

impl<'a, T: Summary> Dimension<'a, T> for () {
    fn add_summary(&mut self, _summary: &'a T) {}
}

impl<'a, T: Summary> Dimension<'a, T> for T {
    fn add_summary(&mut self, summary: &'a T) {
        Summary::add_summary(self, summary);
    }
}

impl<'a, T: Summary, U: Dimension<'a, T>, V: Dimension<'a, T>> Dimension<'a, T> for (U, V) {
    fn add_summary(&mut self, summary: &'a T) {
        self.0.add_summary(summary);
        self.1.add_summary(summary);
    }
}

impl<'a, T: Summary, U: Dimension<'a, T>, V: Dimension<'a, T>, W: Dimension<'a, T>> Dimension<'a, T>
    for (U, V, W)
{
    fn add_summary(&mut self, summary: &'a T) {
        self.0.add_summary(summary);
        self.1.add_summary(summary);
        self.2.add_summary(summary);
    }
}

pub(crate) trait SeekTarget<'a, T: Summary, U: Dimension<'a, T>> {
    fn cmp(&self, position: &U) -> Ordering;
}

impl<'a, T, U, V, W> SeekTarget<'a, T, (U, V)> for W
where
    T: Summary,
    U: Dimension<'a, T>,
    V: Dimension<'a, T>,
    W: SeekTarget<'a, T, U>,
{
    fn cmp(&self, position: &(U, V)) -> Ordering {
        SeekTarget::<T, U>::cmp(self, &position.0)
    }
}

impl<'a, T, U, V, W, X> SeekTarget<'a, T, (U, V, W)> for X
where
    T: Summary,
    U: Dimension<'a, T>,
    V: Dimension<'a, T>,
    W: Dimension<'a, T>,
    X: SeekTarget<'a, T, U>,
{
    fn cmp(&self, position: &(U, V, W)) -> Ordering {
        SeekTarget::<T, U>::cmp(self, &position.0)
    }
}

#[derive(Debug)]
pub(crate) struct SumTree<T: Item>(Arc<Node<T>>);

#[derive(Clone, Debug)]
enum Node<T: Item> {
    Internal {
        height: u8,
        summary: T::Summary,
        summaries: ArrayVec<T::Summary, MAX>,
        children: ArrayVec<SumTree<T>, MAX>,
    },
    Leaf {
        summary: T::Summary,
        summaries: ArrayVec<T::Summary, MAX>,
        items: ArrayVec<T, MAX>,
    },
}

impl<T: Item> Clone for SumTree<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Item> Default for SumTree<T> {
    fn default() -> Self {
        Self::leaf(ArrayVec::new())
    }
}

impl<T: Item> FromIterator<T> for SumTree<T> {
    fn from_iter<U: IntoIterator<Item = T>>(items: U) -> Self {
        let mut nodes = Vec::new();
        pack_chunks(items, |batch| nodes.push(Self::leaf(batch)));
        let mut height = 0u8;
        while nodes.len() > 1 {
            height += 1;
            let mut parents = Vec::new();
            pack_chunks(nodes, |batch| parents.push(Self::internal(height, batch)));
            nodes = parents;
        }
        nodes.pop().unwrap_or_default()
    }
}

impl<T: Item> SumTree<T> {
    fn leaf(items: ArrayVec<T, MAX>) -> Self {
        let summaries = items.iter().map(Item::summary).collect();
        Self::leaf_node(items, summaries)
    }

    fn leaf_node(items: ArrayVec<T, MAX>, summaries: ArrayVec<T::Summary, MAX>) -> Self {
        Self(Arc::new(Node::Leaf {
            summary: sum(&summaries),
            summaries,
            items,
        }))
    }

    fn internal(height: u8, children: ArrayVec<Self, MAX>) -> Self {
        let summaries = children.iter().map(|tree| tree.summary().clone()).collect();
        Self::internal_node(height, children, summaries)
    }

    fn internal_node(
        height: u8,
        children: ArrayVec<Self, MAX>,
        summaries: ArrayVec<T::Summary, MAX>,
    ) -> Self {
        Self(Arc::new(Node::Internal {
            height,
            summary: sum(&summaries),
            summaries,
            children,
        }))
    }

    pub(crate) fn summary(&self) -> &T::Summary {
        match self.0.as_ref() {
            Node::Internal { summary, .. } | Node::Leaf { summary, .. } => summary,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn len(&self) -> usize {
        match self.0.as_ref() {
            Node::Internal { children, .. } => children.len(),
            Node::Leaf { items, .. } => items.len(),
        }
    }

    fn height(&self) -> u8 {
        match self.0.as_ref() {
            Node::Internal { height, .. } => *height,
            Node::Leaf { .. } => 0,
        }
    }

    pub(crate) fn first(&self) -> Option<&T> {
        match self.0.as_ref() {
            Node::Internal { children, .. } => children.first()?.first(),
            Node::Leaf { items, .. } => items.first(),
        }
    }

    pub(crate) fn last(&self) -> Option<&T> {
        match self.0.as_ref() {
            Node::Internal { children, .. } => children.last()?.last(),
            Node::Leaf { items, .. } => items.last(),
        }
    }

    pub(crate) fn update_last(&mut self, f: impl FnOnce(&mut T)) {
        if self.is_empty() {
            return;
        }
        self.update_last_node(f);
    }

    fn update_last_node(&mut self, f: impl FnOnce(&mut T)) -> bool {
        match Arc::make_mut(&mut self.0) {
            Node::Internal {
                summary,
                summaries,
                children,
                ..
            } => {
                let Some(last) = children.last_mut() else {
                    return false;
                };
                if !last.update_last_node(f) {
                    return false;
                }
                if let Some(slot) = summaries.last_mut() {
                    *slot = last.summary().clone();
                }
                *summary = sum(summaries);
                true
            }
            Node::Leaf {
                summary,
                summaries,
                items,
            } => {
                let Some((item, slot)) = items.last_mut().zip(summaries.last_mut()) else {
                    return false;
                };
                f(item);
                *slot = item.summary();
                *summary = sum(summaries);
                true
            }
        }
    }

    pub(crate) fn push(&mut self, item: T) {
        let mut items = ArrayVec::new();
        items.push(item);
        self.append(Self::leaf(items));
    }

    pub(crate) fn extend(&mut self, items: impl IntoIterator<Item = T>) {
        let mut items = items.into_iter().peekable();
        if items.peek().is_some() {
            self.append(items.collect());
        }
    }

    pub(crate) fn append(&mut self, other: Self) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other;
            return;
        }
        let (mut tree, other, side) = if self.height() >= other.height() {
            (mem::take(self), other, Side::Right)
        } else {
            (other, mem::take(self), Side::Left)
        };
        if let Some(overflow) = tree.absorb(other, side) {
            let height = tree.height() + 1;
            tree = Self::internal(height, ArrayVec::from_iter(side.arrange(tree, overflow)));
        }
        *self = tree;
    }

    fn accepts(&self, other: &Self) -> bool {
        match (self.0.as_ref(), other.0.as_ref()) {
            (Node::Internal { height, .. }, _) if *height > other.height() => true,
            (Node::Leaf { .. }, Node::Leaf { .. })
            | (Node::Internal { .. }, Node::Internal { .. }) => other.len() < TREE_BASE,
            _ => false,
        }
    }

    fn absorb(&mut self, other: Self, side: Side) -> Option<Self> {
        if !self.accepts(&other) {
            return Some(other);
        }
        let other_height = other.height();
        let added = other.summary().clone();
        match (Arc::make_mut(&mut self.0), other.0.as_ref()) {
            (
                Node::Internal {
                    height,
                    summary,
                    summaries,
                    children,
                },
                _,
            ) if *height > other_height => {
                let edge = side.edge(children.len());
                let (overflow, at) = match children.get_mut(edge) {
                    Some(child) => {
                        let overflow = child.absorb(other, side);
                        summaries[edge] = child.summary().clone();
                        (overflow, side.beside(edge))
                    }
                    None => (Some(other), 0),
                };
                let split = overflow.and_then(|overflow| {
                    let summary = overflow.summary().clone();
                    splice(
                        children,
                        summaries,
                        at,
                        (once(overflow), once(summary)),
                        side,
                    )
                });
                refresh(summary, summaries, &added, split.is_some(), side);
                let height = *height;
                split.map(|(children, summaries)| Self::internal_node(height, children, summaries))
            }
            (
                Node::Leaf {
                    summary,
                    summaries,
                    items,
                },
                Node::Leaf {
                    summaries: their_summaries,
                    items: their_items,
                    ..
                },
            ) => {
                let at = side.edge_insert(items.len());
                let extra = (their_items.iter().cloned(), their_summaries.iter().cloned());
                let split = splice(items, summaries, at, extra, side);
                refresh(summary, summaries, &added, split.is_some(), side);
                split.map(|(items, summaries)| Self::leaf_node(items, summaries))
            }
            (
                Node::Internal {
                    height,
                    summary,
                    summaries,
                    children,
                },
                Node::Internal {
                    summaries: their_summaries,
                    children: their_children,
                    ..
                },
            ) => {
                let at = side.edge_insert(children.len());
                let extra = (
                    their_children.iter().cloned(),
                    their_summaries.iter().cloned(),
                );
                let split = splice(children, summaries, at, extra, side);
                refresh(summary, summaries, &added, split.is_some(), side);
                let height = *height;
                split.map(|(children, summaries)| Self::internal_node(height, children, summaries))
            }
            _ => Some(other),
        }
    }

    pub(crate) fn find<'a, U, V>(&'a self, target: &V, bias: Bias) -> (U, Option<&'a T>)
    where
        U: Dimension<'a, T::Summary>,
        V: SeekTarget<'a, T::Summary, U>,
    {
        let (position, _, item) = self.find_with_prev(target, bias);
        (position, item)
    }

    pub(crate) fn find_with_prev<'a, U, V>(
        &'a self,
        target: &V,
        bias: Bias,
    ) -> (U, Option<&'a T>, Option<&'a T>)
    where
        U: Dimension<'a, T::Summary>,
        V: SeekTarget<'a, T::Summary, U>,
    {
        let seek = Seek {
            cmp: |position: &U| target.cmp(position),
            bias,
        };
        let mut position = U::default();
        if self.is_empty() || seek.advance(&mut position, self.summary()) {
            return (position, self.last(), None);
        }
        let mut prev_tree: Option<&'a Self> = None;
        let mut node = self;
        loop {
            match node.0.as_ref() {
                Node::Internal {
                    summaries,
                    children,
                    ..
                } => {
                    let mut next = None;
                    for (child, summary) in children.iter().zip(summaries) {
                        if !seek.advance(&mut position, summary) {
                            next = Some(child);
                            break;
                        }
                        prev_tree = Some(child);
                    }
                    let Some(child) = next else {
                        return (position, prev_tree.and_then(Self::last), None);
                    };
                    node = child;
                }
                Node::Leaf {
                    summaries, items, ..
                } => {
                    let mut prev = prev_tree.and_then(Self::last);
                    for (item, summary) in items.iter().zip(summaries) {
                        if !seek.advance(&mut position, summary) {
                            return (position, prev, Some(item));
                        }
                        prev = Some(item);
                    }
                    return (position, prev, None);
                }
            }
        }
    }

    pub(crate) fn cursor<'a, U: Dimension<'a, T::Summary>>(&'a self) -> Cursor<'a, T, U> {
        Cursor {
            tree: self,
            stack: SmallVec::new(),
            position: U::default(),
            did_seek: false,
            at_end: self.is_empty(),
        }
    }
}

fn pack_chunks<T>(items: impl IntoIterator<Item = T>, mut emit: impl FnMut(ArrayVec<T, MAX>)) {
    let mut iter = items.into_iter().peekable();
    let mut prev: Option<ArrayVec<T, MAX>> = None;
    while iter.peek().is_some() {
        let mut batch: ArrayVec<T, MAX> = iter.by_ref().take(MAX).collect();
        if let Some(mut prior) = prev.take() {
            if batch.len() < TREE_BASE {
                let mid = (prior.len() + batch.len()).div_ceil(2);
                let mut tail: ArrayVec<T, MAX> = prior.drain(mid..).collect();
                tail.extend(batch);
                batch = tail;
            }
            emit(prior);
        }
        prev = Some(batch);
    }
    if let Some(last) = prev {
        emit(last);
    }
}

fn sum<T: Summary>(summaries: &[T]) -> T {
    let mut total = T::default();
    for summary in summaries {
        total.add_summary(summary);
    }
    total
}

fn refresh<T: Summary>(summary: &mut T, summaries: &[T], added: &T, split: bool, side: Side) {
    if split {
        *summary = sum(summaries);
        return;
    }
    match side {
        Side::Left => {
            let mut total = added.clone();
            total.add_summary(summary);
            *summary = total;
        }
        Side::Right => summary.add_summary(added),
    }
}

#[derive(Clone, Copy)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn edge(self, len: usize) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => len.saturating_sub(1),
        }
    }

    fn edge_insert(self, len: usize) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => len,
        }
    }

    fn beside(self, index: usize) -> usize {
        match self {
            Self::Left => index,
            Self::Right => index + 1,
        }
    }

    fn arrange<T>(self, near: T, far: T) -> [T; 2] {
        match self {
            Self::Left => [far, near],
            Self::Right => [near, far],
        }
    }
}

fn splice<T, U>(
    children: &mut ArrayVec<T, MAX>,
    summaries: &mut ArrayVec<U, MAX>,
    at: usize,
    extra: (
        impl ExactSizeIterator<Item = T>,
        impl ExactSizeIterator<Item = U>,
    ),
    side: Side,
) -> Option<(ArrayVec<T, MAX>, ArrayVec<U, MAX>)> {
    let split_children = splice_one(children, at, extra.0, side);
    let split_summaries = splice_one(summaries, at, extra.1, side);
    split_children.zip(split_summaries)
}

fn splice_one<T>(
    items: &mut ArrayVec<T, MAX>,
    at: usize,
    extra: impl ExactSizeIterator<Item = T>,
    side: Side,
) -> Option<ArrayVec<T, MAX>> {
    if items.len() + extra.len() <= MAX {
        for (offset, item) in extra.enumerate() {
            items.insert(at + offset, item);
        }
        return None;
    }
    let mut all: ArrayVec<T, { 2 * MAX }> = items.drain(..at).collect();
    all.extend(extra);
    all.extend(items.drain(..));
    let tail = all.drain(all.len().div_ceil(2)..).collect();
    let head = all.into_iter().collect();
    let [kept, overflow] = side.arrange(head, tail);
    *items = kept;
    Some(overflow)
}

struct Seek<F> {
    cmp: F,
    bias: Bias,
}

impl<F> Seek<F> {
    fn advance<'a, T: Summary, U: Dimension<'a, T>>(&self, position: &mut U, summary: &'a T) -> bool
    where
        F: Fn(&U) -> Ordering,
    {
        let mut end = position.clone();
        end.add_summary(summary);
        let passes = match (self.cmp)(&end) {
            Ordering::Greater => true,
            Ordering::Equal => self.bias == Bias::Right,
            Ordering::Less => false,
        };
        if passes {
            *position = end;
        }
        passes
    }
}

enum Step<'a, T: Item> {
    Tree(&'a SumTree<T>),
    Item(&'a T),
}

struct Entry<'a, T: Item> {
    tree: &'a SumTree<T>,
    index: usize,
}

pub(crate) struct Cursor<'a, T: Item, U> {
    tree: &'a SumTree<T>,
    stack: SmallVec<[Entry<'a, T>; 16]>,
    position: U,
    did_seek: bool,
    at_end: bool,
}

impl<'a, T: Item, U: Dimension<'a, T::Summary>> Cursor<'a, T, U> {
    pub(crate) fn start(&self) -> &U {
        &self.position
    }

    pub(crate) fn end(&self) -> U {
        let mut end = self.position.clone();
        if let Some(summary) = self.item_summary() {
            end.add_summary(summary);
        }
        end
    }

    pub(crate) fn item(&self) -> Option<&'a T> {
        let entry = self.stack.last()?;
        match entry.tree.0.as_ref() {
            Node::Leaf { items, .. } => items.get(entry.index),
            Node::Internal { .. } => None,
        }
    }

    fn item_summary(&self) -> Option<&'a T::Summary> {
        let entry = self.stack.last()?;
        match entry.tree.0.as_ref() {
            Node::Leaf { summaries, .. } => summaries.get(entry.index),
            Node::Internal { .. } => None,
        }
    }

    pub(crate) fn seek<V: SeekTarget<'a, T::Summary, U>>(
        &mut self,
        target: &V,
        bias: Bias,
    ) -> bool {
        self.stack.clear();
        self.position = U::default();
        self.did_seek = false;
        self.at_end = self.tree.is_empty();
        self.seek_with(|position| target.cmp(position), bias, |_| {})
    }

    pub(crate) fn seek_forward<V: SeekTarget<'a, T::Summary, U>>(
        &mut self,
        target: &V,
        bias: Bias,
    ) -> bool {
        self.seek_with(|position| target.cmp(position), bias, |_| {})
    }

    pub(crate) fn slice<V: SeekTarget<'a, T::Summary, U>>(
        &mut self,
        target: &V,
        bias: Bias,
    ) -> SumTree<T> {
        self.collect(|position| target.cmp(position), bias)
    }

    pub(crate) fn suffix(&mut self) -> SumTree<T> {
        self.collect(|_| Ordering::Greater, Bias::Right)
    }

    fn collect(&mut self, cmp: impl Fn(&U) -> Ordering, bias: Bias) -> SumTree<T> {
        let mut out = SumTree::default();
        let mut pending = ArrayVec::<T, MAX>::new();
        self.seek_with(cmp, bias, |step| match step {
            Step::Tree(tree) => {
                if !pending.is_empty() {
                    out.append(SumTree::leaf(pending.take()));
                }
                out.append(tree.clone());
            }
            Step::Item(item) => {
                if pending.is_full() {
                    out.append(SumTree::leaf(pending.take()));
                }
                pending.push(item.clone());
            }
        });
        if !pending.is_empty() {
            out.append(SumTree::leaf(pending));
        }
        out
    }

    fn seek_with(
        &mut self,
        cmp: impl Fn(&U) -> Ordering,
        bias: Bias,
        mut on_step: impl FnMut(Step<'a, T>),
    ) -> bool {
        let seek = Seek { cmp, bias };
        if !self.did_seek {
            self.did_seek = true;
            self.stack.push(Entry {
                tree: self.tree,
                index: 0,
            });
        }
        let mut ascending = false;
        'outer: while let Some(entry) = self.stack.last_mut() {
            let tree = entry.tree;
            match tree.0.as_ref() {
                Node::Internal {
                    summaries,
                    children,
                    ..
                } => {
                    if ascending {
                        entry.index += 1;
                    }
                    while let Some(child) = children.get(entry.index) {
                        if seek.advance(&mut self.position, &summaries[entry.index]) {
                            on_step(Step::Tree(child));
                            entry.index += 1;
                        } else {
                            self.stack.push(Entry {
                                tree: child,
                                index: 0,
                            });
                            ascending = false;
                            continue 'outer;
                        }
                    }
                }
                Node::Leaf {
                    summaries, items, ..
                } => {
                    while let Some(item) = items.get(entry.index) {
                        if seek.advance(&mut self.position, &summaries[entry.index]) {
                            on_step(Step::Item(item));
                            entry.index += 1;
                        } else {
                            break 'outer;
                        }
                    }
                }
            }
            self.stack.pop();
            ascending = true;
        }
        self.at_end = self.stack.is_empty();
        let mut end = self.position.clone();
        if bias == Bias::Left
            && let Some(summary) = self.item_summary()
        {
            end.add_summary(summary);
        }
        (seek.cmp)(&end) == Ordering::Equal
    }

    pub(crate) fn next(&mut self) {
        self.next_matching(|_| true);
    }

    pub(crate) fn next_matching(&mut self, matches: impl Fn(&T::Summary) -> bool) {
        let mut descending = false;
        if self.stack.is_empty() {
            if !self.at_end {
                self.stack.push(Entry {
                    tree: self.tree,
                    index: 0,
                });
                descending = true;
            }
            self.did_seek = true;
        }
        while let Some(entry) = self.stack.last_mut() {
            let tree = entry.tree;
            let summaries = match tree.0.as_ref() {
                Node::Internal { summaries, .. } | Node::Leaf { summaries, .. } => summaries,
            };
            if !descending {
                if let (Node::Leaf { .. }, Some(summary)) =
                    (tree.0.as_ref(), summaries.get(entry.index))
                {
                    self.position.add_summary(summary);
                }
                entry.index += 1;
            }
            while let Some(summary) = summaries.get(entry.index)
                && !matches(summary)
            {
                self.position.add_summary(summary);
                entry.index += 1;
            }
            match tree.0.as_ref() {
                Node::Leaf { items, .. } if entry.index < items.len() => return,
                Node::Internal { children, .. } if entry.index < children.len() => {
                    let tree = &children[entry.index];
                    self.stack.push(Entry { tree, index: 0 });
                    descending = true;
                }
                Node::Leaf { .. } | Node::Internal { .. } => {
                    self.stack.pop();
                    descending = false;
                }
            }
        }
        self.at_end = true;
    }
}
