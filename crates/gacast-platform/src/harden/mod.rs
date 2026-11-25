//! Release-build memory hardening: keep other processes out of gacast's memory, and keep
//! secrets out of core dumps, swap and freed heap pages.
//!
//! Two layers:
//!
//! - [`harden_process`] runs once at startup, only in release builds. On Linux it sets
//!   `PR_SET_DUMPABLE=0` (no core dumps, and `ptrace`/`/proc/<pid>/mem` then need root),
//!   zeroes `RLIMIT_CORE` and, when `RLIMIT_MEMLOCK` is unlimited, `mlockall`s the address
//!   space so pages never reach swap. On
//!   macOS it calls `ptrace(PT_DENY_ATTACH)` and does the rlimit/mlockall pair. On Windows it
//!   sets the dynamic-code mitigation policy, which blocks non-image code injection. In debug
//!   builds it does nothing, so debuggers and tests keep working.
//! - [`SealedBox`], [`SealedBytes`] and [`SealedString`] hold individual secrets in their own
//!   allocation with `PROT_NONE` guard pages on both sides, locked into RAM
//!   (`mlock`/`VirtualLock`), excluded from core dumps (`MADV_DONTDUMP` on Linux) and
//!   zeroized before the memory is released. A buffer overflow in neighboring heap code hits
//!   a guard page instead of the secret, and a freed secret leaves no bytes behind.
//!
//! This module is the one place in the crate that makes raw OS memory calls (SOUL rule 7), so
//! the `unsafe_code` allow lives here and nowhere else.

// The workspace denies unsafe_code; only this module needs it for the OS calls above.
#![allow(unsafe_code)]

use std::fmt;
use std::marker::PhantomData;
use std::sync::OnceLock;

use zeroize::Zeroize;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(any(unix, windows)))]
mod other;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "macos")]
use macos as os;
#[cfg(not(any(unix, windows)))]
use other as os;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
use unix as os;
#[cfg(windows)]
use windows as os;

/// One hardening step and whether it took effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardeningStep {
    /// Short name, stable for logs: `no-ptrace`, `core-dumps-disabled`, `memory-locked`, ...
    pub name: &'static str,
    /// Whether the OS accepted the step. A failed step is a warning, not a reason to refuse
    /// to run: hardening is defense in depth on top of the sealed buffers.
    pub ok: bool,
    /// Human-readable detail, for example the errno when a step failed.
    pub detail: String,
}

/// What [`harden_process`] did to this process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardeningReport {
    /// `false` in debug builds, where hardening is skipped on purpose.
    pub active: bool,
    pub steps: Vec<HardeningStep>,
}

impl HardeningReport {
    /// Whether every step took effect. In a debug build this is `false` because nothing ran.
    pub fn fully_applied(&self) -> bool {
        self.active && self.steps.iter().all(|s| s.ok)
    }
}

impl fmt::Display for HardeningReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.active {
            return write!(f, "inactive (debug build, left debuggable)");
        }
        write!(f, "active:")?;
        for step in &self.steps {
            write!(
                f,
                " {}={}",
                step.name,
                if step.ok { "ok" } else { "FAILED" }
            )?;
        }
        Ok(())
    }
}

/// Hardens this process against memory reads by other processes. Release builds only: in a
/// debug build this is a no-op so debuggers, core dumps and tests keep working. Idempotent:
/// the second and later calls return the report of the first.
///
/// Call once at startup, before any secret is read into memory.
pub fn harden_process() -> HardeningReport {
    static REPORT: OnceLock<HardeningReport> = OnceLock::new();
    REPORT
        .get_or_init(|| {
            if cfg!(debug_assertions) {
                HardeningReport {
                    active: false,
                    steps: vec![HardeningStep {
                        name: "release-only",
                        ok: true,
                        detail: "debug build: memory hardening skipped".to_owned(),
                    }],
                }
            } else {
                let mut report = os::harden();
                report.active = true;
                report
            }
        })
        .clone()
}

/// The page size the OS maps with.
#[cfg(unix)]
fn page_size() -> usize {
    let n = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if n > 0 { n as usize } else { 4096 }
}

