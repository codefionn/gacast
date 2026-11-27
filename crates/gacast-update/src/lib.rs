//! Signed releases and self-updates for gacast.
//!
//! Releases are GitHub releases with the tag `v<version>`. Every platform has
//! a manifest asset and its signature next to the release's files:
//!
//! ```text
//! <source>/latest/download/manifest-windows-x86_64.json
//! <source>/latest/download/manifest-windows-x86_64.json.sig
//! <source>/download/v0.2.0/windows-x86_64-gacast.exe
//! ```
//!
//! A source is `https://github.com/<repo>/releases` or a mirror that copies
//! the same paths, `https://releases.codefionn.eu/gacast`. The app asks the
//! mirror first and GitHub when the mirror fails.
//!
//! The manifest names the version, the platform and every file with its size
//! and SHA3-256 hash. The signature covers the manifest bytes, so a file is
//! installed only when its hash matches a manifest the release key signed,
//! whichever source served it. A manifest counts only when its version is
//! newer than the running one, so an old signed manifest cannot roll the
//! app back.
//!
//! This crate does no IO on its own thread: the app runs [`Channel::check`]
//! and [`Channel::install`] on its runtime, never on the UI thread.

pub mod appimage;
pub mod authenticode;
pub mod keys;

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_256};

pub use keys::{SigningKey, VerifyingKey};

/// The mirror the app asks before GitHub. It copies the GitHub release paths
/// of `<repo>` under `<MIRROR>/<repo name>/`.
pub const MIRROR: &str = "https://releases.codefionn.eu";
/// The GitHub repository releases come from, unless `GACAST_RELEASE_REPO`
/// named another at build time.
pub const DEFAULT_REPO: &str = "codefionn/gacast";
/// Suffix of a manifest's signature asset.
pub const SIGNATURE_SUFFIX: &str = ".sig";

/// Signatures cover this prefix and the manifest bytes.
const DOMAIN: &[u8] = b"gacast update manifest v1\n";
/// Suffix of a download before it replaces the installed file.
const NEW_SUFFIX: &str = ".update-new";
/// Suffix of a replaced file. Windows cannot delete a running executable, so
/// it stays until the next start removes it.
const OLD_SUFFIX: &str = ".update-old";
const MAX_MANIFEST: usize = 64 * 1024;
const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;

/// The release key this build trusts: `GACAST_RELEASE_KEY` at build time. A
/// build without one, such as a local `cargo build`, never looks for
/// releases.
pub fn release_key() -> Option<VerifyingKey> {
    option_env!("GACAST_RELEASE_KEY").and_then(VerifyingKey::parse)
}

/// `owner/name` of the GitHub repository: `GACAST_RELEASE_REPO` at build
/// time, else [`DEFAULT_REPO`].
pub fn release_repo() -> &'static str {
    option_env!("GACAST_RELEASE_REPO")
        .filter(|repo| valid_repo(repo))
        .unwrap_or(DEFAULT_REPO)
}

fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let ok = |part: Option<&str>| {
        part.is_some_and(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

/// The sources of `repo`'s releases in the order the app asks them: the
/// mirror, then GitHub.
pub fn sources(repo: &str) -> Vec<String> {
    let name = repo.rsplit('/').next().unwrap_or(repo);
    vec![
        format!("{MIRROR}/{name}"),
        format!("https://github.com/{repo}/releases"),
    ]
}

/// The GitHub page of release `version`, for people who install it by hand.
pub fn release_page(repo: &str, version: &str) -> String {
    format!("https://github.com/{repo}/releases/tag/v{version}")
}

/// The release asset that holds `platform`'s manifest.
pub fn manifest_asset(platform: &str) -> String {
    format!("manifest-{platform}.json")
}

/// The release asset name of the installed file `name` of `platform`. The
/// assets of every platform share one release, so the platform prefixes
/// them.
pub fn file_asset(platform: &str, name: &str) -> String {
    format!("{platform}-{name}")
}

/// How this installation takes a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Replace the files next to the executable in this directory: the
    /// Windows installer's per-user directory.
    Replace(PathBuf),
    /// Replace this AppImage file.
    AppImage(PathBuf),
    /// Tell the user. A package manager, `cargo install` or a copy the user
    /// put somewhere owns the files.
    Notify,
}

impl Target {
    /// Whether the app installs releases itself.
    pub fn installs(&self) -> bool {
        !matches!(self, Target::Notify)
    }
}

/// How the running executable takes a release. `replaces_own_files` is true
/// where the release is a set of files next to the executable (Windows);
/// elsewhere only an AppImage updates itself. The app gets it from
/// `gacast-platform`.
pub fn target(replaces_own_files: bool) -> Target {
    let Ok(exe) = std::env::current_exe() else {
        return Target::Notify;
    };
    // Only trust `APPIMAGE` when the running executable actually lives inside `APPDIR`
    // (as set by the AppImage runtime). Otherwise a native binary launched from inside
    // another AppImage (e.g. a terminal or launcher) would inherit that AppImage's env
    // and overwrite an unrelated file.
    let appimage = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|_| {
        let Some(appdir) = std::env::var_os("APPDIR").map(PathBuf::from) else {
            return false;
        };
        let (Ok(exe_canon), Ok(dir_canon)) = (exe.canonicalize(), appdir.canonicalize()) else {
            return false;
        };
        exe_canon.starts_with(&dir_canon)
    });
    target_for(&exe, replaces_own_files, appimage, cargo_home().as_deref())
}

fn target_for(
    exe: &Path,
    replaces_own_files: bool,
    appimage: Option<PathBuf>,
    cargo_home: Option<&Path>,
) -> Target {
    if cargo_home.is_some_and(|home| installed_by_cargo_in(exe, home)) {
        return Target::Notify;
    }
    if replaces_own_files {
        return match exe.parent() {
            Some(dir) => Target::Replace(dir.to_owned()),
            None => Target::Notify,
        };
    }
    // The AppImage runtime sets APPIMAGE to the absolute path of the file it
    // mounted.
    match appimage {
        Some(path) if path.is_absolute() && path.is_file() => Target::AppImage(path),
        _ => Target::Notify,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{url}: {message}")]
    Http { url: String, message: String },
    #[error("the update manifest has no valid signature")]
    Signature,
    #[error("the update manifest is invalid: {0}")]
    Manifest(String),
    #[error("the update is for {found}, not {expected}")]
    Platform { expected: String, found: String },
    #[error("{0} does not match the signed manifest")]
    Mismatch(String),
    #[error("this installation does not update itself")]
    NotInstallable,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    pub platform: String,
    pub files: Vec<FileEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// The installed file's name, next to the running executable.
    pub name: String,
    /// The release asset to download it from.
    pub path: String,
    pub size: u64,
    /// Lowercase hex.
    pub sha3_256: String,
}

impl Manifest {
    /// Rejects versions that do not fit in a tag, names that leave the
    /// install directory and assets that leave the release.
    fn validate(&self) -> Result<(), Error> {
        let version_ok = !self.version.is_empty()
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'_'));
        if !version_ok {
            return Err(Error::Manifest(format!("bad version {:?}", self.version)));
        }
        if self.files.is_empty() {
            return Err(Error::Manifest("it lists no files".into()));
        }
        let plain = |s: &str| {
            !s.is_empty()
                && s != "."
                && s != ".."
                && !s.contains(['/', '\\', ':', '?', '#', '%', '\0'])
        };
        for file in &self.files {
            let hash_ok = file.sha3_256.len() == 64
                && file
                    .sha3_256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
            if !plain(&file.name) || !plain(&file.path) || !hash_ok || file.size > MAX_FILE {
                return Err(Error::Manifest(format!("bad entry {:?}", file.name)));
            }
        }
        Ok(())
    }
}

fn signed_message(manifest: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(DOMAIN.len() + manifest.len());
    message.extend_from_slice(DOMAIN);
    message.extend_from_slice(manifest);
    message
}

