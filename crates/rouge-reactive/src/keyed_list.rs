use crate::handle::impl_handle;
use crate::memo::{Memo, memo};
use crate::scope::{Scope, batch};
use crate::signal::{ReadSignal, Signal, signal};
use crate::stored::{Stored, stored};
use imbl::shared_ptr::RcK;
use imbl::{GenericHashMap, GenericVector};
use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
use std::cell::RefCell;
use std::fmt::{Debug, Formatter, Result as FmtResult};
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;

#[derive(Clone)]
pub struct KeyOrder<T> {
    keys: GenericVector<(T, u64), RcK>,
    ranks: Ranks<T>,
    origin: isize,
    generation: u64,
}

type SharedRanks<T> = GenericHashMap<T, isize, FxBuildHasher, RcK>;

#[derive(Clone)]
enum Ranks<T> {
    Flat(Rc<FxHashMap<T, isize>>),
    Shared(SharedRanks<T>),
}

impl<T: Clone + Eq + Hash> Ranks<T> {
    fn get(&self, key: &T) -> Option<isize> {
        match self {
            Self::Flat(ranks) => ranks.get(key).copied(),
            Self::Shared(ranks) => ranks.get(key).copied(),
        }
    }

    fn edit(&mut self) -> &mut SharedRanks<T> {
        if let Self::Flat(ranks) = self {
            *self = Self::Shared(
                ranks
                    .iter()
                    .map(|(key, rank)| (key.clone(), *rank))
                    .collect(),
            );
        }
        match self {
            Self::Shared(ranks) => ranks,
            Self::Flat(_) => unreachable!(),
        }
    }
}

impl<T: PartialEq> PartialEq for KeyOrder<T> {
    fn eq(&self, other: &Self) -> bool {
        self.keys.ptr_eq(&other.keys) || self.keys == other.keys
    }
}

impl<T> Default for KeyOrder<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone + Eq + Hash> FromIterator<(T, u64)> for KeyOrder<T> {
    fn from_iter<U: IntoIterator<Item = (T, u64)>>(entries: U) -> Self {
        let keys: GenericVector<_, RcK> = entries.into_iter().collect();
        let ranks: FxHashMap<T, isize> = keys
            .iter()
            .zip(0..)
            .map(|((key, _), rank)| (key.clone(), rank))
            .collect();
        assert_eq!(ranks.len(), keys.len(), "keys must be unique");
        let generation = keys
            .iter()
            .map(|(_, generation)| generation.saturating_add(1))
            .max()
            .unwrap_or(0);
        Self {
            keys,
            ranks: Ranks::Flat(Rc::new(ranks)),
            origin: 0,
            generation,
        }
    }
}

impl<T: Clone + Eq + Hash> FromIterator<T> for KeyOrder<T> {
    fn from_iter<U: IntoIterator<Item = T>>(keys: U) -> Self {
        keys.into_iter()
            .enumerate()
            .map(|(index, key)| (key, index as u64))
            .collect()
    }
}

impl<T> KeyOrder<T> {
    pub fn new() -> Self {
        Self {
            keys: GenericVector::new(),
            ranks: Ranks::Flat(Rc::new(FxHashMap::default())),
            origin: 0,
            generation: 0,
        }
    }
}

impl<T: Clone + Eq + Hash> KeyOrder<T> {
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
    pub fn get(&self, index: usize) -> Option<&T> {
        self.entry(index).map(|(key, _)| key)
    }
    pub fn entry(&self, index: usize) -> Option<&(T, u64)> {
        self.keys.get(index)
    }
    pub fn index_of(&self, key: &T) -> Option<usize> {
        self.ranks
            .get(key)
            .map(|rank| (rank - self.origin) as usize)
    }
    pub fn position(&self, (key, generation): &(T, u64)) -> Option<usize> {
        self.index_of(key)
            .filter(|&index| self.keys[index].1 == *generation)
    }

    pub fn push_back(&mut self, key: T) {
        if self.index_of(&key).is_none() {
            let generation = self.next_generation();
            self.push(key, generation, false);
        }
    }

    pub fn push_front(&mut self, key: T) {
        if self.index_of(&key).is_none() {
            let generation = self.next_generation();
            self.push(key, generation, true);
        }
    }

    fn next_generation(&mut self) -> u64 {
        let generation = self.generation;
        self.generation = self.generation.saturating_add(1);
        generation
    }

