//! A debug guard for SOUL §3 rule 1: nothing slow runs on the UI thread.
//!
//! [`crate::build`] marks the calling thread as the UI thread. Every store
//! and secret-store call in this crate asserts it is not on that thread. A
//! `debug_assert`, so release builds pay nothing.

use std::cell::Cell;

thread_local! {
    static UI_THREAD: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn mark_ui_thread() {
    UI_THREAD.with(|flag| flag.set(true));
}

/// Whether this thread owns the UI (it called [`crate::build`]).
pub fn is_ui_thread() -> bool {
    UI_THREAD.with(Cell::get)
}

/// Panics in debug builds when called on the UI thread.
#[track_caller]
pub fn assert_off_ui_thread(what: &str) {
    debug_assert!(
        !is_ui_thread(),
        "{what} ran on the UI thread; it belongs on the runtime"
    );
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;

    #[test]
    fn store_calls_on_the_ui_thread_trip_the_assertion() {
        let ui = std::thread::spawn(|| {
            assert_off_ui_thread("fine before marking");
            mark_ui_thread();
            assert!(is_ui_thread());
            assert_off_ui_thread("GlueSQL");
        });
        assert!(
            ui.join().is_err(),
            "the assertion must fire on the UI thread"
        );
        // Another thread is not the UI thread.
        std::thread::spawn(|| assert_off_ui_thread("GlueSQL"))
            .join()
            .expect("other threads may call the store");
    }
}
