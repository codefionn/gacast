//! Asking the user for a file through the system's open or save dialog.
//!
//! The dialog belongs to the OS: the desktop portal on Linux, the common item dialog on
//! Windows and the system's file chooser on macOS. A test never opens one: it plugs in a
//! [`FakeFilePicker`].

use std::fmt;
use std::path::PathBuf;

/// What the open dialog says to the user. The texts come from the caller, in the language of
/// the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickRequest {
    /// The title of the dialog.
    pub title: String,
    /// The name of the one file type the dialog offers, for example `Layout files`.
    pub filter: String,
    /// The extensions of that type, without a dot: `["json"]`, or `["png", "jpg"]` for
    /// pictures. Empty offers every file, and `filter` is then not shown.
    pub extensions: Vec<String>,
}

impl PickRequest {
    /// The extensions as glob patterns: `*.png`. The macOS chooser takes the bare names.
    #[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
    fn globs(&self) -> impl Iterator<Item = String> + '_ {
        self.extensions.iter().map(|e| format!("*.{e}"))
    }
}

/// Why no file came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePickerError(String);

impl FilePickerError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl fmt::Display for FilePickerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FilePickerError {}

/// Lets the user pick one file.
pub trait FilePicker: Send + Sync {
    /// Shows the open dialog and waits for the answer. `Ok(None)` means the user closed the
    /// dialog without a choice. Blocks: call it off the UI thread.
    ///
    /// # Errors
    ///
    /// When the system has no dialog to show.
    fn pick_file(&self, request: &PickRequest) -> Result<Option<PathBuf>, FilePickerError>;

    /// Shows the save dialog, proposing the file name `name`, and waits for the answer: the
    /// path the user chose, which may name a file that exists (the dialog asked to replace
    /// it). `Ok(None)` means the user closed the dialog. Blocks: call it off the UI thread.
    ///
    /// # Errors
    ///
    /// When the system has no dialog to show.
    fn save_file(
        &self,
        request: &PickRequest,
        name: &str,
    ) -> Result<Option<PathBuf>, FilePickerError>;
}

/// The OS dialog.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemFilePicker;

#[cfg(target_os = "linux")]
impl FilePicker for SystemFilePicker {
    fn pick_file(&self, request: &PickRequest) -> Result<Option<PathBuf>, FilePickerError> {
        portal_dialog(request, None)
    }

    fn save_file(
        &self,
        request: &PickRequest,
        name: &str,
    ) -> Result<Option<PathBuf>, FilePickerError> {
        portal_dialog(request, Some(name.to_owned()))
    }
}

/// The portal's open dialog, or its save dialog proposing `save` as the name.
#[cfg(target_os = "linux")]
fn portal_dialog(
    request: &PickRequest,
    save: Option<String>,
) -> Result<Option<PathBuf>, FilePickerError> {
    use ashpd::desktop::file_chooser::{FileFilter, SelectedFiles};
    let request = request.clone();
    let answer = std::thread::Builder::new()
        .name("gacast-portal".into())
        .spawn(move || {
            futures_lite::future::block_on(async move {
                let filter = (!request.extensions.is_empty()).then(|| {
                    request
                        .globs()
                        .fold(FileFilter::new(&request.filter), |f, g| f.glob(&g))
                });
                let files = if let Some(name) = save {
                    let mut dialog = SelectedFiles::save_file()
                        .title(request.title.as_str())
                        .current_name(name.as_str())
                        .modal(true);
                    if let Some(filter) = filter {
                        dialog = dialog.filter(filter);
                    }
                    dialog.send().await?.response()?
                } else {
                    let mut dialog = SelectedFiles::open_file()
                        .title(request.title.as_str())
                        .modal(true);
                    if let Some(filter) = filter {
                        dialog = dialog.filter(filter);
                    }
                    dialog.send().await?.response()?
                };
                Ok::<_, ashpd::Error>(files.uris().first().map(|uri| uri.as_str().to_owned()))
            })
        })
        .map_err(|e| FilePickerError::new(e.to_string()))?
        .join()
        .map_err(|_| FilePickerError::new("file-dialog-thread-ended"))?;
    match answer {
        Ok(Some(uri)) => url::Url::parse(&uri)
            .ok()
            .and_then(|url| url.to_file_path().ok())
            .map(Some)
            .ok_or_else(|| FilePickerError::new(uri)),
        Ok(None) => Ok(None),
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => Ok(None),
        Err(e) => Err(FilePickerError::new(e.to_string())),
    }
}