/// The signature file's text for `manifest`: one line of base64.
pub fn sign(key: &SigningKey, manifest: &[u8]) -> String {
    format!("{}\n", STANDARD.encode(key.sign(&signed_message(manifest))))
}

/// Checks `signature` (a [`sign`] text) over `manifest` and parses it.
pub fn verify(key: &VerifyingKey, manifest: &[u8], signature: &str) -> Result<Manifest, Error> {
    let signature = STANDARD
        .decode(signature.trim())
        .map_err(|_| Error::Signature)?;
    if !key.verify(&signed_message(manifest), &signature) {
        return Err(Error::Signature);
    }
    let manifest: Manifest =
        serde_json::from_slice(manifest).map_err(|e| Error::Manifest(e.to_string()))?;
    manifest.validate()?;
    Ok(manifest)
}

/// SHA3-256 of everything `reader` yields, as lowercase hex, and its length.
/// Copies it to `copy` on the way.
pub fn hash(mut reader: impl Read, mut copy: impl Write) -> io::Result<(String, u64)> {
    let mut hasher = Sha3_256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        hasher.update(&buffer[..read]);
        copy.write_all(&buffer[..read])?;
        size += read as u64;
    }
    Ok((hex(&hasher.finalize()), size))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The releases of one platform, from one or more sources.
pub struct Channel {
    sources: Vec<String>,
    platform: String,
    key: VerifyingKey,
    client: reqwest::Client,
}