    fn push(&mut self, key: T, generation: u64, front: bool) {
        self.generation = self.generation.max(generation.saturating_add(1));
        if front {
            self.origin -= 1;
            self.ranks.edit().insert(key.clone(), self.origin);
            self.keys.push_front((key, generation));
        } else {
            let rank = self.origin + self.len().cast_signed();
            self.ranks.edit().insert(key.clone(), rank);
            self.keys.push_back((key, generation));
        }
    }

    fn reindex(&mut self, range: Range<usize>) {
        for index in range {
            let rank = self.origin + index.cast_signed();
            self.ranks.edit().insert(self.keys[index].0.clone(), rank);
        }
    }

    pub fn remove(&mut self, index: usize) -> T {
        let (key, _) = self.keys.remove(index);
        self.ranks.edit().remove(&key);
        if index < self.len() - index {
            self.origin += 1;
            self.reindex(0..index);
        } else {
            self.reindex(index..self.len());
        }
        key
    }

    pub fn remove_key(&mut self, key: &T) -> Option<usize> {
        let index = self.index_of(key)?;
        self.remove(index);
        Some(index)
    }

    pub fn move_to(&mut self, from: usize, to: usize) {
        if from == to {
            assert!(from < self.len(), "index out of bounds");
            return;
        }
        let key = self.keys.remove(from);
        self.keys.insert(to, key);
        self.reindex(from.min(to)..from.max(to) + 1);
    }
}

struct Entry<V> {
    value: V,
    scope: Scope,
    changed: Signal<()>,
}

struct State<K, V> {
    key: Box<dyn Fn(&V) -> K>,
    entries: FxHashMap<K, Entry<V>>,
    owner: Scope,
}

pub struct KeyedList<K: 'static, V: 'static> {
    state: Stored<State<K, V>>,
    order: Signal<Rc<KeyOrder<K>>>,
    keys: Memo<Vec<K>>,
    revision: Signal<u64>,
}

impl_handle!(KeyedList<T, U>);

impl<K, V> Debug for KeyedList<K, V> {
    fn fmt(&self, f: &mut Formatter<'_>) -> FmtResult {
        f.debug_tuple("KeyedList").field(&self.order).finish()
    }
}

#[track_caller]
pub fn keyed_list<K: Eq + Hash + Clone + 'static, V: 'static>(
    key: impl Fn(&V) -> K + 'static,
) -> KeyedList<K, V> {
    let order = signal(Rc::new(KeyOrder::<K>::new()));
    let keys =
        memo(move || order.with(|order| order.keys.iter().map(|(key, _)| key.clone()).collect()));
    KeyedList {
        state: stored(State {
            key: Box::new(key),
            entries: FxHashMap::default(),
            owner: Scope::new(),
        }),
        order,
        keys,
        revision: signal(0),
    }
}

impl<K: Eq + Hash + Clone + 'static, V: 'static> KeyedList<K, V> {
    pub fn keys(&self) -> ReadSignal<Vec<K>> {
        self.keys
    }

    pub fn order(&self) -> ReadSignal<Rc<KeyOrder<K>>> {
        self.order.read_only()
    }

