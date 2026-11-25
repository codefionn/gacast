//! The id Windows knows gacast by. The installer puts it on the Start menu shortcut; an MSIX
//! package brings an id of its own, and then the package's wins.

/// Whether this process runs from an MSIX package, which gives it the package's identity.
/// Always false outside Windows.
#[must_use]
pub fn is_packaged() -> bool {
    imp::is_packaged()
}

/// Names the process to the Windows shell as `id`, the AppUserModelID on the installer's Start
/// menu shortcut, so the taskbar groups gacast's windows under that shortcut. A packaged
/// process keeps the package's id. Does nothing outside Windows.
pub fn set_process_app_id(id: &str) {
    if let Err(e) = imp::set_process_app_id(id) {
        log::warn!("could not set the AppUserModelID {id}: {e}");
    }
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod imp {
    use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    use windows::core::HSTRING;

    pub(super) fn is_packaged() -> bool {
        let mut len = 0u32;
        // SAFETY: a zero length and no buffer only ask for the length; a packaged process
        // answers ERROR_INSUFFICIENT_BUFFER and writes nothing but `len`.
        let result = unsafe { GetCurrentPackageFullName(&mut len, None) };
        result != APPMODEL_ERROR_NO_PACKAGE
    }

    pub(super) fn set_process_app_id(id: &str) -> Result<(), String> {
        if is_packaged() {
            return Ok(());
        }
        // SAFETY: the HSTRING outlives the call, which copies the id.
        unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(id)) }
            .map_err(|e| e.to_string())
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    pub(super) fn is_packaged() -> bool {
        false
    }

    pub(super) fn set_process_app_id(_id: &str) -> Result<(), String> {
        Ok(())
    }
}