#[cfg(target_os = "windows")]
impl FilePicker for SystemFilePicker {
    fn pick_file(&self, request: &PickRequest) -> Result<Option<PathBuf>, FilePickerError> {
        use windows::Win32::Foundation::ERROR_CANCELLED;
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        };
        use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
        use windows::Win32::UI::Shell::{
            FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
        };
        use windows::core::{HRESULT, HSTRING, PCWSTR};

        let request = request.clone();
        // The dialog needs a thread of its own that owns COM for the time it shows.
        std::thread::Builder::new()
            .name("gacast-file-dialog".into())
            .spawn(move || -> Result<Option<PathBuf>, FilePickerError> {
                let fail = |e: windows::core::Error| FilePickerError::new(e.message());
                // SAFETY: COM calls on a thread that initialized COM and releases it below.
                #[allow(unsafe_code)]
                unsafe {
                    let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    let initialized = init.is_ok();
                    let answer = (|| {
                        let dialog: IFileOpenDialog =
                            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                                .map_err(fail)?;
                        dialog
                            .SetTitle(&HSTRING::from(request.title.as_str()))
                            .map_err(fail)?;
                        let name = HSTRING::from(request.filter.as_str());
                        let pattern = HSTRING::from(if request.extensions.is_empty() {
                            "*.*".to_owned()
                        } else {
                            request.globs().collect::<Vec<_>>().join(";")
                        });
                        let types = [COMDLG_FILTERSPEC {
                            pszName: PCWSTR(name.as_ptr()),
                            pszSpec: PCWSTR(pattern.as_ptr()),
                        }];
                        dialog.SetFileTypes(&types).map_err(fail)?;
                        let options = dialog.GetOptions().map_err(fail)?;
                        dialog
                            .SetOptions(options | FOS_FORCEFILESYSTEM)
                            .map_err(fail)?;
                        if let Err(e) = dialog.Show(None) {
                            return if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                                Ok(None)
                            } else {
                                Err(fail(e))
                            };
                        }
                        let item = dialog.GetResult().map_err(fail)?;
                        let text = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(fail)?;
                        let path = text
                            .to_string()
                            .map_err(|e| FilePickerError::new(e.to_string()));
                        CoTaskMemFree(Some(text.0.cast()));
                        path.map(|p| Some(PathBuf::from(p)))
                    })();
                    if initialized {
                        CoUninitialize();
                    }
                    answer
                }
            })
            .map_err(|e| FilePickerError::new(e.to_string()))?
            .join()
            .map_err(|_| FilePickerError::new("file-dialog-thread-ended"))?
    }

    fn save_file(
        &self,
        request: &PickRequest,
        name: &str,
    ) -> Result<Option<PathBuf>, FilePickerError> {
        use windows::Win32::Foundation::ERROR_CANCELLED;
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        };
        use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
        use windows::Win32::UI::Shell::{
            FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FileSaveDialog, IFileSaveDialog,
            SIGDN_FILESYSPATH,
        };
        use windows::core::{HRESULT, HSTRING, PCWSTR};

        let request = request.clone();
        let name = name.to_owned();
        // The dialog needs a thread of its own that owns COM for the time it shows.
        std::thread::Builder::new()
            .name("gacast-file-dialog".into())
            .spawn(move || -> Result<Option<PathBuf>, FilePickerError> {
                let fail = |e: windows::core::Error| FilePickerError::new(e.message());
                // SAFETY: COM calls on a thread that initialized COM and releases it below.
                #[allow(unsafe_code)]
                unsafe {
                    let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    let initialized = init.is_ok();
                    let answer = (|| {
                        let dialog: IFileSaveDialog =
                            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)
                                .map_err(fail)?;
                        dialog
                            .SetTitle(&HSTRING::from(request.title.as_str()))
                            .map_err(fail)?;
                        dialog
                            .SetFileName(&HSTRING::from(name.as_str()))
                            .map_err(fail)?;
                        if let Some(first) = request.extensions.first() {
                            let label = HSTRING::from(request.filter.as_str());
                            let pattern =
                                HSTRING::from(request.globs().collect::<Vec<_>>().join(";"));
                            let types = [COMDLG_FILTERSPEC {
                                pszName: PCWSTR(label.as_ptr()),
                                pszSpec: PCWSTR(pattern.as_ptr()),
                            }];
                            dialog.SetFileTypes(&types).map_err(fail)?;
                            dialog
                                .SetDefaultExtension(&HSTRING::from(first.as_str()))
                                .map_err(fail)?;
                        }
                        let options = dialog.GetOptions().map_err(fail)?;
                        dialog
                            .SetOptions(options | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT)
                            .map_err(fail)?;
                        if let Err(e) = dialog.Show(None) {
                            return if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                                Ok(None)
                            } else {
                                Err(fail(e))
                            };
                        }
                        let item = dialog.GetResult().map_err(fail)?;
                        let text = item.GetDisplayName(SIGDN_FILESYSPATH).map_err(fail)?;
                        let path = text
                            .to_string()
                            .map_err(|e| FilePickerError::new(e.to_string()));
                        CoTaskMemFree(Some(text.0.cast()));
                        path.map(|p| Some(PathBuf::from(p)))
                    })();
                    if initialized {
                        CoUninitialize();
                    }
                    answer
                }
            })
            .map_err(|e| FilePickerError::new(e.to_string()))?
            .join()
            .map_err(|_| FilePickerError::new("file-dialog-thread-ended"))?
    }
}