    pub fn len(&self) -> usize {
        self.order.with(|order| order.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[track_caller]
    pub fn with<U>(&self, key: &K, f: impl FnOnce(&V) -> U) -> Option<U> {
        let mut changed = None;
        let value = self.state.with(|state| {
            let entry = state.entries.get(key)?;
            changed = Some(entry.changed);
            Some(f(&entry.value))
        });
        if let Some(changed) = changed {
            changed.with(|()| ());
        }
        value
    }

    pub fn with_values<U>(&self, f: impl FnOnce(&[&V]) -> U) -> U {
        self.revision.with(|_| ());
        self.order.with_untracked(|order| {
            self.state.with(|state| {
                let values: Vec<&V> = order
                    .keys
                    .iter()
                    .map(|(key, _)| &state.entries[key].value)
                    .collect();
                f(&values)
            })
        })
    }

    #[track_caller]
    pub fn select<U: Clone + PartialEq + 'static>(
        self,
        key: K,
        get: impl Fn(&V) -> U + 'static,
    ) -> Memo<U> {
        let last = RefCell::new(None);
        memo(move || {
            if let Some(value) = self.with(&key, &get) {
                last.replace(Some(value));
            }
            last.borrow()
                .clone()
                .expect("rouge-reactive: a keyed list was read for a key it does not hold")
        })
    }

    pub fn push(&self, value: V) {
        self.extend([value]);
    }

    pub fn prepend(&self, value: V) {
        self.add([value], true);
    }

    pub fn extend(&self, values: impl IntoIterator<Item = V>) {
        self.add(values, false);
    }

    fn add(&self, values: impl IntoIterator<Item = V>, front: bool) {
        self.edit(|state| {
            let mut added = Vec::new();
            for value in values {
                let key = (state.key)(&value);
                if let Some(entry) = state.entries.get_mut(&key) {
                    entry.value = value;
                    entry.changed.set(());
                    continue;
                }
                let scope = state.owner.child();
                let changed = scope.run(|| signal(()));
                added.push((key.clone(), changed.id()));
                let entry = Entry {
                    value,
                    scope,
                    changed,
                };
                state.entries.insert(key, entry);
            }
            if !added.is_empty() {
                self.order.update(|order| {
                    let order = Rc::make_mut(order);
                    for (key, generation) in added {
                        order.push(key, generation, front);
                    }
                });
            }
        });
    }

    pub fn update(&self, key: &K, f: impl FnOnce(&mut V)) -> bool {
        self.edit(|state| {
            let entry = state.entries.get_mut(key);
            entry.map(|entry| entry.change(f)).is_some()
        })
    }

    pub fn update_all(&self, mut f: impl FnMut(&mut V)) {
        self.edit(|state| {
            for entry in state.entries.values_mut() {
                entry.change(&mut f);
            }
        });
    }

    pub fn remove(&self, key: &K) -> Option<V> {
        self.edit(|state| {
            let entry = state.entries.remove(key)?;
            self.order.update(|order| {
                let index = order.index_of(key).expect("entry has an order rank");
                Rc::make_mut(order).remove(index);
            });
            Some(entry.release())
        })
    }

    pub fn move_to(&self, key: &K, index: usize) -> bool {
        let Some((from, to)) = self.order.with_untracked(|order| {
            Some((
                order.index_of(key)?,
                index.min(order.len().saturating_sub(1)),
            ))
        }) else {
            return false;
        };
        if from != to {
            self.edit(|_| {
                self.order
                    .update(|order| Rc::make_mut(order).move_to(from, to));
            });
        }
        true
    }

    pub fn retain(&self, mut keep: impl FnMut(&V) -> bool) {
        self.edit(|state| {
            let before = state.entries.len();
            for (_, entry) in state.entries.extract_if(|_, entry| !keep(&entry.value)) {
                entry.release();
            }
            if state.entries.len() != before {
                self.order.update(|order| {
                    let kept = order
                        .keys
                        .iter()
                        .filter(|(key, _)| state.entries.contains_key(key));
                    *order = Rc::new(kept.cloned().collect());
                });
            }
        });
    }

    pub fn reconcile(&self, values: impl IntoIterator<Item = V>)
    where
        V: PartialEq,
    {
        batch(|| {
            let changed = self.state.update(|state| {
                let mut changed = false;
                let mut kept = FxHashSet::default();
                let mut wanted = Vec::new();
                for value in values {
                    let key = (state.key)(&value);
                    let generation = if let Some(entry) = state.entries.get_mut(&key) {
                        if entry.value != value {
                            entry.change(|held| *held = value);
                            changed = true;
                        }
                        entry.changed.id()
                    } else {
                        let scope = state.owner.child();
                        let changed = scope.run(|| signal(()));
                        let entry = Entry {
                            value,
                            scope,
                            changed,
                        };
                        state.entries.insert(key.clone(), entry);
                        changed.id()
                    };
                    if kept.insert(key.clone()) {
                        wanted.push((key, generation));
                    }
                }
                for (_, entry) in state.entries.extract_if(|key, _| !kept.contains(key)) {
                    entry.release();
                }
                let wanted: KeyOrder<K> = wanted.into_iter().collect();
                if self.order.with_untracked(|order| **order != wanted) {
                    self.order.set(Rc::new(wanted));
                    changed = true;
                }
                changed
            });
            if changed {
                self.revision.update(|revision| *revision += 1);
            }
        });
    }

    fn edit<U>(&self, f: impl FnOnce(&mut State<K, V>) -> U) -> U {
        batch(|| {
            let result = self.state.update(f);
            self.revision.update(|revision| *revision += 1);
            result
        })
    }
}

impl<V> Entry<V> {
    fn change(&mut self, f: impl FnOnce(&mut V)) {
        f(&mut self.value);
        self.changed.set(());
    }

    fn release(self) -> V {
        self.changed.set(());
        self.scope.dispose();
        self.value
    }
}
