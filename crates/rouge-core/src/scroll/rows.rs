use super::ScrollHandle;
use super::heights::{Heights, Insets};
use super::source::{RowHeight, VirtualSource};
use crate::prop::Prop;
use rouge_reactive::{Memo, Signal, batch, effect, memo, signal, untrack};
use rouge_render::Point;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::{Cell, RefCell};
use std::mem::take;
use std::rc::Rc;

#[derive(Clone)]
pub(super) struct Rows {
    heights: Rc<RefCell<Heights>>,
    pub(super) version: Signal<u64>,
    insets: Insets,
}

impl Rows {
    pub(super) fn new(insets: Insets) -> Self {
        Self {
            heights: Rc::new(RefCell::new(Heights::new(0, 0.0, insets))),
            version: signal(0),
            insets,
        }
    }

    pub(super) fn with<T>(&self, read: impl FnOnce(&Heights) -> T) -> T {
        self.version.get();
        read(&self.heights.borrow())
    }

    fn update(
        &self,
        scroll: ScrollHandle,
        anchor: impl FnOnce(usize) -> Option<usize>,
        change: impl FnOnce(&mut Heights) -> bool,
    ) {
        let current = untrack(|| scroll.offset());
        let y = current.y;
        let (index, within) = {
            let heights = self.heights.borrow();
            let index = heights.item_at(y);
            (index, (y - heights.top(index)).max(0.0))
        };
        let anchor = anchor(index);
        let mut heights = self.heights.borrow_mut();
        let was_empty = heights.count() == 0;
        if !change(&mut heights) {
            return;
        }
        let offset = if heights.count() == 0 {
            0.0
        } else if was_empty || y < heights.top(0) {
            y
        } else {
            let index = anchor.unwrap_or(index).min(heights.count() - 1);
            let within = within.min(heights.height(index));
            heights.top(index) + within
        };
        drop(heights);
        batch(|| {
            if y != offset {
                scroll.anchor_to(Point::new(current.x, offset));
            }
            self.version.update(|version| *version += 1);
        });
    }
}

pub(super) type Entry<T> = (<T as VirtualSource>::Key, u64);
pub(super) type Items<T> = Memo<Vec<(usize, Entry<T>)>>;

pub(super) struct Source<T: VirtualSource> {
    pub(super) data: Rc<T>,
    pub(super) count: Memo<usize>,
    pub(super) items: Items<T>,
    rows: Rows,
    scroll: ScrollHandle,
    height: RefCell<RowHeight>,
    measured: RefCell<FxHashMap<Entry<T>, (usize, f32)>>,
    laid_out: RefCell<FxHashSet<Entry<T>>>,
    reports: Option<Signal<u64>>,
    minimum: f32,
    width: Cell<f32>,
}

impl<T: VirtualSource> Source<T> {
    pub(super) fn new(
        data: Rc<T>,
        count: Memo<usize>,
        items: Items<T>,
        rows: Rows,
        scroll: ScrollHandle,
        measuring: bool,
    ) -> Self {
        Self {
            data,
            count,
            items,
            rows,
            scroll,
            height: RefCell::new(RowHeight::Uniform(0.0)),
            measured: RefCell::default(),
            laid_out: RefCell::default(),
            reports: measuring.then(|| signal(0)),
            minimum: if measuring { 1.0 } else { 0.0 },
            width: Cell::new(0.0),
        }
    }

    pub(super) fn key(&self, index: usize) -> Option<Entry<T>> {
        (index < self.count.get_untracked())
            .then(|| self.data.entry(index))
            .flatten()
    }

    pub(super) fn is_laid_out(&self, index: usize) -> bool {
        if let Some(reports) = self.reports {
            reports.get();
        }
        self.items.with(|items| {
            let at = items.binary_search_by_key(&index, |(at, _)| *at);
            at.is_ok_and(|at| self.laid_out.borrow().contains(&items[at].1))
        })
    }

    pub(super) fn laid_out(&self, width: f32, reported: &[(usize, f32)]) {
        if !self.count.is_alive() || width <= 0.0 {
            return;
        }
        let resized = self.width.replace(width) != width;
        let items = self.items.get_untracked();
        let reported: Vec<_> = (reported.iter().filter(|(_, height)| *height >= 1.0))
            .filter_map(|&(index, height)| {
                let at = items.binary_search_by_key(&index, |(at, _)| *at).ok()?;
                Some((index, &items[at].1, height))
            })
            .collect();
        let news = reported.iter().any(|&(index, key, height)| {
            !self.laid_out.borrow().contains(key)
                || self.measured.borrow().get(key) != Some(&(index, height))
        });
        if !resized && !news {
            return;
        }
        let mut fresh = false;
        self.rows.update(
            self.scroll,
            |_| None,
            |heights| {
                let mut measured = self.measured.borrow_mut();
                let mut laid_out = self.laid_out.borrow_mut();
                let forgotten = if resized {
                    laid_out.clear();
                    take(&mut *measured)
                } else {
                    FxHashMap::default()
                };
                let mut changed = false;
                for (_, (index, _)) in forgotten {
                    changed |= heights.set(index, self.estimate(index));
                }
                for (index, key, height) in reported {
                    if index < heights.count() {
                        changed |= heights.set(index, height);
                        measured.insert(key.clone(), (index, height));
                        fresh |= laid_out.insert(key.clone());
                    }
                }
                changed
            },
        );
        if let Some(reports) = self.reports.filter(|_| fresh) {
            reports.update(|reports| *reports += 1);
        }
    }

