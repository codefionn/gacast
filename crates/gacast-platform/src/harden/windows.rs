//! Windows process hardening. Windows has no `PR_SET_DUMPABLE`: another process with debug
//! access can still write a minidump, so the sealed buffers additionally `VirtualLock` their
//! pages, which keeps them out of the pagefile. What the process itself can do is block
//! dynamic code injection, the usual way to get code into the process and read its memory.

use super::{HardeningReport, HardeningStep};

/// `PROCESS_MITIGATION_DYNAMIC_CODE_POLICY` with `ProhibitDynamicCode` set: no JIT or
/// image-less executable code in this process. Matches the SDK struct, which is one DWORD.
#[repr(C)]
struct DynamicCodePolicy {
    flags: u32,
}

const PROHIBIT_DYNAMIC_CODE: u32 = 1;

pub(super) fn harden() -> HardeningReport {
    use ::windows::Win32::System::Threading::{
        ProcessDynamicCodePolicy, SetProcessMitigationPolicy,
    };

    let policy = DynamicCodePolicy {
        flags: PROHIBIT_DYNAMIC_CODE,
    };
    let result = unsafe {
        SetProcessMitigationPolicy(
            ProcessDynamicCodePolicy,
            &policy as *const DynamicCodePolicy as *const core::ffi::c_void,
            std::mem::size_of::<DynamicCodePolicy>(),
        )
    };
    let (ok, detail) = match result {
        Ok(()) => (true, "dynamic code injection prohibited".to_owned()),
        Err(e) => (false, e.to_string()),
    };
    HardeningReport {
        active: false, // the caller marks it active
        steps: vec![HardeningStep {
            name: "no-dynamic-code-injection",
            ok,
            detail,
        }],
    }
}
