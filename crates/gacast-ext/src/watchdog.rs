//! The time slice of an extension.
//!
//! The VM thread arms the watchdog before it runs Lua (the initial load or one event handler)
//! and disarms it afterwards. A separate thread sets the VM's interrupt flag when the slice
//! runs out. oximond turns the flag into a catchable "interrupted!" error, so a script that
//! catches it with `pcall` and loops on gets the flag again every few milliseconds. If the VM
//! still has not returned after a grace period, the watchdog reports the extension as stuck.

use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const REFIRE: Duration = Duration::from_millis(5);

#[derive(Default)]
struct State {
    deadline: Option<Instant>,
    fired: bool,
    stuck_reported: bool,
    closed: bool,
}

pub(crate) struct Watchdog {
    shared: Arc<(Mutex<State>, Condvar)>,
    flag: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    slice: Duration,
}

impl Watchdog {
    /// `on_stuck` runs on the watchdog thread when the VM ignored the flag for `grace` after
    /// the slice ended.
    pub(crate) fn spawn(
        slice: Duration,
        grace: Duration,
        flag: Arc<AtomicBool>,
        on_stuck: impl FnOnce() + Send + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let thread = {
            let shared = Arc::clone(&shared);
            let flag = Arc::clone(&flag);
            std::thread::Builder::new()
                .name("gacast-ext-watchdog".to_owned())
                .spawn(move || run(&shared, &flag, grace, on_stuck))?
        };
        Ok(Self {
            shared,
            flag,
            thread: Some(thread),
            slice,
        })
    }

    /// Starts a slice.
    pub(crate) fn arm(&self) {
        let (lock, cv) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.deadline = Some(Instant::now() + self.slice);
        st.fired = false;
        cv.notify_all();
    }

    /// Ends the slice and reports whether the watchdog had to fire during it.
    pub(crate) fn disarm(&self) -> bool {
        let fired = {
            let (lock, _) = &*self.shared;
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.deadline = None;
            std::mem::take(&mut st.fired)
        };
        // The watchdog cannot fire again until the next `arm`, so a flag left over from the end
        // of this slice is cleared here and cannot interrupt the next one.
        self.flag.store(false, Ordering::SeqCst);
        fired
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.shared;
            lock.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
            cv.notify_all();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(
    shared: &(Mutex<State>, Condvar),
    flag: &AtomicBool,
    grace: Duration,
    on_stuck: impl FnOnce(),
) {
    let (lock, cv) = shared;
    let mut on_stuck = Some(on_stuck);
    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if st.closed {
            return;
        }
        let Some(deadline) = st.deadline else {
            st = cv.wait(st).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        let now = Instant::now();
        if now < deadline {
            st = cv
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
            continue;
        }
        flag.store(true, Ordering::SeqCst);
        st.fired = true;
        if now >= deadline + grace && !st.stuck_reported {
            st.stuck_reported = true;
            if let Some(f) = on_stuck.take() {
                drop(st);
                f();
                st = lock.lock().unwrap_or_else(|e| e.into_inner());
            }
        }
        st = cv
            .wait_timeout(st, REFIRE)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}