#[cfg(target_os = "macos")]
impl FilePicker for SystemFilePicker {
    fn pick_file(&self, request: &PickRequest) -> Result<Option<PathBuf>, FilePickerError> {
        // Pass prompt and extensions out-of-band via argv so untrusted strings are never
        // interpolated into AppleScript source.
        let mut cmd = std::process::Command::new("/usr/bin/osascript");
        if request.extensions.is_empty() {
            cmd.args([
                "-e",
                "on run argv\nreturn POSIX path of (choose file with prompt (item 1 of argv))\nend run",
                "--",
                &request.title,
            ]);
        } else {
            cmd.args([
                "-e",
                "on run argv\nreturn POSIX path of (choose file with prompt (item 1 of argv) of type (items 2 thru -1 of argv))\nend run",
                "--",
                &request.title,
            ]);
            cmd.args(&request.extensions);
        }
        let out = cmd
            .output()
            .map_err(|e| FilePickerError::new(e.to_string()))?;
        if out.status.success() {
            let path = String::from_utf8_lossy(&out.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_owned();
            return Ok((!path.is_empty()).then(|| PathBuf::from(path)));
        }
        let err = String::from_utf8_lossy(&out.stderr);
        // -128 is "User canceled."
        if err.contains("-128") {
            Ok(None)
        } else {
            Err(FilePickerError::new(err.trim().to_owned()))
        }
    }

    fn save_file(
        &self,
        request: &PickRequest,
        name: &str,
    ) -> Result<Option<PathBuf>, FilePickerError> {
        let out = std::process::Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "on run argv\nreturn POSIX path of (choose file name with prompt (item 1 of argv) default name (item 2 of argv))\nend run",
                "--",
                &request.title,
                name,
            ])
            .output()
            .map_err(|e| FilePickerError::new(e.to_string()))?;
        if out.status.success() {
            let path = String::from_utf8_lossy(&out.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_owned();
            return Ok((!path.is_empty()).then(|| PathBuf::from(path)));
        }
        let err = String::from_utf8_lossy(&out.stderr);
        if err.contains("-128") {
            Ok(None)
        } else {
            Err(FilePickerError::new(err.trim().to_owned()))
        }
    }
}

/// The answer where the system has no dialog this crate can open.
#[cfg(any(
    test,
    not(any(target_os = "linux", target_os = "windows", target_os = "macos"))
))]
fn no_system_dialog() -> FilePickerError {
    FilePickerError::new("this system has no file dialog gacast can open")
}

/// Another system: there is no dialog to show, so every pick says so. The app builds and runs,
/// and the person hears why an import found no file.
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
impl FilePicker for SystemFilePicker {
    fn pick_file(&self, _request: &PickRequest) -> Result<Option<PathBuf>, FilePickerError> {
        Err(no_system_dialog())
    }

    fn save_file(
        &self,
        _request: &PickRequest,
        _name: &str,
    ) -> Result<Option<PathBuf>, FilePickerError> {
        Err(no_system_dialog())
    }
}