impl Channel {
    /// `sources` are release URLs such as [`sources`] returns, asked in
    /// order. Requests follow the system's proxy variables.
    pub fn new(sources: &[String], platform: &str, key: VerifyingKey) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60 * 60))
            .user_agent(concat!("gacast/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| Error::Http {
                url: String::new(),
                message: e.to_string(),
            })?;
        Ok(Self {
            sources: sources
                .iter()
                .map(|source| source.trim_end_matches('/').to_owned())
                .collect(),
            platform: platform.to_owned(),
            key,
            client,
        })
    }

    async fn get(&self, url: &str) -> Result<reqwest::Response, Error> {
        let http = |e: reqwest::Error| Error::Http {
            url: url.to_owned(),
            message: e.to_string(),
        };
        self.client
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(http)
    }

    async fn get_small(&self, url: &str) -> Result<Vec<u8>, Error> {
        let mut response = self.get(url).await?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| Error::Http {
            url: url.to_owned(),
            message: e.to_string(),
        })? {
            if body.len() + chunk.len() > MAX_MANIFEST {
                return Err(Error::Manifest("it is too large".into()));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    /// The verified manifest of the newest release, from the first source
    /// that serves a valid one.
    pub async fn latest(&self) -> Result<Manifest, Error> {
        let mut last = Error::Manifest("no release source".into());
        for source in &self.sources {
            match self.latest_from(source).await {
                Ok(manifest) => return Ok(manifest),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    async fn latest_from(&self, source: &str) -> Result<Manifest, Error> {
        let url = format!(
            "{source}/latest/download/{}",
            manifest_asset(&self.platform)
        );
        let manifest = self.get_small(&url).await?;
        let signature = self.get_small(&format!("{url}{SIGNATURE_SUFFIX}")).await?;
        let signature = String::from_utf8(signature).map_err(|_| Error::Signature)?;
        let manifest = verify(&self.key, &manifest, &signature)?;
        if manifest.platform != self.platform {
            return Err(Error::Platform {
                expected: self.platform.clone(),
                found: manifest.platform,
            });
        }
        Ok(manifest)
    }

    /// The newest release when it is newer than `current`.
    pub async fn check(&self, current: &str) -> Result<Option<Manifest>, Error> {
        let manifest = self.latest().await?;
        Ok(newer(&manifest.version, current).then_some(manifest))
    }

    /// Installs `manifest` the way `target` takes releases. The running app
    /// keeps its old files until it restarts. A failed install leaves the
    /// installation as it was.
    pub async fn install(&self, manifest: &Manifest, target: &Target) -> Result<(), Error> {
        match target {
            Target::Replace(dir) => self.install_files(manifest, dir).await,
            Target::AppImage(path) => self.install_appimage(manifest, path).await,
            Target::Notify => Err(Error::NotInstallable),
        }
    }

    /// Downloads every file of `manifest` into `dir`, checks each against its
    /// hash, then replaces the installed files.
    async fn install_files(&self, manifest: &Manifest, dir: &Path) -> Result<(), Error> {
        let mut result = Ok(());
        for file in &manifest.files {
            let new = dir.join(format!("{}{NEW_SUFFIX}", file.name));
            result = self.download(manifest, file, &new).await;
            if result.is_err() {
                break;
            }
        }
        let result = result.and_then(|()| swap(manifest, dir));
        for file in &manifest.files {
            let _ = std::fs::remove_file(dir.join(format!("{}{NEW_SUFFIX}", file.name)));
        }
        result
    }

    /// Downloads the one file of an AppImage release next to `appimage`,
    /// checks its hash and renames it over `appimage`. The running AppImage
    /// keeps the old file open, so it runs on until it restarts.
    async fn install_appimage(&self, manifest: &Manifest, appimage: &Path) -> Result<(), Error> {
        let [file] = manifest.files.as_slice() else {
            return Err(Error::Manifest("an AppImage release has one file".into()));
        };
        if !file.name.ends_with(".AppImage") {
            return Err(Error::Manifest(format!("{:?} is no AppImage", file.name)));
        }
        let new = appimage_download(appimage)
            .ok_or_else(|| Error::Manifest("the AppImage has no directory".into()))?;
        let mut result = self.download(manifest, file, &new).await;
        if result.is_ok() {
            // The running AppImage's own permissions, so the new one runs too.
            result = std::fs::metadata(appimage)
                .and_then(|meta| std::fs::set_permissions(&new, meta.permissions()))
                .and_then(|()| std::fs::rename(&new, appimage))
                .map_err(Error::from);
        }
        if result.is_err() {
            let _ = std::fs::remove_file(&new);
        }
        result
    }

    /// Downloads `file` to `target`, from the first source whose copy
    /// matches the manifest.
    async fn download(
        &self,
        manifest: &Manifest,
        file: &FileEntry,
        target: &Path,
    ) -> Result<(), Error> {
        let mut last = Error::Manifest("no release source".into());
        for source in &self.sources {
            let url = format!("{source}/download/v{}/{}", manifest.version, file.path);
            match self.download_from(&url, file, target).await {
                Ok(()) => return Ok(()),
                // A full disk or a locked file fails on every source.
                Err(Error::Io(error)) => return Err(Error::Io(error)),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    async fn download_from(&self, url: &str, file: &FileEntry, target: &Path) -> Result<(), Error> {
        let mut response = self.get(url).await?;
        // Remove any stale download or pre-planted symlink, then create exclusively so we never
        // follow a symlink at the temporary download path.
        match std::fs::remove_file(target) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::Io(e)),
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut out = options.open(target)?;
        let mut hasher = Sha3_256::new();
        let mut size = 0u64;
        while let Some(chunk) = response.chunk().await.map_err(|e| Error::Http {
            url: url.to_owned(),
            message: e.to_string(),
        })? {
            size += chunk.len() as u64;
            if size > file.size {
                return Err(Error::Mismatch(file.name.clone()));
            }
            hasher.update(&chunk);
            out.write_all(&chunk)?;
        }
        out.sync_all()?;
        if size != file.size || hex(&hasher.finalize()) != file.sha3_256 {
            return Err(Error::Mismatch(file.name.clone()));
        }
        Ok(())
    }
}

/// The hidden file an AppImage update downloads to, next to the AppImage.
fn appimage_download(appimage: &Path) -> Option<PathBuf> {
    let (dir, name) = (appimage.parent()?, appimage.file_name()?);
    let mut hidden = std::ffi::OsString::from(".");
    hidden.push(name);
    hidden.push(NEW_SUFFIX);
    Some(dir.join(hidden))
}

/// Moves each installed file aside and the downloaded one into its place.
/// Puts everything back when one rename fails.
fn swap(manifest: &Manifest, dir: &Path) -> Result<(), Error> {
    let mut done: Vec<(&FileEntry, bool)> = Vec::new();
    let mut result = Ok(());
    for file in &manifest.files {
        let installed = dir.join(&file.name);
        let old = dir.join(format!("{}{OLD_SUFFIX}", file.name));
        let new = dir.join(format!("{}{NEW_SUFFIX}", file.name));
        match std::fs::remove_file(&old) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                result = Err(error);
                break;
            }
        }
        let existed = installed.exists();
        if existed && let Err(error) = std::fs::rename(&installed, &old) {
            result = Err(error);
            break;
        }
        if let Err(error) = std::fs::rename(&new, &installed) {
            if existed {
                let _ = std::fs::rename(&old, &installed);
            }
            result = Err(error);
            break;
        }
        done.push((file, existed));
    }
    if result.is_err() {
        for (file, existed) in done.into_iter().rev() {
            let installed = dir.join(&file.name);
            let _ = std::fs::remove_file(&installed);
            if existed {
                let _ = std::fs::rename(dir.join(format!("{}{OLD_SUFFIX}", file.name)), installed);
            }
        }
    }
    result.map_err(Error::from)
}

/// Removes what an earlier update left: the files a Windows update replaced,
/// which stay locked while the old version runs, and unfinished downloads.
/// Call it at start, off the UI thread.
pub fn remove_leftovers(target: &Target) {
    match target {
        Target::Replace(dir) => {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.ends_with(OLD_SUFFIX) || name.ends_with(NEW_SUFFIX) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        Target::AppImage(path) => {
            if let Some(new) = appimage_download(path) {
                let _ = std::fs::remove_file(new);
            }
        }
        Target::Notify => {}
    }
}

/// `$CARGO_HOME`, else `.cargo` in the home directory.
fn cargo_home() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("CARGO_HOME").filter(|home| !home.is_empty()) {
        return Some(home.into());
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(PathBuf::from(home).join(".cargo"))
}

/// Whether `exe` sits in cargo's `bin` directory and cargo's install record
/// lists it. Cargo owns such an installation.
fn installed_by_cargo_in(exe: &Path, cargo_home: &Path) -> bool {
    let canonical = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name()) else {
        return false;
    };
    if canonical(dir) != canonical(&cargo_home.join("bin")) {
        return false;
    }
    // Both records quote the binary names, `.exe` included on Windows.
    let quoted = format!("\"{}\"", name.to_string_lossy());
    [".crates2.json", ".crates.toml"].iter().any(|record| {
        std::fs::read_to_string(cargo_home.join(record)).is_ok_and(|text| text.contains(&quoted))
    })
}

/// Whether version `latest` is newer than `current`. Compares the dotted
/// numbers after an optional `v`; a pre-release suffix counts as older than
/// the release.
pub fn newer(latest: &str, current: &str) -> bool {
    fn parts(version: &str) -> (Vec<u64>, bool) {
        let version = version.trim().trim_start_matches('v');
        let (core, pre) = match version.find(['-', '+']) {
            Some(at) => (&version[..at], version[at..].starts_with('-')),
            None => (version, false),
        };
        let numbers = core
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect();
        (numbers, pre)
    }
    let (latest, latest_pre) = parts(latest);
    let (current, current_pre) = parts(current);
    let len = latest.len().max(current.len());
    for i in 0..len {
        let (a, b) = (
            latest.get(i).copied().unwrap_or(0),
            current.get(i).copied().unwrap_or(0),
        );
        if a != b {
            return a > b;
        }
    }
    current_pre && !latest_pre
}

#[cfg(test)]
mod tests;
