//! File system helpers that differ per OS.

use std::{fs::File, io, path::Path};

/// Creates a directory (and any missing parents) readable only by the current user on Unix
/// (mode 0700).
///
/// # Errors
///
/// If the OS refuses to create the directory.
pub fn create_private_dir(path: impl AsRef<Path>) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// Creates a new, empty file at `path` that only the user may read and write.
///
/// Unix sets mode 0600 when the file is made, so it is never readable by others, not even
/// for a moment. Windows has no mode bits: the file takes the permissions of its folder, and
/// a folder in the user's profile is the user's alone.
///
/// # Errors
///
/// If a file is there already or the OS refuses.
pub fn create_private(path: impl AsRef<Path>) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Creates a symbolic link at `link` that points to `target`. Windows has separate file and
/// directory links; a missing target gets a file link.
///
/// # Errors
///
/// Whatever the OS call returns. Windows refuses without Developer Mode or the privilege.
#[cfg(any(test, feature = "testing"))]
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    let (target, link) = (target.as_ref(), link.as_ref());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::create_private;

    #[test]
    fn a_private_file_is_new_and_the_users_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.json");
        create_private(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // It never writes over a file that is there.
        let err = create_private(&path).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
    }
}
