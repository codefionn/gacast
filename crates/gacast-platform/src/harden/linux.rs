//! Linux process hardening: besides the unix pair, `PR_SET_DUMPABLE=0` makes the kernel refuse
//! core dumps and makes `ptrace`, `/proc/<pid>/mem` and friends require root (CAP_SYS_PTRACE),
//! so a same-user process can no longer read gacast's memory.

use super::{HardeningReport, HardeningStep, unix};

/// `prctl(PR_SET_DUMPABLE, 0)`. Returns whether the call succeeded.
pub(super) fn set_not_dumpable() -> bool {
    (unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) }) == 0
}

pub(super) fn harden() -> HardeningReport {
    let mut report = unix::harden();
    let ok = set_not_dumpable();
    let detail = if ok {
        "ptrace and /proc/<pid>/mem now need root".to_owned()
    } else {
        std::io::Error::last_os_error().to_string()
    };
    report.steps.push(HardeningStep {
        name: "no-ptrace-no-proc-mem",
        ok,
        detail,
    });
    report
}