/// The Windows page size, 4 KiB on x86_64 and aarch64. `VirtualAlloc` reserves address space
/// in 64 KiB steps, but protection and locking work per page, so guards and the locked part
/// are laid out in pages: every locked page counts against the working-set minimum.
#[cfg(windows)]
fn page_size() -> usize {
    4096
}

/// `VirtualLock` with the working-set minimum raised when the lock does not fit in it.
///
/// Windows caps a process's locked pages at its minimum working set, which starts at a few
/// hundred KiB, so the lock of the first few sealed regions already fails with
/// `ERROR_WORKING_SET_QUOTA`. The fix Microsoft documents is to raise the minimum (and the
/// maximum, which must stay above it) by the region size and try again.
#[cfg(windows)]
fn virtual_lock(data: *const core::ffi::c_void, len: usize) -> ::windows::core::Result<()> {
    use ::windows::Win32::Foundation::ERROR_WORKING_SET_QUOTA;
    use ::windows::Win32::System::Memory::VirtualLock;
    use ::windows::Win32::System::Threading::{
        GetCurrentProcess, GetProcessWorkingSetSize, SetProcessWorkingSetSize,
    };
    use std::sync::Mutex;

    /// Headroom for the pages the working set itself needs besides the locked ones.
    const SLACK: usize = 64 * 1024;
    // Read-modify-write of the process quota: two threads growing it at once would lose one
    // of the increments.
    static GROW: Mutex<()> = Mutex::new(());

    let first = unsafe { VirtualLock(data, len) };
    let Err(err) = first else {
        return Ok(());
    };
    if err.code() != ERROR_WORKING_SET_QUOTA.to_hresult() {
        return Err(err);
    }
    let _guard = GROW.lock().unwrap_or_else(|e| e.into_inner());
    // Another thread may have grown the quota while this one waited.
    if unsafe { VirtualLock(data, len) }.is_ok() {
        return Ok(());
    }
    let process = unsafe { GetCurrentProcess() };
    let (mut min, mut max) = (0usize, 0usize);
    unsafe { GetProcessWorkingSetSize(process, &mut min, &mut max) }?;
    let min = min.saturating_add(len).saturating_add(SLACK);
    let max = max.max(min).saturating_add(len).saturating_add(SLACK);
    unsafe { SetProcessWorkingSetSize(process, min, max) }?;
    unsafe { VirtualLock(data, len) }
}

#[cfg(not(any(unix, windows)))]
fn page_size() -> usize {
    4096
}

fn round_up(len: usize, align: usize) -> Option<usize> {
    len.checked_next_multiple_of(align)
}

/// How a raw region was allocated.
enum Kind {
    #[cfg(unix)]
    Mmap,
    #[cfg(windows)]
    Virtual,
    /// Plain heap: the OS offered no guard-page allocation (or it failed). The bytes are
    /// still zeroized on release, but there are no guards, lock or dump exclusion.
    Heap,
}

/// A raw memory region: guard pages around a usable part, locked and excluded from dumps
/// where the OS allows it. Freed and wiped when dropped.
pub(super) struct RawRegion {
    /// Start of the whole allocation, guards included. Null only for zero-length heap.
    base: *mut u8,
    total: usize,
    /// Start of the usable part, page aligned (or at least `align` on the heap fallback).
    data: *mut u8,
    /// Usable length in bytes (a page multiple on unix/Windows).
    data_len: usize,
    /// Alignment used for heap allocations.
    align: usize,
    kind: Kind,
    locked: bool,
}

impl RawRegion {
    /// A region with room for `len` usable bytes. Never fails: when guarded allocation is
    /// unavailable it falls back to the heap, which still gets zeroized on drop.
    pub(super) fn alloc(len: usize) -> RawRegion {
        Self::alloc_aligned(len, 16)
    }

    /// A region with room for `len` usable bytes aligned to at least `align` (a power of two).
    pub(super) fn alloc_aligned(len: usize, align: usize) -> RawRegion {
        let len = len.max(1);
        let align = align.max(1);
        debug_assert!(align.is_power_of_two());
        #[cfg(unix)]
        if let Some(r) = Self::alloc_mmap(len, align) {
            return r;
        }
        #[cfg(windows)]
        if let Some(r) = Self::alloc_virtual(len, align) {
            return r;
        }
        Self::alloc_heap(len, align)
    }

