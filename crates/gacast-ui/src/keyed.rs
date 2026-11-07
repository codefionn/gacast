//! A list that patches instead of rebuilding.
//!
//! [`KeyedList`] mirrors a `Vec<T>` next to a schnellui
//! [`VirtualListController`]. A [`ListDiff`] from core maps onto controller
//! calls (`insert`, `remove`, `refresh`), so rows that survive keep their
//! widgets. Only `Reset` and `Clear` replace the key sequence, and even then
//! rows whose key stays keep their widgets.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::hash::Hash;
use std::rc::Rc;

use gacast_core::ListDiff;
use schnellui::widgets::VirtualListController;

/// Counts what a list did, so tests can tell a patch from a rebuild.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PatchStats {
    pub inserts: usize,
    pub removes: usize,
    pub refreshes: usize,
    /// Calls that replaced the whole key sequence.
    pub replaces: usize,
}

type MakeKey<K, T> = Box<dyn FnMut(Option<&K>, &T) -> K>;

struct Inner<K, T> {
    items: Vec<(K, T)>,
    make_key: MakeKey<K, T>,
    stats: PatchStats,
    /// Keys whose mounted widget may be out of date until the next frame: the
    /// controller keeps a removed key's row mounted until it reconciles, and a
    /// `replace` clears its pending refreshes. Emptied by `end_frame`.
    touched: HashSet<K>,
}

/// Items plus the controller that mounts them.
pub struct KeyedList<K, T> {
    inner: Rc<RefCell<Inner<K, T>>>,
    controller: VirtualListController<K>,
    revision: Rc<Cell<u64>>,
}

impl<K, T> Clone for KeyedList<K, T> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
            controller: self.controller.clone(),
            revision: Rc::clone(&self.revision),
        }
    }
}

