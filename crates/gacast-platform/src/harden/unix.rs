//! Unix process hardening shared by Linux and macOS: no core dumps, no swap.

use super::{HardeningReport, HardeningStep};

/// Zeroes `RLIMIT_CORE` so the kernel writes no core file even if the process stays dumpable.
/// Returns whether the call succeeded.
pub(super) fn disable_core_dumps() -> bool {
    let zero = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    (unsafe { libc::setrlimit(libc::RLIMIT_CORE, &zero) }) == 0
}

/// Raises the soft `RLIMIT_MEMLOCK` to the hard one, then says whether the process may lock
/// every future mapping: the limit is unlimited, or (Linux) the process has `CAP_IPC_LOCK`.
///
/// With `MCL_FUTURE` the kernel charges the full size of each new mapping against
/// `RLIMIT_MEMLOCK` as it is created, even with `MCL_ONFAULT`. Under the usual 8 MiB limit the
/// first thread stack or two use it up, and from then on `mmap` fails with `EAGAIN`: tokio
/// panics with "OS can't spawn worker thread" and D-Bus connections fail. So a finite limit
/// means no `mlockall` at all. `Err` carries the reason for the report.
pub(super) fn may_lock_all_memory() -> Result<(), String> {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if (unsafe { libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut lim) }) != 0 {
        return Err(format!(
            "getrlimit(RLIMIT_MEMLOCK): {}",
            std::io::Error::last_os_error()
        ));
    }
    if lim.rlim_cur != lim.rlim_max {
        let raised = libc::rlimit {
            rlim_cur: lim.rlim_max,
            rlim_max: lim.rlim_max,
        };
        if (unsafe { libc::setrlimit(libc::RLIMIT_MEMLOCK, &raised) }) == 0 {
            lim = raised;
        }
    }
    if lim.rlim_cur == libc::RLIM_INFINITY || has_ipc_lock_capability() {
        return Ok(());
    }
    Err(format!(
        "skipped: RLIMIT_MEMLOCK is {} KiB, and locking all future mappings under a finite limit \
         makes thread and memory allocation fail; sealed secrets are still locked one by one. \
         Set memlock to unlimited (limits.conf, or LimitMEMLOCK=infinity) to lock everything",
        lim.rlim_cur / 1024
    ))
}

/// Whether `CAP_IPC_LOCK` is in the effective set, which lifts `RLIMIT_MEMLOCK`.
#[cfg(target_os = "linux")]
fn has_ipc_lock_capability() -> bool {
    const CAP_IPC_LOCK: u32 = 14;
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|l| l.strip_prefix("CapEff:"))
                .and_then(|hex| u64::from_str_radix(hex.trim(), 16).ok())
        })
        .is_some_and(|caps| caps & (1 << CAP_IPC_LOCK) != 0)
}

#[cfg(not(target_os = "linux"))]
fn has_ipc_lock_capability() -> bool {
    false
}

/// Locks the whole address space into RAM so no page, secret or not, is ever written to swap.
/// Only when [`may_lock_all_memory`] allows it. On Linux `MCL_ONFAULT` keeps the current pages
/// lazy so a big resident set cannot make the call fail. Best effort: returns whether it took
/// effect.
pub(super) fn lock_all_memory() -> (bool, String) {
    if let Err(why) = may_lock_all_memory() {
        return (false, why);
    }
    // Linux 4.4+: lock current and future mappings on fault. Older kernels reject MCL_ONFAULT,
    // so retry with MCL_CURRENT | MCL_FUTURE.
    #[cfg(target_os = "linux")]
    let attempts: [libc::c_int; 2] = [
        libc::MCL_CURRENT | libc::MCL_FUTURE | libc::MCL_ONFAULT,
        libc::MCL_CURRENT | libc::MCL_FUTURE,
    ];
    #[cfg(not(target_os = "linux"))]
    let attempts: [libc::c_int; 1] = [libc::MCL_CURRENT | libc::MCL_FUTURE];
    let mut last = String::new();
    for flags in attempts {
        if (unsafe { libc::mlockall(flags) }) == 0 {
            return (true, format!("mlockall({flags:#x})"));
        }
        last = std::io::Error::last_os_error().to_string();
    }
    (false, last)
}

/// The unix part of [`super::harden_process`]: core dumps off, memory locked.
pub(super) fn harden() -> HardeningReport {
    let core_ok = disable_core_dumps();
    let core_detail = if core_ok {
        "RLIMIT_CORE=0".to_owned()
    } else {
        std::io::Error::last_os_error().to_string()
    };
    let (lock_ok, lock_detail) = lock_all_memory();
    HardeningReport {
        active: false, // the caller marks it active
        steps: vec![
            HardeningStep {
                name: "core-dumps-disabled",
                ok: core_ok,
                detail: core_detail,
            },
            HardeningStep {
                name: "memory-locked-no-swap",
                ok: lock_ok,
                detail: lock_detail,
            },
        ],
    }
}
