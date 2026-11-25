//! Copying an extension into `<data dir>/extensions/<id>/`, and listing what is installed.

use {
    crate::manifest::{MANIFEST_FILE, Manifest, check_id},
    gacast_core::Message,
    std::{
        fs,
        io::{self, Read},
        path::{Path, PathBuf},
    },
    thiserror::Error,
};

/// The most an extension directory may hold, in bytes of file content.
pub const MAX_TOTAL_BYTES: u64 = 1024 * 1024;
const MAX_DEPTH: usize = 16;
/// Maximum number of files and directories an extension folder may contain.
const MAX_ENTRIES: usize = 256;

/// File in an install dir that names this install, so per-account grants follow the install
/// and not the id. It is not a .lua file, so extensions never read it. [`install`] never copies
/// one from the source, so a re-added copy of an installed folder starts with no grants.
pub const INSTALL_ID: &str = ".install-id";

#[derive(Debug, Error)]
pub enum InstallError {
    #[error("{0} is not a directory")]
    NotADirectory(PathBuf),
    #[error("{0} is a symbolic link, which extensions may not contain")]
    Symlink(PathBuf),
    #[error("{0} is not a regular file or directory")]
    NotRegular(PathBuf),
    #[error("the extension is larger than 1 MiB")]
    TooLarge,
    #[error("the extension nests directories deeper than {MAX_DEPTH} levels")]
    TooDeep,
    #[error("there is no {MANIFEST_FILE} in the folder")]
    NoManifest,
    #[error("invalid manifest: {}", .0.describe())]
    Manifest(Message),
    #[error("the entry file {0} is missing")]
    NoEntry(String),
    #[error("an extension with the id {0} is already installed")]
    AlreadyInstalled(String),
    #[error("{0}")]
    Io(#[from] io::Error),
}

/// Copies the directory `src` into `root/<id>` and returns its manifest.
///
/// Only regular files and directories are copied. A symbolic link anywhere, a special file,
/// or more than 1 MiB of content refuses the whole extension and leaves nothing behind.
/// Blocking: run it off the UI thread.
pub fn install(src: &Path, root: &Path) -> Result<Manifest, InstallError> {
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        return Err(InstallError::Symlink(src.to_owned()));
    }
    if !meta.is_dir() {
        return Err(InstallError::NotADirectory(src.to_owned()));
    }
    let mut files = Vec::new();
    let mut total = 0;
    let mut entries = 0;
    walk(src, Path::new(""), 0, &mut files, &mut total, &mut entries)?;

    let manifest_path = Path::new(MANIFEST_FILE);
    if !files.iter().any(|(rel, _)| rel == manifest_path) {
        return Err(InstallError::NoManifest);
    }
    let manifest_full = src.join(MANIFEST_FILE);
    let manifest_meta = fs::symlink_metadata(&manifest_full)?;
    if manifest_meta.file_type().is_symlink() {
        return Err(InstallError::Symlink(manifest_full));
    }
    if !manifest_meta.file_type().is_file() {
        return Err(InstallError::NotRegular(manifest_full));
    }
    let mut manifest_bytes = Vec::new();
    let manifest_file = fs::File::open(&manifest_full)?;
    if !manifest_file.metadata()?.is_file() {
        return Err(InstallError::NotRegular(manifest_full));
    }
    manifest_file
        .take(MAX_TOTAL_BYTES + 1)
        .read_to_end(&mut manifest_bytes)?;
    if manifest_bytes.len() as u64 > MAX_TOTAL_BYTES {
        return Err(InstallError::TooLarge);
    }
    let text = String::from_utf8(manifest_bytes)
        .map_err(|e| InstallError::Manifest(Message::with_error("ext.invalid.not_text", e)))?;
    let manifest = Manifest::parse(&text).map_err(InstallError::Manifest)?;
    if !files
        .iter()
        .any(|(rel, _)| rel == Path::new(&manifest.entry))
    {
        return Err(InstallError::NoEntry(manifest.entry));
    }