    /// `mmap` a `PROT_NONE` region with a guard page on each side, then make the middle
    /// readable and writable, lock it into RAM and mark it `MADV_DONTDUMP` (Linux).
    #[cfg(unix)]
    fn alloc_mmap(len: usize, align: usize) -> Option<RawRegion> {
        let page = page_size();
        if align > page {
            return None;
        }
        let data_len = round_up(len, page)?;
        let guards = page.checked_mul(2)?;
        let total = data_len.checked_add(guards)?;
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                total,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if base == libc::MAP_FAILED {
            return None;
        }
        let base = base as *mut u8;
        let data = unsafe { base.add(page) };
        if unsafe {
            libc::mprotect(
                data as *mut libc::c_void,
                data_len,
                libc::PROT_READ | libc::PROT_WRITE,
            )
        } != 0
        {
            unsafe { libc::munmap(base as *mut libc::c_void, total) };
            return None;
        }
        let mut locked = false;
        if unsafe { libc::mlock(data as *mut libc::c_void, data_len) } == 0 {
            locked = true;
        } else {
            log::warn!(
                "mlock of a sealed region failed, secret pages may reach swap: {}",
                std::io::Error::last_os_error()
            );
        }
        // Linux excludes these pages from core dumps even if the process is dumpable again.
        #[cfg(target_os = "linux")]
        if unsafe { libc::madvise(data as *mut libc::c_void, data_len, libc::MADV_DONTDUMP) } != 0 {
            log::warn!(
                "madvise(MADV_DONTDUMP) of a sealed region failed: {}",
                std::io::Error::last_os_error()
            );
        }
        Some(RawRegion {
            base,
            total,
            data,
            data_len,
            align: page,
            kind: Kind::Mmap,
            locked,
        })
    }

    /// `VirtualAlloc` a `PAGE_NOACCESS` region with a guard block on each side, then make the
    /// middle read/write and `VirtualLock` it so it never lands in the pagefile.
    #[cfg(windows)]
    fn alloc_virtual(len: usize, align: usize) -> Option<RawRegion> {
        use ::windows::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READWRITE, VirtualAlloc,
            VirtualFree, VirtualProtect,
        };
        let page = page_size();
        if align > page {
            return None;
        }
        let data_len = round_up(len, page)?;
        let guards = page.checked_mul(2)?;
        let total = data_len.checked_add(guards)?;
        let base = unsafe { VirtualAlloc(None, total, MEM_RESERVE | MEM_COMMIT, PAGE_NOACCESS) };
        if base.is_null() {
            return None;
        }
        let base = base as *mut u8;
        let data = unsafe { base.add(page) };
        let mut old = PAGE_NOACCESS;
        if unsafe {
            VirtualProtect(
                data as *const core::ffi::c_void,
                data_len,
                PAGE_READWRITE,
                &mut old,
            )
        }
        .is_err()
        {
            unsafe {
                let _ = VirtualFree(base as *mut core::ffi::c_void, 0, MEM_RELEASE);
            };
            return None;
        }
        let mut locked = false;
        match virtual_lock(data as *const core::ffi::c_void, data_len) {
            Ok(()) => locked = true,
            Err(e) => log::warn!(
                "VirtualLock of a sealed region failed, secret pages may reach the pagefile: {e}"
            ),
        }
        Some(RawRegion {
            base,
            total,
            data,
            data_len,
            align: page,
            kind: Kind::Virtual,
            locked,
        })
    }

    /// The fallback: plain heap. Zeroized on drop, nothing else.
    fn alloc_heap(len: usize, align: usize) -> RawRegion {
        let align = align.max(16);
        let total = round_up(len, align).expect("sealed allocation size overflow");
        let layout = std::alloc::Layout::from_size_align(total, align).expect("layout in range");
        let base = unsafe { std::alloc::alloc_zeroed(layout) };
        if base.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        RawRegion {
            base,
            total,
            data: base,
            data_len: total,
            align,
            kind: Kind::Heap,
            locked: false,
        }
    }

    /// The usable part. Dereferencing the pointer is the caller's `unsafe`.
    fn data(&self) -> *mut u8 {
        self.data
    }

    /// Zero the usable bytes with volatile writes, then release the region.
    fn destroy(&mut self) {
        unsafe {
            // Raw volatile byte writes avoid forming `&mut [u8]` over any uninitialized padding
            // bytes that a `SealedBox<T>` value may leave behind.
            for i in 0..self.data_len {
                std::ptr::write_volatile(self.data.add(i), 0);
            }
            std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
            match &self.kind {
                #[cfg(unix)]
                Kind::Mmap => {
                    if self.locked {
                        libc::munlock(self.data as *mut libc::c_void, self.data_len);
                    }
                    libc::munmap(self.base as *mut libc::c_void, self.total);
                }
                #[cfg(windows)]
                Kind::Virtual => {
                    use ::windows::Win32::System::Memory::{
                        MEM_RELEASE, VirtualFree, VirtualUnlock,
                    };
                    if self.locked {
                        let _ = VirtualUnlock(self.data as *const core::ffi::c_void, self.data_len);
                    }
                    let _ = VirtualFree(self.base as *mut core::ffi::c_void, 0, MEM_RELEASE);
                }
                Kind::Heap => {
                    let layout = std::alloc::Layout::from_size_align(self.total, self.align)
                        .expect("layout in range");
                    std::alloc::dealloc(self.base, layout);
                }
            }
        }
        self.base = std::ptr::null_mut();
        self.data = std::ptr::null_mut();
        self.total = 0;
        self.data_len = 0;
    }
}

