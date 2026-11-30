use crate::position::Bias;
use crate::sum_tree::{Dimension, Item, SeekTarget, SumTree, Summary};
use std::cmp::Ordering;
use std::fmt::Debug;
use std::iter::from_fn;

#[derive(Clone, Debug)]
struct Entry<T, U> {
    key: T,
    value: U,
}

#[derive(Clone, Debug)]
pub(crate) struct MaxKey<T>(Option<T>);

impl<T> Default for MaxKey<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Clone + Debug> Summary for MaxKey<T> {
    fn add_summary(&mut self, other: &Self) {
        if other.0.is_some() {
            self.0.clone_from(&other.0);
        }
    }
}

impl<T: Clone + Debug, U: Clone + Debug> Item for Entry<T, U> {
    type Summary = MaxKey<T>;

    fn summary(&self) -> Self::Summary {
        MaxKey(Some(self.key.clone()))
    }
}

#[derive(Clone, Debug)]
struct MapKeyRef<'a, T>(Option<&'a T>);

impl<T> Default for MapKeyRef<'_, T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<'a, T: Clone + Debug> Dimension<'a, MaxKey<T>> for MapKeyRef<'a, T> {
    fn add_summary(&mut self, summary: &'a MaxKey<T>) {
        if summary.0.is_some() {
            self.0 = summary.0.as_ref();
        }
    }
}

impl<'a, T: Clone + Debug + Ord> SeekTarget<'a, MaxKey<T>, MapKeyRef<'a, T>> for T {
    fn cmp(&self, position: &MapKeyRef<'a, T>) -> Ordering {
        position
            .0
            .map_or(Ordering::Greater, |key| Ord::cmp(self, key))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TreeMap<T: Clone + Debug + Ord, U: Clone + Debug>(SumTree<Entry<T, U>>);

impl<T: Clone + Debug + Ord, U: Clone + Debug> Default for TreeMap<T, U> {
    fn default() -> Self {
        Self(SumTree::default())
    }
}

impl<T: Clone + Debug + Ord, U: Clone + Debug> TreeMap<T, U> {
    pub(crate) fn get(&self, key: &T) -> Option<&U> {
        let (_, entry) = self.0.find::<MapKeyRef<'_, T>, _>(key, Bias::Left);
        entry
            .filter(|entry| entry.key == *key)
            .map(|entry| &entry.value)
    }

    pub(crate) fn get_le(&self, key: &T) -> Option<(&T, &U)> {
        let (_, prev, _) = self
            .0
            .find_with_prev::<MapKeyRef<'_, T>, _>(key, Bias::Right);
        prev.map(|entry| (&entry.key, &entry.value))
    }

    pub(crate) fn insert(&mut self, key: T, value: U) {
        let mut cursor = self.0.cursor::<MapKeyRef<'_, T>>();
        let mut next = cursor.slice(&key, Bias::Left);
        if cursor.item().is_some_and(|found| found.key == key) {
            cursor.next();
        }
        next.push(Entry { key, value });
        next.append(cursor.suffix());
        drop(cursor);
        self.0 = next;
    }

    pub(crate) fn iter_from<'a>(
        &'a self,
        key: &T,
    ) -> impl Iterator<Item = (&'a T, &'a U)> + use<'a, T, U> {
        let mut cursor = self.0.cursor::<MapKeyRef<'_, T>>();
        cursor.seek(key, Bias::Left);
        from_fn(move || {
            let entry = cursor.item()?;
            cursor.next();
            Some((&entry.key, &entry.value))
        })
    }
}
