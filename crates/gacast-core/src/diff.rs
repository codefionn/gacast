/// A change to a list. Mirrors eyeball-im's `VectorDiff` without depending on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListDiff<T> {
    Append(Vec<T>),
    Clear,
    PushFront(T),
    PushBack(T),
    PopFront,
    PopBack,
    Insert { index: usize, value: T },
    Set { index: usize, value: T },
    Remove { index: usize },
    Truncate { length: usize },
    Reset(Vec<T>),
}

impl<T: Clone> ListDiff<T> {
    /// Applies the diff to `list`.
    ///
    /// Core never panics on a bad adapter event: `Insert` past the end pushes
    /// at the end, `Set` and `Remove` past the end do nothing, and `Truncate`
    /// to a longer length does nothing.
    pub fn apply(&self, list: &mut Vec<T>) {
        match self {
            Self::Append(v) => list.extend(v.iter().cloned()),
            Self::Clear => list.clear(),
            Self::PushFront(v) => list.insert(0, v.clone()),
            Self::PushBack(v) => list.push(v.clone()),
            Self::PopFront => {
                if !list.is_empty() {
                    list.remove(0);
                }
            }
            Self::PopBack => {
                list.pop();
            }
            Self::Insert { index, value } => {
                let i = (*index).min(list.len());
                list.insert(i, value.clone());
            }
            Self::Set { index, value } => {
                if let Some(slot) = list.get_mut(*index) {
                    *slot = value.clone();
                }
            }
            Self::Remove { index } => {
                if *index < list.len() {
                    list.remove(*index);
                }
            }
            Self::Truncate { length } => list.truncate(*length),
            Self::Reset(v) => *list = v.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ListDiff::*;

    fn base() -> Vec<i32> {
        vec![1, 2, 3]
    }

    #[test]
    fn append() {
        let mut l = base();
        Append(vec![4, 5]).apply(&mut l);
        assert_eq!(l, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn clear() {
        let mut l = base();
        Clear.apply(&mut l);
        assert!(l.is_empty());
    }

    #[test]
    fn push_front_back() {
        let mut l = base();
        PushFront(0).apply(&mut l);
        PushBack(9).apply(&mut l);
        assert_eq!(l, [0, 1, 2, 3, 9]);
    }

    #[test]
    fn pop_front_back() {
        let mut l = base();
        PopFront.apply(&mut l);
        PopBack.apply(&mut l);
        assert_eq!(l, [2]);
        let mut e: Vec<i32> = vec![];
        PopFront.apply(&mut e);
        PopBack.apply(&mut e);
        assert!(e.is_empty());
    }

    #[test]
    fn insert() {
        let mut l = base();
        Insert { index: 1, value: 7 }.apply(&mut l);
        assert_eq!(l, [1, 7, 2, 3]);
        Insert {
            index: 99,
            value: 8,
        }
        .apply(&mut l);
        assert_eq!(l, [1, 7, 2, 3, 8]);
    }

    #[test]
    fn set() {
        let mut l = base();
        Set { index: 2, value: 7 }.apply(&mut l);
        assert_eq!(l, [1, 2, 7]);
        Set { index: 5, value: 0 }.apply(&mut l);
        assert_eq!(l, [1, 2, 7]);
    }

    #[test]
    fn remove() {
        let mut l = base();
        Remove { index: 0 }.apply(&mut l);
        assert_eq!(l, [2, 3]);
        Remove { index: 5 }.apply(&mut l);
        assert_eq!(l, [2, 3]);
    }

    #[test]
    fn truncate() {
        let mut l = base();
        Truncate { length: 10 }.apply(&mut l);
        assert_eq!(l, [1, 2, 3]);
        Truncate { length: 1 }.apply(&mut l);
        assert_eq!(l, [1]);
    }

    #[test]
    fn reset() {
        let mut l = base();
        Reset(vec![8, 9]).apply(&mut l);
        assert_eq!(l, [8, 9]);
    }
}