impl Drop for RawRegion {
    fn drop(&mut self) {
        self.destroy();
    }
}

// RawRegion only holds raw pointers it owns exclusively; it is never shared across threads
// without synchronization, and the sealed types below wrap it in Send/Sync wrappers.
unsafe impl Send for RawRegion {}
unsafe impl Sync for RawRegion {}

/// A value of type `T` in sealed memory: guard pages around it, locked into RAM, excluded from
/// core dumps (Linux), and zeroized before the memory is released. `Debug` never prints the
/// value.
///
/// Use for the secrets that live for a long time: keys, tokens, passphrases. Construction
/// never fails; if the OS cannot provide guarded memory the value falls back to the heap,
/// which is still zeroized on drop.
pub struct SealedBox<T> {
    region: RawRegion,
    _marker: PhantomData<T>,
}

impl<T> SealedBox<T> {
    pub fn new(value: T) -> Self {
        let region =
            RawRegion::alloc_aligned(std::mem::size_of::<T>().max(1), std::mem::align_of::<T>());
        unsafe { region.data().cast::<T>().write(value) };
        Self {
            region,
            _marker: PhantomData,
        }
    }
}

impl<T> std::ops::Deref for SealedBox<T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { &*self.region.data().cast::<T>() }
    }
}

impl<T> std::ops::DerefMut for SealedBox<T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.region.data().cast::<T>() }
    }
}

impl<T: Clone> Clone for SealedBox<T> {
    fn clone(&self) -> Self {
        Self::new((**self).clone())
    }
}

impl<T> Drop for SealedBox<T> {
    fn drop(&mut self) {
        // Run T's own Drop first (it may free heap memory T points to), then wipe the whole
        // region, which RawRegion's Drop does after this.
        unsafe { std::ptr::drop_in_place(self.region.data().cast::<T>()) };
    }
}

impl<T> fmt::Debug for SealedBox<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SealedBox(<redacted>)")
    }
}

/// A byte string in sealed memory. `Debug` never prints the bytes.
pub struct SealedBytes {
    region: RawRegion,
    len: usize,
}

impl SealedBytes {
    /// Copies `bytes` into a fresh sealed region.
    pub fn from_slice(bytes: &[u8]) -> Self {
        let region = RawRegion::alloc(bytes.len().max(1));
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), region.data(), bytes.len());
        }
        Self {
            region,
            len: bytes.len(),
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.region.data(), self.len) }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl From<&[u8]> for SealedBytes {
    fn from(bytes: &[u8]) -> Self {
        Self::from_slice(bytes)
    }
}

