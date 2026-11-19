//! What gacast's releases look like on this platform, for the updater in `gacast-update`.

/// The platform name of this build's release assets (`manifest-<platform>.json`). `None` where
/// gacast publishes no release, which turns update checks off.
pub const RELEASE_PLATFORM: Option<&str> =
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("windows-x86_64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux-x86_64")
    } else {
        None
    };

/// Whether a release replaces the files next to the executable. True on Windows, where the
/// per-user installer puts them in a directory the user owns. On Linux only an AppImage updates
/// itself; a package manager owns every other copy.
pub const RELEASE_REPLACES_OWN_FILES: bool = cfg!(target_os = "windows");
