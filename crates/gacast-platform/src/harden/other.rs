//! A platform gacast does not target: no process hardening available. Sealed buffers still
//! fall back to zeroized heap memory.

use super::{HardeningReport, HardeningStep};

pub(super) fn harden() -> HardeningReport {
    HardeningReport {
        active: false, // the caller marks it active
        steps: vec![HardeningStep {
            name: "unsupported-os",
            ok: false,
            detail: "no memory hardening implemented for this OS".to_owned(),
        }],
    }
}