    fn estimate(&self, index: usize) -> f32 {
        let height = match &*self.height.borrow() {
            RowHeight::Uniform(height) => *height,
            RowHeight::Each(height) => height(index),
        };
        fit(height, self.minimum)
    }

    fn relocate_with(
        &self,
        index: usize,
        key: &Entry<T>,
        shift: &mut isize,
        delta: isize,
    ) -> Option<usize> {
        let mut tested = [None; 3];
        let mut count = 0;
        for offset in [*shift, 0, delta] {
            let Some(candidate) = index.checked_add_signed(offset) else {
                continue;
            };
            if tested[..count].contains(&Some(candidate)) {
                continue;
            }
            tested[count] = Some(candidate);
            count += 1;
            if self.key(candidate).as_ref() == Some(key) {
                *shift = offset;
                return Some(candidate);
            }
        }
        let found = self.data.index_of(&key.0)?;
        if tested[..count].contains(&Some(found)) {
            return None;
        }
        (self.key(found).as_ref() == Some(key)).then(|| {
            *shift = found.cast_signed() - index.cast_signed();
            found
        })
    }

    fn anchor(&self, index: usize, resized: bool, delta: isize) -> Option<usize> {
        let window = self.items.get_untracked();
        let split = window.partition_point(|(at, _)| *at < index);
        let (before, after) = window.split_at(split);
        let mut shift = 0;
        let rest = if let Some((at, key)) = after.first().filter(|(at, _)| *at == index) {
            let found = self.relocate_with(*at, key, &mut shift, delta);
            if found.is_some() || !resized {
                return found.or(Some(index));
            }
            &after[1..]
        } else {
            after
        };
        let mut candidates = rest.iter().chain(before.iter().rev());
        candidates.find_map(|(at, key)| self.relocate_with(*at, key, &mut shift, delta))
    }

    fn rebuild(&self, count: usize, height: RowHeight, before: Option<usize>) {
        let resized = before.is_some_and(|before| before != count);
        let delta = count.cast_signed() - before.unwrap_or(count).cast_signed();
        *self.height.borrow_mut() = height;
        let estimates: Vec<f32> = untrack(|| match &*self.height.borrow() {
            RowHeight::Uniform(_) => Vec::new(),
            RowHeight::Each(height) => (0..count)
                .map(|index| fit(height(index), self.minimum))
                .collect(),
        });
        let base = if estimates.is_empty() {
            self.estimate(0)
        } else {
            most_common(&estimates)
        };
        let mut next = Heights::new(count, base, self.rows.insets);
        for (index, height) in estimates.into_iter().enumerate() {
            next.set(index, height);
        }
        let mut carried: Vec<_> = take(&mut *self.measured.borrow_mut()).into_iter().collect();
        carried.sort_unstable_by_key(|(_, (index, _))| *index);
        let mut shift = 0;
        let carried: FxHashMap<_, _> = (carried.into_iter())
            .filter_map(|(key, (index, height))| {
                let target = self.relocate_with(index, &key, &mut shift, delta)?;
                next.set(target, height);
                Some((key, (target, height)))
            })
            .collect();
        *self.measured.borrow_mut() = carried;
        self.rows.update(
            self.scroll,
            |index| self.anchor(index, resized, delta),
            |current| {
                *current = next;
                true
            },
        );
    }

    fn remount(&self, sampled: &[f32]) {
        let items = self.items.get_untracked();
        let mounted: FxHashSet<_> = items.iter().map(|(_, key)| key).collect();
        (self.laid_out.borrow_mut()).retain(|key| mounted.contains(key));
        if sampled.is_empty() {
            return;
        }
        self.rows.update(
            self.scroll,
            |_| None,
            |heights| {
                let measured = self.measured.borrow();
                let estimated = items.iter().zip(sampled);
                let fresh = estimated.filter(|((_, key), _)| !measured.contains_key(key));
                fresh.fold(false, |changed, ((index, _), height)| {
                    heights.set(*index, fit(*height, self.minimum)) || changed
                })
            },
        );
    }
}

pub(super) fn follow_rows<T: VirtualSource>(source: Rc<Source<T>>, row_height: Prop<RowHeight>) {
    let structure = {
        let (source, seen) = (source.clone(), RefCell::new((None, 0_u64)));
        memo(move || {
            let items = source.items.get();
            let mut keys = items.iter();
            let stale = keys.any(|(index, key)| source.key(*index).as_ref() != Some(key));
            let (previous, version) = &mut *seen.borrow_mut();
            let remounted = previous.replace(items.clone()) != Some(items);
            if stale || !remounted {
                *version += 1;
            }
            *version
        })
    };
    let (rows, heights, mut previous) = (source.clone(), row_height.clone(), None);
    effect(move || {
        let (count, height) = (rows.count.get(), heights.get());
        structure.get();
        rows.rebuild(count, height, previous.replace(count));
    });
    effect(move || {
        let height = row_height.get();
        let sampled: Vec<f32> = source.items.with(|items| match &height {
            RowHeight::Uniform(_) => Vec::new(),
            RowHeight::Each(height) => items.iter().map(|(index, _)| height(*index)).collect(),
        });
        untrack(|| source.remount(&sampled));
    });
}

fn most_common(heights: &[f32]) -> f32 {
    let vote = |(leader, lead): (f32, usize), &height: &f32| match (height == leader, lead) {
        (true, _) => (leader, lead + 1),
        (false, 0) => (height, 1),
        (false, _) => (leader, lead - 1),
    };
    heights.iter().fold((0.0, 0), vote).0
}

fn fit(height: f32, minimum: f32) -> f32 {
    if height.is_finite() {
        height.max(minimum)
    } else {
        minimum
    }
}