    fs::create_dir_all(root)?;
    let dest = root.join(&manifest.id);
    if fs::symlink_metadata(&dest).is_ok() {
        return Err(InstallError::AlreadyInstalled(manifest.id));
    }
    let staging = root.join(format!(
        ".installing-{}-{}",
        manifest.id,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&staging);
    let copied = copy_all(src, &staging, &files);
    if let Err(e) = copied.and_then(|()| fs::rename(&staging, &dest).map_err(Into::into)) {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    Ok(manifest)
}

fn walk(
    base: &Path,
    rel: &Path,
    depth: usize,
    files: &mut Vec<(PathBuf, u64)>,
    total: &mut u64,
    entries: &mut usize,
) -> Result<(), InstallError> {
    if depth > MAX_DEPTH {
        return Err(InstallError::TooDeep);
    }
    for entry in fs::read_dir(base.join(rel))? {
        let entry = entry?;
        if depth == 0 && entry.file_name() == INSTALL_ID {
            continue;
        }
        *entries += 1;
        if *entries > MAX_ENTRIES {
            return Err(InstallError::TooLarge);
        }
        let rel = rel.join(entry.file_name());
        let full = base.join(&rel);
        let meta = fs::symlink_metadata(&full)?;
        let kind = meta.file_type();
        if kind.is_symlink() {
            return Err(InstallError::Symlink(full));
        } else if kind.is_dir() {
            walk(base, &rel, depth + 1, files, total, entries)?;
        } else if kind.is_file() {
            *total = total.saturating_add(meta.len());
            if *total > MAX_TOTAL_BYTES {
                return Err(InstallError::TooLarge);
            }
            files.push((rel, meta.len()));
        } else {
            return Err(InstallError::NotRegular(full));
        }
    }
    Ok(())
}

fn copy_all(src: &Path, dest: &Path, files: &[(PathBuf, u64)]) -> Result<(), InstallError> {
    fs::create_dir_all(dest)?;
    let mut total = 0;
    for (rel, _) in files {
        let from = src.join(rel);
        let meta = fs::symlink_metadata(&from)?;
        if meta.file_type().is_symlink() {
            return Err(InstallError::Symlink(from));
        }
        if !meta.file_type().is_file() {
            return Err(InstallError::NotRegular(from));
        }
        let file = fs::File::open(&from)?;
        if !file.metadata()?.is_file() {
            return Err(InstallError::NotRegular(from));
        }
        let to = dest.join(rel);
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir)?;
        }
        // Read at most what is left of the budget plus one byte, so a file that grew after the
        // scan cannot slip past the limit.
        let mut data = Vec::new();
        file.take(MAX_TOTAL_BYTES - total + 1)
            .read_to_end(&mut data)?;
        total += data.len() as u64;
        if total > MAX_TOTAL_BYTES {
            return Err(InstallError::TooLarge);
        }
        fs::write(to, data)?;
    }
    Ok(())
}

/// One directory under the install root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The directory name, which is the id of a valid extension.
    pub id: String,
    pub dir: PathBuf,
    /// The manifest, or why the extension is invalid.
    pub manifest: Result<Manifest, Message>,
}

/// Lists the extensions under `root`, sorted by directory name. A missing root is empty.
pub fn scan(root: &Path) -> io::Result<Vec<Installed>> {
    let entries = match fs::read_dir(root) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        // Staging directories of an interrupted install start with a dot.
        if id.starts_with('.') || !entry.file_type()?.is_dir() {
            continue;
        }
        let dir = entry.path();
        let manifest = load(&dir, &id);
        out.push(Installed { id, dir, manifest });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

fn load(dir: &Path, id: &str) -> Result<Manifest, Message> {
    let text = fs::read_to_string(dir.join(MANIFEST_FILE))
        .map_err(|e| Message::with_error("ext.invalid.unreadable", e))?;
    let manifest = Manifest::parse(&text)?;
    if manifest.id != id {
        return Err(Message::new("ext.invalid.id_mismatch")
            .with("id", manifest.id.as_str())
            .with("folder", id));
    }
    if !dir.join(&manifest.entry).is_file() {
        return Err(
            Message::new("ext.invalid.entry_missing").with("entry", manifest.entry.as_str())
        );
    }
    Ok(manifest)
}

/// Deletes `root/<id>`. A missing directory is fine.
pub fn remove(root: &Path, id: &str) -> io::Result<()> {
    check_id(id).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.describe()))?;
    match fs::remove_dir_all(root.join(id)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}