/// A picker that shows nothing and never picks. The default of an app that was not given a
/// dialog, so a test never reaches the desktop.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoFilePicker;

impl FilePicker for NoFilePicker {
    fn pick_file(&self, _request: &PickRequest) -> Result<Option<PathBuf>, FilePickerError> {
        Ok(None)
    }

    fn save_file(
        &self,
        _request: &PickRequest,
        _name: &str,
    ) -> Result<Option<PathBuf>, FilePickerError> {
        Ok(None)
    }
}

/// Test double: answers with a fixed path and remembers what it was asked. It never shows a
/// dialog. Its open and save dialogs give the same answer.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
pub struct FakeFilePicker {
    answer: std::sync::Mutex<Option<Result<Option<PathBuf>, FilePickerError>>>,
    asked: std::sync::Mutex<Vec<PickRequest>>,
    saved: std::sync::Mutex<Vec<String>>,
}

#[cfg(any(test, feature = "testing"))]
impl FakeFilePicker {
    /// A picker whose user picks `path`.
    pub fn picking(path: impl Into<PathBuf>) -> Self {
        let this = Self::default();
        this.set_answer(Ok(Some(path.into())));
        this
    }

    /// A picker whose user closes the dialog.
    pub fn cancelling() -> Self {
        let this = Self::default();
        this.set_answer(Ok(None));
        this
    }

    /// What the next dialogs answer.
    pub fn set_answer(&self, answer: Result<Option<PathBuf>, FilePickerError>) {
        *self.answer.lock().unwrap_or_else(|p| p.into_inner()) = Some(answer);
    }

    /// Every request so far.
    pub fn asked(&self) -> Vec<PickRequest> {
        self.asked.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The file names the save dialogs proposed so far. A save also counts in [`Self::asked`].
    pub fn saved(&self) -> Vec<String> {
        self.saved.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

#[cfg(any(test, feature = "testing"))]
impl FilePicker for FakeFilePicker {
    fn pick_file(&self, request: &PickRequest) -> Result<Option<PathBuf>, FilePickerError> {
        self.asked
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(request.clone());
        self.answer
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .unwrap_or(Ok(None))
    }

    fn save_file(
        &self,
        request: &PickRequest,
        name: &str,
    ) -> Result<Option<PathBuf>, FilePickerError> {
        self.saved
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(name.to_owned());
        self.pick_file(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> PickRequest {
        PickRequest {
            title: "Import layout".into(),
            filter: "Layouts".into(),
            extensions: vec!["json".into()],
        }
    }

    #[test]
    fn the_fake_answers_with_its_path_and_remembers_the_request() {
        let picker = FakeFilePicker::picking("/tmp/a.gacast-layout.json");
        assert_eq!(
            picker.pick_file(&request()).unwrap(),
            Some(PathBuf::from("/tmp/a.gacast-layout.json"))
        );
        assert_eq!(picker.asked(), vec![request()]);
    }

    #[test]
    fn several_extensions_become_one_glob_each() {
        let request = PickRequest {
            extensions: vec!["png".into(), "jpg".into()],
            ..request()
        };
        assert_eq!(request.globs().collect::<Vec<_>>(), ["*.png", "*.jpg"]);
    }

    #[test]
    fn a_system_without_a_dialog_says_so_and_does_not_pick() {
        let error = no_system_dialog();
        assert!(error.to_string().contains("no file dialog"));
    }

    #[test]
    fn the_fake_saves_where_it_picks_and_remembers_the_name() {
        let picker = FakeFilePicker::picking("/tmp/keys.txt");
        assert_eq!(
            picker.save_file(&request(), "gacast-keys.txt").unwrap(),
            Some(PathBuf::from("/tmp/keys.txt"))
        );
        assert_eq!(picker.saved(), vec!["gacast-keys.txt".to_owned()]);
        assert_eq!(picker.asked(), vec![request()]);
        assert_eq!(NoFilePicker.save_file(&request(), "x").unwrap(), None);
    }

    #[test]
    fn the_fake_can_cancel_and_fail() {
        let picker = FakeFilePicker::cancelling();
        assert_eq!(picker.pick_file(&request()).unwrap(), None);
        picker.set_answer(Err(FilePickerError::new("no dialog")));
        assert_eq!(
            picker.pick_file(&request()).unwrap_err().to_string(),
            "no dialog"
        );
    }
}
