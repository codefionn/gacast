//! macOS process hardening: besides the unix pair, `ptrace(PT_DENY_ATTACH)` makes the kernel
//! refuse debugger attaches to this process.

use super::{HardeningReport, HardeningStep, unix};

/// `ptrace(PT_DENY_ATTACH, 0, NULL, 0)`. Returns whether the call succeeded.
#[allow(unsafe_code)]
pub(super) fn deny_debugger_attach() -> bool {
    (unsafe { libc::ptrace(libc::PT_DENY_ATTACH, 0, std::ptr::null_mut(), 0) }) == 0
}

pub(super) fn harden() -> HardeningReport {
    let mut report = unix::harden();
    let ok = deny_debugger_attach();
    let detail = if ok {
        "debugger attach denied".to_owned()
    } else {
        std::io::Error::last_os_error().to_string()
    };
    report.steps.push(HardeningStep {
        name: "no-debugger-attach",
        ok,
        detail,
    });
    report
}
