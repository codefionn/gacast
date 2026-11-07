use eyeball_im::VectorDiff;
use gacast_core::ListDiff;

/// Maps an SDK vector diff onto a core list diff, converting each value.
pub(crate) fn list_diff<T: Clone, U>(d: VectorDiff<T>, mut f: impl FnMut(T) -> U) -> ListDiff<U> {
    match d {
        VectorDiff::Append { values } => ListDiff::Append(values.into_iter().map(f).collect()),
        VectorDiff::Clear => ListDiff::Clear,
        VectorDiff::PushFront { value } => ListDiff::PushFront(f(value)),
        VectorDiff::PushBack { value } => ListDiff::PushBack(f(value)),
        VectorDiff::PopFront => ListDiff::PopFront,
        VectorDiff::PopBack => ListDiff::PopBack,
        VectorDiff::Insert { index, value } => ListDiff::Insert {
            index,
            value: f(value),
        },
        VectorDiff::Set { index, value } => ListDiff::Set {
            index,
            value: f(value),
        },
        VectorDiff::Remove { index } => ListDiff::Remove { index },
        VectorDiff::Truncate { length } => ListDiff::Truncate { length },
        VectorDiff::Reset { values } => ListDiff::Reset(values.into_iter().map(f).collect()),
    }
}