impl<K, T> KeyedList<K, T>
where
    K: Clone + Eq + Hash + 'static,
    T: Clone + PartialEq + 'static,
{
    /// `make_key(previous, value)` names a row. `previous` is the key of the row
    /// a `Set` replaces. Keys must be unique, a duplicate updates the row that
    /// already has the key.
    pub fn new(
        estimated_row_height: f32,
        make_key: impl FnMut(Option<&K>, &T) -> K + 'static,
    ) -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner {
                items: Vec::new(),
                make_key: Box::new(make_key),
                stats: PatchStats::default(),
                touched: HashSet::new(),
            })),
            controller: VirtualListController::new(std::iter::empty(), estimated_row_height),
            revision: Rc::new(Cell::new(0)),
        }
    }

    /// The controller to hand to a `VirtualList`.
    pub fn controller(&self) -> VirtualListController<K> {
        self.controller.clone()
    }

    /// The current value of the row named `key`.
    pub fn get(&self, key: &K) -> Option<T> {
        let inner = self.inner.borrow();
        inner
            .items
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }

    pub fn len(&self) -> usize {
        self.inner.borrow().items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether any value matches `f`, without copying the values.
    pub fn any(&self, f: impl Fn(&T) -> bool) -> bool {
        self.inner.borrow().items.iter().any(|(_, v)| f(v))
    }

    /// A copy of the values in order.
    pub fn values(&self) -> Vec<T> {
        self.inner
            .borrow()
            .items
            .iter()
            .map(|(_, v)| v.clone())
            .collect()
    }

    /// A copy of the keys in order.
    pub fn keys(&self) -> Vec<K> {
        self.inner
            .borrow()
            .items
            .iter()
            .map(|(k, _)| k.clone())
            .collect()
    }

    pub fn stats(&self) -> PatchStats {
        self.inner.borrow().stats
    }

    /// Bumps whenever the list changed. Lets a caller notice a change cheaply.
    pub fn revision(&self) -> u64 {
        self.revision.get()
    }

    fn bump(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }

    /// Rebuilds the row named `key` in place (selection changed, say).
    pub fn refresh(&self, key: &K) {
        self.controller.refresh(key);
        let mut inner = self.inner.borrow_mut();
        inner.stats.refreshes += 1;
        inner.touched.insert(key.clone());
    }

    /// Tells the list that a frame has consumed every pending patch. Call it
    /// after the host's per-frame sync. Until then, a key that was removed or
    /// refreshed rebuilds its row when it comes back in the same frame.
    pub fn end_frame(&self) {
        self.inner.borrow_mut().touched.clear();
    }

    /// Replaces all rows. Rows whose key stays keep their widgets.
    pub fn reset(&self, values: &[T]) {
        let mut inner = self.inner.borrow_mut();
        let mut seen = HashSet::new();
        let mut items: Vec<(K, T)> = Vec::with_capacity(values.len());
        for value in values {
            let key = (inner.make_key)(None, value);
            if seen.insert(key.clone()) {
                items.push((key, value.clone()));
            } else if let Some(slot) = items.iter_mut().find(|(k, _)| *k == key) {
                slot.1 = value.clone();
            }
        }
        let old = std::mem::take(&mut inner.items);
        for (key, _) in &old {
            if !seen.contains(key) {
                inner.touched.insert(key.clone());
            }
        }
        let same_keys = old.len() == items.len() && old.iter().zip(&items).all(|(o, n)| o.0 == n.0);
        // `replace` clears pending refreshes, so it must run before them.
        if !same_keys {
            self.controller
                .replace(items.iter().map(|(k, _)| k.clone()));
            inner.stats.replaces += 1;
        }
        for (key, value) in &items {
            if old.iter().any(|(k, v)| k == key && v != value) {
                self.controller.refresh(key);
                inner.stats.refreshes += 1;
                inner.touched.insert(key.clone());
            } else if inner.touched.contains(key) {
                // `replace` dropped the refresh this key still needs.
                self.controller.refresh(key);
            }
        }
        inner.items = items;
        drop(inner);
        self.bump();
    }

    /// Patches the list.
    pub fn apply(&self, diff: &ListDiff<T>) {
        match diff {
            ListDiff::Append(values) => {
                for value in values {
                    let at = self.len();
                    self.insert_at(at, value);
                }
            }
            ListDiff::Clear => self.reset(&[]),
            ListDiff::PushFront(value) => self.insert_at(0, value),
            ListDiff::PushBack(value) => {
                let at = self.len();
                self.insert_at(at, value);
            }
            ListDiff::PopFront => self.remove_at(0),
            ListDiff::PopBack => {
                if let Some(last) = self.len().checked_sub(1) {
                    self.remove_at(last);
                }
            }
            ListDiff::Insert { index, value } => {
                let at = (*index).min(self.len());
                self.insert_at(at, value);
            }
            ListDiff::Set { index, value } => self.set_at(*index, value),
            ListDiff::Remove { index } => self.remove_at(*index),
            ListDiff::Truncate { length } => {
                while self.len() > *length {
                    self.remove_at(self.len() - 1);
                }
            }
            ListDiff::Reset(values) => self.reset(values),
        }
        self.bump();
    }

    fn insert_at(&self, index: usize, value: &T) {
        let mut inner = self.inner.borrow_mut();
        let key = (inner.make_key)(None, value);
        if let Some(slot) = inner.items.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = value.clone();
            self.controller.refresh(&key);
            inner.stats.refreshes += 1;
            inner.touched.insert(key);
            return;
        }
        let index = index.min(inner.items.len());
        inner.items.insert(index, (key.clone(), value.clone()));
        self.controller.insert(index, key.clone());
        if inner.touched.contains(&key) {
            // The old row for this key is still mounted: rebuild it.
            self.controller.refresh(&key);
        }
        inner.stats.inserts += 1;
    }

    fn remove_at(&self, index: usize) {
        let mut inner = self.inner.borrow_mut();
        if index >= inner.items.len() {
            return;
        }
        let (key, _) = inner.items.remove(index);
        self.controller.remove(&key);
        inner.touched.insert(key);
        inner.stats.removes += 1;
    }

    fn set_at(&self, index: usize, value: &T) {
        let old_key = {
            let inner = self.inner.borrow();
            match inner.items.get(index) {
                Some((k, _)) => k.clone(),
                None => return,
            }
        };
        let new_key = (self.inner.borrow_mut().make_key)(Some(&old_key), value);
        if new_key == old_key {
            let mut inner = self.inner.borrow_mut();
            inner.items[index].1 = value.clone();
            self.controller.refresh(&old_key);
            inner.stats.refreshes += 1;
            inner.touched.insert(old_key);
        } else {
            self.remove_at(index);
            self.insert_at(index, value);
        }
    }
}
