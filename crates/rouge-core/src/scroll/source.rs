use crate::prop::PropFrom;
use rouge_reactive::{KeyOrder, KeyedList, Memo, Signal, memo};
use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::hash::Hash;
use std::rc::Rc;

#[derive(Clone)]
pub enum RowHeight {
    Uniform(f32),
    Each(Rc<dyn Fn(usize) -> f32>),
}

impl PartialEq for RowHeight {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (RowHeight::Uniform(height), RowHeight::Uniform(other)) => height == other,
            (RowHeight::Each(height), RowHeight::Each(other)) => Rc::ptr_eq(height, other),
            _ => false,
        }
    }
}

impl PropFrom<f32> for RowHeight {
    fn prop_from(height: f32) -> Self {
        RowHeight::Uniform(height)
    }
}

impl<T: Fn(usize) -> f32 + 'static> PropFrom<T> for RowHeight {
    fn prop_from(height: T) -> Self {
        RowHeight::Each(Rc::new(height))
    }
}

pub trait VirtualSource: 'static {
    type Key: Clone + Eq + Hash + 'static;

    fn len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn key(&self, index: usize) -> Option<Self::Key>;

    fn entry(&self, index: usize) -> Option<(Self::Key, u64)> {
        Some((self.key(index)?, 0))
    }

    fn index_of(&self, key: &Self::Key) -> Option<usize>;

    fn keyed<
        T: Clone + Eq + Hash + 'static,
        U: Fn(usize) -> T + 'static,
        V: Fn(&T) -> Option<usize> + 'static,
    >(
        self,
        key: U,
        index_of: V,
    ) -> Keyed<Self, U, V>
    where
        Self: Sized,
    {
        Keyed {
            source: self,
            key,
            index_of,
        }
    }

    fn revised<T: Fn(usize) -> u64 + 'static>(self, revision: T) -> Revised<Self, T>
    where
        Self: Sized,
    {
        Revised {
            source: self,
            revision,
        }
    }
}

pub trait VirtualItems<T>: VirtualSource {
    fn with_item<U>(&self, index: usize, f: impl FnOnce(&T) -> U) -> Option<U>;

    fn for_each(&self, mut f: impl FnMut(usize, &T)) {
        for index in 0..self.len() {
            self.with_item(index, |item| f(index, item));
        }
    }

    fn keyed_by<U: Clone + Eq + Hash + 'static, V: Fn(&T) -> U + 'static>(
        self,
        key: V,
    ) -> KeyedBy<Self, T, U>
    where
        Self: Sized + Clone,
        T: 'static,
    {
        let key: Rc<dyn Fn(&T) -> U> = Rc::new(key);
        let ranks = {
            let (source, key) = (self.clone(), key.clone());
            memo(move || {
                let mut ranks = FxHashMap::default();
                source.for_each(|index, item| {
                    ranks.entry(key(item)).or_insert(index);
                });
                ranks
            })
        };
        KeyedBy {
            source: self,
            key,
            ranks,
        }
    }
}

impl<T: Fn() -> usize + 'static> VirtualSource for T {
    type Key = usize;

    fn len(&self) -> usize {
        self()
    }

    fn key(&self, index: usize) -> Option<usize> {
        (index < self.len()).then_some(index)
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.len()).then_some(*key)
    }
}

impl<T: Clone + Eq + Hash + 'static, U: 'static> VirtualSource for KeyedList<T, U> {
    type Key = T;

    fn len(&self) -> usize {
        KeyedList::len(self)
    }

    fn key(&self, index: usize) -> Option<T> {
        self.order().with(|order| order.get(index).cloned())
    }

    fn entry(&self, index: usize) -> Option<(T, u64)> {
        self.order().with(|order| order.entry(index).cloned())
    }

    fn index_of(&self, key: &T) -> Option<usize> {
        self.order().with(|order| order.index_of(key))
    }
}

