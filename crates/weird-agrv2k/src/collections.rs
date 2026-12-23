//! Containers that iterate in the same order as nextpnr's, so ported code
//! that takes "the first" of something picks the same one.

use indexmap::IndexMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

type Fx = BuildHasherDefault<FxHasher>;

/// A small fast hasher for dense integer keys.
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);

impl FxHasher {
    #[inline]
    fn add(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.add(b as u64);
        }
    }
    fn write_u32(&mut self, i: u32) {
        self.add(i as u64);
    }
    fn write_i32(&mut self, i: i32) {
        self.add(i as u32 as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

/// nextpnr's `dict`: iterates newest first, and erasing moves the newest
/// entry into the hole.
#[derive(Clone, Debug)]
pub struct Dict<K, V>(IndexMap<K, V, Fx>);

impl<K, V> Default for Dict<K, V> {
    fn default() -> Self {
        Dict(IndexMap::default())
    }
}

impl<K: Hash + Eq, V> Dict<K, V> {
    /// An empty dict.
    pub fn new() -> Self {
        Self::default()
    }
    /// Insert or replace; a new key goes last in storage (first in iteration).
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        self.0.insert(key, value)
    }
    /// The value at `key`.
    pub fn get(&self, key: &K) -> Option<&V> {
        self.0.get(key)
    }
    /// The value at `key`, mutably.
    pub fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        self.0.get_mut(key)
    }
    /// The value at `key`, inserting a default.
    pub fn entry_or_default(&mut self, key: K) -> &mut V
    where
        V: Default,
    {
        self.0.entry(key).or_default()
    }
    /// Whether `key` is present.
    pub fn contains_key(&self, key: &K) -> bool {
        self.0.contains_key(key)
    }
    /// Remove `key` the way nextpnr does.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        self.0.swap_remove(key)
    }
    /// Number of entries.
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// Whether there are no entries.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Iterate in nextpnr's order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&K, &V)> + ExactSizeIterator {
        self.0.iter().rev()
    }
    /// Iterate mutably in nextpnr's order.
    pub fn iter_mut(&mut self) -> impl DoubleEndedIterator<Item = (&K, &mut V)> {
        self.0.iter_mut().rev()
    }
    /// Keys in nextpnr's order.
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &K> {
        self.0.keys().rev()
    }
    /// Values in nextpnr's order.
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> {
        self.0.values().rev()
    }
    /// Remove every entry.
    pub fn clear(&mut self) {
        self.0.clear()
    }
}

/// nextpnr's `pool`: a set with [`Dict`]'s iteration and erase order.
#[derive(Clone, Debug)]
pub struct Pool<K>(IndexMap<K, (), Fx>);

impl<K> Default for Pool<K> {
    fn default() -> Self {
        Pool(IndexMap::default())
    }
}

impl<K: Hash + Eq> Pool<K> {
    /// An empty pool.
    pub fn new() -> Self {
        Self::default()
    }
    /// Insert; whether `key` was new (`insert(..).second`).
    pub fn insert(&mut self, key: K) -> bool {
        self.0.insert(key, ()).is_none()
    }
    /// Whether `key` is present.
    pub fn contains(&self, key: &K) -> bool {
        self.0.contains_key(key)
    }
    /// Remove `key` the way nextpnr does; whether it was present.
    pub fn remove(&mut self, key: &K) -> bool {
        self.0.swap_remove(key).is_some()
    }
    /// Number of entries.
    pub fn len(&self) -> usize {
        self.0.len()
    }
    /// Whether there are no entries.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Iterate in nextpnr's order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &K> + ExactSizeIterator {
        self.0.keys().rev()
    }
    /// Remove every entry.
    pub fn clear(&mut self) {
        self.0.clear()
    }
}

impl<K: Hash + Eq> FromIterator<K> for Pool<K> {
    fn from_iter<I: IntoIterator<Item = K>>(iter: I) -> Self {
        let mut p = Pool::new();
        for k in iter {
            p.insert(k);
        }
        p
    }
}

/// nextpnr's `indexed_store`: stable slot indices, freed slots reused most
/// recently freed first.
#[derive(Clone, Debug)]
pub struct IndexedStore<T> {
    slots: Vec<Option<T>>,
    next_free: Vec<i32>,
    first_free: i32,
    active: usize,
}

impl<T> Default for IndexedStore<T> {
    fn default() -> Self {
        IndexedStore {
            slots: Vec::new(),
            next_free: Vec::new(),
            first_free: 0,
            active: 0,
        }
    }
}

impl<T> IndexedStore<T> {
    /// Add an item, returning its slot.
    pub fn add(&mut self, value: T) -> usize {
        let index = self.first_free as usize;
        self.active += 1;
        if index < self.slots.len() {
            self.first_free = self.next_free[index];
            self.slots[index] = Some(value);
        } else {
            self.slots.push(Some(value));
            self.next_free.push(i32::MAX);
            self.first_free = self.slots.len() as i32;
        }
        index
    }
    /// Remove the item in `index`.
    pub fn remove(&mut self, index: usize) -> T {
        let value = self.slots[index].take().expect("removing an empty slot");
        self.next_free[index] = self.first_free;
        self.first_free = index as i32;
        self.active -= 1;
        value
    }
    /// The item in `index`.
    pub fn get(&self, index: usize) -> Option<&T> {
        self.slots.get(index).and_then(Option::as_ref)
    }
    /// The item in `index`, mutably.
    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.slots.get_mut(index).and_then(Option::as_mut)
    }
    /// Number of items.
    pub fn len(&self) -> usize {
        self.active
    }
    /// Whether there are no items.
    pub fn is_empty(&self) -> bool {
        self.active == 0
    }
    /// One past the highest slot ever used.
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }
    /// Items with their slots, in slot order.
    pub fn iter(&self) -> impl Iterator<Item = (usize, &T)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|v| (i, v)))
    }
    /// Remove every item.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dict_order_matches_nextpnr() {
        let mut d = Dict::new();
        for k in 0..5 {
            d.insert(k, ());
        }
        assert_eq!(d.keys().copied().collect::<Vec<_>>(), [4, 3, 2, 1, 0]);
        d.remove(&1);
        assert_eq!(d.keys().copied().collect::<Vec<_>>(), [3, 2, 4, 0]);
    }

    #[test]
    fn store_reuses_freed_slots() {
        let mut s = IndexedStore::default();
        let a = s.add('a');
        let b = s.add('b');
        s.add('c');
        s.remove(a);
        s.remove(b);
        assert_eq!(s.add('d'), b);
        assert_eq!(s.add('e'), a);
        assert_eq!(s.add('f'), 3);
    }
}