impl From<Vec<u8>> for SealedBytes {
    fn from(mut bytes: Vec<u8>) -> Self {
        let out = Self::from_slice(&bytes);
        bytes.zeroize();
        out
    }
}

impl Clone for SealedBytes {
    fn clone(&self) -> Self {
        Self::from_slice(self.as_slice())
    }
}

impl AsRef<[u8]> for SealedBytes {
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl std::ops::Deref for SealedBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl std::ops::DerefMut for SealedBytes {
    fn deref_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.region.data(), self.len) }
    }
}

impl fmt::Debug for SealedBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SealedBytes(<redacted>)")
    }
}

/// A UTF-8 string in sealed memory, zeroized on drop. `Debug` never prints it. This is the
/// type for passphrases and other typed secrets.
pub struct SealedString {
    inner: SealedBytes,
}

impl SealedString {
    pub fn as_str(&self) -> &str {
        // Only constructed from &str/String, and DerefMut exposes bytes but never changes the
        // length, so the contents stay valid UTF-8.
        std::str::from_utf8(self.inner.as_slice()).expect("SealedString holds valid UTF-8")
    }
}

impl From<&str> for SealedString {
    fn from(s: &str) -> Self {
        Self {
            inner: SealedBytes::from_slice(s.as_bytes()),
        }
    }
}

impl From<String> for SealedString {
    fn from(mut s: String) -> Self {
        let out = Self::from(s.as_str());
        s.zeroize();
        out
    }
}

impl From<zeroize::Zeroizing<String>> for SealedString {
    fn from(s: zeroize::Zeroizing<String>) -> Self {
        Self::from(s.as_str())
    }
}

impl Clone for SealedString {
    fn clone(&self) -> Self {
        Self::from(self.as_str())
    }
}

impl PartialEq for SealedString {
    fn eq(&self, other: &Self) -> bool {
        let (a, b) = (self.inner.as_slice(), other.inner.as_slice());
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&x, &y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        std::hint::black_box(diff) == 0
    }
}

impl Eq for SealedString {}

