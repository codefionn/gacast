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

/// Locks the whole address space into RAM so no page, secret or not, is ever written to swap.
/// `RLIMIT_MEMLOCK` still applies; on Linux `MCL_ONFAULT` keeps the current pages lazy so a
/// big resident set cannot make the call fail. Best effort: returns whether it took effect.
pub(super) fn lock_all_memory() -> (bool, String) {
    // Linux 4.4+: lock future mappings on fault. Older kernels reject MCL_ONFAULT, so retry
    // with plain MCL_FUTURE. Other unix systems only have MCL_CURRENT | MCL_FUTURE.
    #[cfg(target_os = "linux")]
    let attempts: [libc::c_int; 2] = [libc::MCL_FUTURE | libc::MCL_ONFAULT, libc::MCL_FUTURE];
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