impl<T: Clone + Eq + Hash + 'static, U: 'static> VirtualItems<U> for KeyedList<T, U> {
    fn with_item<V>(&self, index: usize, f: impl FnOnce(&U) -> V) -> Option<V> {
        let key = self
            .order()
            .with_untracked(|order| order.get(index).cloned())?;
        KeyedList::with(self, &key, f)
    }
}

impl<T: Clone + Eq + Hash + 'static, U: 'static> VirtualSource for Signal<KeyOrder<T>, U> {
    type Key = T;

    fn len(&self) -> usize {
        self.with(KeyOrder::len)
    }

    fn key(&self, index: usize) -> Option<T> {
        self.with(|order| order.get(index).cloned())
    }

    fn entry(&self, index: usize) -> Option<(T, u64)> {
        self.with(|order| order.entry(index).cloned())
    }

    fn index_of(&self, key: &T) -> Option<usize> {
        self.with(|order| order.index_of(key))
    }
}

impl<T: Clone + Eq + Hash + 'static, U: 'static> VirtualSource for Signal<Rc<KeyOrder<T>>, U> {
    type Key = T;

    fn len(&self) -> usize {
        self.with(|order| order.len())
    }

    fn key(&self, index: usize) -> Option<T> {
        self.with(|order| order.get(index).cloned())
    }

    fn entry(&self, index: usize) -> Option<(T, u64)> {
        self.with(|order| order.entry(index).cloned())
    }

    fn index_of(&self, key: &T) -> Option<usize> {
        self.with(|order| order.index_of(key))
    }
}

macro_rules! indexed {
    ($source:ty, $len:expr $(, $param:ident)?) => {
        impl<T: 'static $(, $param: 'static)?> VirtualSource for $source {
            type Key = usize;

            fn len(&self) -> usize {
                $len(self)
            }

            fn key(&self, index: usize) -> Option<usize> {
                (index < self.len()).then_some(index)
            }

            fn index_of(&self, key: &usize) -> Option<usize> {
                (*key < self.len()).then_some(*key)
            }
        }
    };
}

indexed!(Signal<Vec<T>, U>, |rows: &Self| rows.with(Vec::len), U);
indexed!(
    Signal<VecDeque<T>, U>,
    |rows: &Self| rows.with(VecDeque::len),
    U
);
indexed!(VirtualFn<T>, |rows: &Self| (rows.count)());

impl<T: 'static, U: 'static> VirtualItems<T> for Signal<Vec<T>, U> {
    fn with_item<V>(&self, index: usize, f: impl FnOnce(&T) -> V) -> Option<V> {
        self.with(|items| items.get(index).map(f))
    }

    fn for_each(&self, mut f: impl FnMut(usize, &T)) {
        self.with(|items| {
            for (index, item) in items.iter().enumerate() {
                f(index, item);
            }
        });
    }
}

impl<T: 'static, U: 'static> VirtualItems<T> for Signal<VecDeque<T>, U> {
    fn with_item<V>(&self, index: usize, f: impl FnOnce(&T) -> V) -> Option<V> {
        self.with(|items| items.get(index).map(f))
    }

    fn for_each(&self, mut f: impl FnMut(usize, &T)) {
        self.with(|items| {
            for (index, item) in items.iter().enumerate() {
                f(index, item);
            }
        });
    }
}

pub struct VirtualFn<T> {
    count: Rc<dyn Fn() -> usize>,
    item: Rc<dyn Fn(usize) -> T>,
}

impl<T> Clone for VirtualFn<T> {
    fn clone(&self) -> Self {
        VirtualFn {
            count: self.count.clone(),
            item: self.item.clone(),
        }
    }
}

pub fn virtual_items<T>(
    count: impl Fn() -> usize + 'static,
    item: impl Fn(usize) -> T + 'static,
) -> VirtualFn<T> {
    VirtualFn {
        count: Rc::new(count),
        item: Rc::new(item),
    }
}