impl std::ops::Deref for SealedString {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Debug for SealedString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SealedString(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_box_roundtrips_and_hides_debug() {
        let mut b = SealedBox::new([7u8; 32]);
        assert_eq!(&*b, &[7u8; 32]);
        b[0] = 9;
        assert_eq!(b[0], 9);
        assert_eq!(format!("{b:?}"), "SealedBox(<redacted>)");
        let c = b.clone();
        assert_eq!(&*c, &*b);
    }

    #[test]
    fn sealed_bytes_roundtrip() {
        let data = b"access-token-123".to_vec();
        let s = SealedBytes::from_slice(&data);
        assert_eq!(s.as_slice(), &data[..]);
        assert_eq!(s.len(), data.len());
        assert!(!s.is_empty());
        assert_eq!(&*s, &data[..]);
        assert_eq!(s.to_vec(), data);
        assert_eq!(format!("{s:?}"), "SealedBytes(<redacted>)");
        let c = s.clone();
        assert_eq!(c.as_slice(), s.as_slice());
        assert_ne!(c.as_slice().as_ptr(), s.as_slice().as_ptr());
        // Empty works too.
        let e = SealedBytes::from_slice(&[]);
        assert!(e.is_empty());
        assert!(e.as_slice().is_empty());
    }

    #[test]
    fn sealed_string_from_all_constructors() {
        let a = SealedString::from("hunter2");
        let b = SealedString::from("hunter2".to_owned());
        let c = SealedString::from(zeroize::Zeroizing::new("hunter2".to_owned()));
        assert_eq!(a.as_str(), "hunter2");
        assert_eq!(&*a, "hunter2");
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert_eq!(format!("{a:?}"), "SealedString(<redacted>)");
        assert!(!format!("{a:?}").contains("hunter2"));
        let d = a.clone();
        assert_eq!(d, a);
        assert_ne!(d.as_str().as_ptr(), a.as_str().as_ptr());
    }

    #[cfg(debug_assertions)]
    #[test]
    fn harden_process_is_inactive_in_debug_and_idempotent() {
        // Tests run in debug builds, so hardening must skip itself.
        let r = harden_process();
        assert!(!r.active);
        assert!(!r.fully_applied());
        assert_eq!(r, harden_process());
        assert!(r.to_string().contains("inactive"));
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn harden_process_activates_in_release_and_is_idempotent() {
        let r = harden_process();
        assert!(r.active);
        assert!(!r.steps.is_empty());
        // The second call returns the first report without redoing the work.
        assert_eq!(r, harden_process());
        // On Linux the two unix steps plus PR_SET_DUMPABLE must all have taken effect, except
        // the address-space lock, which is skipped on purpose under a finite memlock limit.
        #[cfg(target_os = "linux")]
        for step in &r.steps {
            let expected =
                step.name != "memory-locked-no-swap" || unix::may_lock_all_memory().is_ok();
            assert_eq!(step.ok, expected, "{r:?}");
        }
    }

    /// The panic this guards against: with `mlockall(MCL_FUTURE)` under the usual 8 MiB memlock
    /// limit, a few 8 MiB thread stacks used up the limit and tokio could not spawn workers.
    #[cfg(all(unix, not(debug_assertions)))]
    #[test]
    fn threads_still_spawn_after_hardening() {
        harden_process();
        let handles: Vec<_> = (0..16)
            .map(|i| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn(move || i)
                    .expect("a thread spawns after hardening")
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    }

    /// The default minimum working set is a few hundred KiB, and locked pages count against
    /// it: without growing the quota, `VirtualLock` failed after a handful of secrets.
    #[cfg(windows)]
    #[test]
    fn many_sealed_regions_all_lock() {
        let regions: Vec<RawRegion> = (0..512).map(|_| RawRegion::alloc(32)).collect();
        assert!(regions.iter().all(|r| matches!(r.kind, Kind::Virtual)));
        let unlocked = regions.iter().filter(|r| !r.locked).count();
        assert_eq!(
            unlocked,
            0,
            "{unlocked} of {} regions not locked",
            regions.len()
        );
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn sealed_regions_are_page_aligned_and_distinct() {
        let r1 = RawRegion::alloc(32);
        let r2 = RawRegion::alloc(32);
        assert_eq!(r1.data() as usize % page_size(), 0);
        assert_eq!(r2.data() as usize % page_size(), 0);
        assert_ne!(r1.data(), r2.data());
        // Write through the whole usable region: the guard pages must not be part of it.
        unsafe {
            std::slice::from_raw_parts_mut(r1.data(), r1.data_len).fill(0xab);
            assert_eq!(*r1.data(), 0xab);
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    #[test]
    fn linux_dumpable_off_and_core_limit_zero() {
        // These change this test process for good, which is fine: cargo test needs no ptrace.
        assert!(linux::set_not_dumpable());
        let dumpable = unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) };
        assert_eq!(dumpable, 0);
        assert!(unix::disable_core_dumps());
        let mut rlim = std::mem::MaybeUninit::<libc::rlimit>::uninit();
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_CORE, rlim.as_mut_ptr()) },
            0
        );
        let rlim = unsafe { rlim.assume_init() };
        assert_eq!(rlim.rlim_cur, 0);
        assert_eq!(rlim.rlim_max, 0);
    }

    #[test]
    fn sealed_box_honors_overalignment_and_sealed_string_eq() {
        #[repr(align(64))]
        struct Aligned64([u8; 64]);

        let boxed = SealedBox::new(Aligned64([0x42; 64]));
        let ptr = (&*boxed) as *const Aligned64 as usize;
        assert_eq!(ptr % 64, 0, "SealedBox must respect align_of::<T>()");
        assert_eq!(boxed.0, [0x42; 64]);

        let a = SealedString::from("hunter2");
        let b = SealedString::from("hunter2".to_owned());
        let c = SealedString::from("hunter3");
        assert_eq!(a, b);
        assert_ne!(a, c);
    }
}