impl<T: 'static> VirtualItems<T> for VirtualFn<T> {
    fn with_item<U>(&self, index: usize, f: impl FnOnce(&T) -> U) -> Option<U> {
        (index < self.len()).then(|| f(&(self.item)(index)))
    }
}

#[derive(Clone)]
pub struct Keyed<T, U, V> {
    source: T,
    key: U,
    index_of: V,
}

impl<
    T: VirtualSource,
    U: Fn(usize) -> W + 'static,
    V: Fn(&W) -> Option<usize> + 'static,
    W: Clone + Eq + Hash + 'static,
> VirtualSource for Keyed<T, U, V>
{
    type Key = W;

    fn len(&self) -> usize {
        self.source.len()
    }

    fn key(&self, index: usize) -> Option<W> {
        (index < self.source.len()).then(|| (self.key)(index))
    }

    fn index_of(&self, key: &W) -> Option<usize> {
        (self.index_of)(key)
    }
}

impl<
    T: VirtualItems<W>,
    U: Fn(usize) -> X + 'static,
    V: Fn(&X) -> Option<usize> + 'static,
    W,
    X: Clone + Eq + Hash + 'static,
> VirtualItems<W> for Keyed<T, U, V>
{
    fn with_item<Y>(&self, index: usize, f: impl FnOnce(&W) -> Y) -> Option<Y> {
        self.source.with_item(index, f)
    }

    fn for_each(&self, f: impl FnMut(usize, &W)) {
        self.source.for_each(f);
    }
}

pub struct KeyedBy<T, U, V: 'static> {
    source: T,
    key: Rc<dyn Fn(&U) -> V>,
    ranks: Memo<FxHashMap<V, usize>>,
}

impl<T: Clone, U, V: 'static> Clone for KeyedBy<T, U, V> {
    fn clone(&self) -> Self {
        Self {
            source: self.source.clone(),
            key: self.key.clone(),
            ranks: self.ranks,
        }
    }
}

impl<T: VirtualItems<U>, U: 'static, V: Clone + Eq + Hash + 'static> VirtualSource
    for KeyedBy<T, U, V>
{
    type Key = V;

    fn len(&self) -> usize {
        self.source.len()
    }

    fn key(&self, index: usize) -> Option<V> {
        self.source.with_item(index, |item| (self.key)(item))
    }

    fn index_of(&self, key: &V) -> Option<usize> {
        let _ = self.source.len();
        self.ranks.with_untracked(|ranks| ranks.get(key).copied())
    }
}

impl<T: VirtualItems<U>, U: 'static, V: Clone + Eq + Hash + 'static> VirtualItems<U>
    for KeyedBy<T, U, V>
{
    fn with_item<W>(&self, index: usize, f: impl FnOnce(&U) -> W) -> Option<W> {
        self.source.with_item(index, f)
    }

    fn for_each(&self, f: impl FnMut(usize, &U)) {
        self.source.for_each(f);
    }
}

#[derive(Clone)]
pub struct Revised<T, U> {
    source: T,
    revision: U,
}

impl<T: VirtualSource, U: Fn(usize) -> u64 + 'static> VirtualSource for Revised<T, U> {
    type Key = T::Key;

    fn len(&self) -> usize {
        self.source.len()
    }

    fn key(&self, index: usize) -> Option<T::Key> {
        self.source.key(index)
    }

    fn entry(&self, index: usize) -> Option<(T::Key, u64)> {
        Some((self.source.key(index)?, (self.revision)(index)))
    }

    fn index_of(&self, key: &T::Key) -> Option<usize> {
        self.source.index_of(key)
    }
}

impl<T: VirtualItems<V>, U: Fn(usize) -> u64 + 'static, V> VirtualItems<V> for Revised<T, U> {
    fn with_item<W>(&self, index: usize, f: impl FnOnce(&V) -> W) -> Option<W> {
        self.source.with_item(index, f)
    }

    fn for_each(&self, f: impl FnMut(usize, &V)) {
        self.source.for_each(f);
    }
}
