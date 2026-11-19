//! Install, scan, remove and the source reader. Links come from gacast-platform, so these run on
//! every OS.

use {
    gacast_ext::{INSTALL_ID, InstallError, install, remove, sandbox::Sources, scan},
    gacast_platform::symlink,
    std::{fs, path::Path},
};

const MANIFEST: &str = "id = \"org.example.ping\"\nname = \"Ping\"\nversion = \"1.0.0\"\napi = 1\n";

fn source(dir: &Path) {
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(dir.join("extension.toml"), MANIFEST).unwrap();
    fs::write(dir.join("main.lua"), "-- ping").unwrap();
    fs::write(dir.join("lib/util.lua"), "return {}").unwrap();
}

/// Whether this process may make links. Windows allows them only with Developer Mode or the
/// symlink privilege; without either, the link tests say so and pass. CI runners have the
/// privilege, and there a refusal still fails the test.
fn links_allowed(dir: &Path) -> bool {
    let probe = dir.join("link-probe");
    match symlink(dir, &probe) {
        Ok(()) => {
            let _ = fs::remove_dir(&probe).or_else(|_| fs::remove_file(&probe));
            true
        }
        // ERROR_PRIVILEGE_NOT_HELD
        Err(e)
            if cfg!(windows)
                && e.raw_os_error() == Some(1314)
                && std::env::var_os("CI").is_none() =>
        {
            eprintln!("skipped: no symlink privilege (turn on Developer Mode to run this test)");
            false
        }
        Err(e) => panic!("cannot make a link: {e}"),
    }
}

fn leftovers(root: &Path) -> Vec<String> {
    fs::read_dir(root)
        .map(|d| {
            d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn install_copies_the_directory_and_scan_finds_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, root) = (tmp.path().join("src"), tmp.path().join("extensions"));
    source(&src);
    let m = install(&src, &root).unwrap();
    assert_eq!(m.id, "org.example.ping");
    let dest = root.join("org.example.ping");
    assert_eq!(
        fs::read_to_string(dest.join("main.lua")).unwrap(),
        "-- ping"
    );
    assert!(dest.join("lib/util.lua").is_file());
    assert_eq!(leftovers(&root), ["org.example.ping"]);

    let found = scan(&root).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "org.example.ping");
    assert_eq!(found[0].manifest.as_ref().unwrap(), &m);

    // A second install of the same id is refused and changes nothing.
    assert!(matches!(
        install(&src, &root),
        Err(InstallError::AlreadyInstalled(id)) if id == "org.example.ping"
    ));

    remove(&root, "org.example.ping").unwrap();
    assert!(scan(&root).unwrap().is_empty());
    remove(&root, "org.example.ping").unwrap();
}

#[test]
fn a_symlink_anywhere_refuses_the_extension() {
    let tmp = tempfile::tempdir().unwrap();
    if !links_allowed(tmp.path()) {
        return;
    }
    let outside = tmp.path().join("secret.txt");
    fs::write(&outside, "secret").unwrap();
    let root = tmp.path().join("extensions");

    // A link to a file.
    let src = tmp.path().join("a");
    source(&src);
    symlink(&outside, src.join("link.lua")).unwrap();
    assert!(matches!(
        install(&src, &root),
        Err(InstallError::Symlink(_))
    ));

    // A link to a directory, nested.
    let src = tmp.path().join("b");
    source(&src);
    symlink(tmp.path(), src.join("lib/up")).unwrap();
    assert!(matches!(
        install(&src, &root),
        Err(InstallError::Symlink(_))
    ));

    // A dangling link.
    let src = tmp.path().join("c");
    source(&src);
    symlink(tmp.path().join("nowhere"), src.join("dangling.lua")).unwrap();
    assert!(matches!(
        install(&src, &root),
        Err(InstallError::Symlink(_))
    ));

    // The folder itself is a link.
    let real = tmp.path().join("d");
    source(&real);
    let link = tmp.path().join("d-link");
    symlink(&real, &link).unwrap();
    assert!(matches!(
        install(&link, &root),
        Err(InstallError::Symlink(_))
    ));

    // The manifest is a link.
    let src = tmp.path().join("e");
    source(&src);
    fs::remove_file(src.join("extension.toml")).unwrap();
    let real_manifest = tmp.path().join("real.toml");
    fs::write(&real_manifest, MANIFEST).unwrap();
    symlink(&real_manifest, src.join("extension.toml")).unwrap();
    assert!(matches!(
        install(&src, &root),
        Err(InstallError::Symlink(_))
    ));

    assert!(leftovers(&root).is_empty(), "{:?}", leftovers(&root));
}

#[test]
fn more_than_one_mebibyte_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let (src, root) = (tmp.path().join("src"), tmp.path().join("extensions"));
    source(&src);
    fs::write(src.join("big.bin"), vec![0_u8; 1024 * 1024]).unwrap();
    assert!(matches!(install(&src, &root), Err(InstallError::TooLarge)));
    // Exactly at the limit with the rest is still too large; shrink it and it fits.
    fs::write(src.join("big.bin"), vec![0_u8; 1024 * 1024 - 1024]).unwrap();
    assert!(install(&src, &root).is_ok());
    assert_eq!(leftovers(&root), ["org.example.ping"]);
}

#[test]
fn broken_sources_are_refused_with_a_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("extensions");
    let src = tmp.path().join("src");

    assert!(matches!(
        install(&tmp.path().join("missing"), &root),
        Err(InstallError::Io(_))
    ));
    fs::create_dir_all(&src).unwrap();
    assert!(matches!(
        install(&src, &root),
        Err(InstallError::NoManifest)
    ));
    assert!(matches!(
        install(&src.join("nope"), &root),
        Err(InstallError::Io(_))
    ));

    let file = tmp.path().join("file.txt");
    fs::write(&file, "x").unwrap();
    assert!(matches!(
        install(&file, &root),
        Err(InstallError::NotADirectory(_))
    ));

    fs::write(src.join("extension.toml"), "id = 'x'").unwrap();
    assert!(matches!(
        install(&src, &root),
        Err(InstallError::Manifest(_))
    ));

    fs::write(src.join("extension.toml"), MANIFEST).unwrap();
    assert!(matches!(install(&src, &root), Err(InstallError::NoEntry(e)) if e == "main.lua"));
    assert!(leftovers(&root).is_empty());
}

#[test]
fn scan_reports_invalid_extensions_with_the_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    // Wrong id for the folder.
    fs::create_dir_all(root.join("org.other.name")).unwrap();
    fs::write(root.join("org.other.name/extension.toml"), MANIFEST).unwrap();
    fs::write(root.join("org.other.name/main.lua"), "").unwrap();
    // No manifest.
    fs::create_dir_all(root.join("org.empty.dir")).unwrap();
    // A staging directory and a plain file are not extensions.
    fs::create_dir_all(root.join(".installing-x-1")).unwrap();
    fs::write(root.join("stray.txt"), "").unwrap();

    let found = scan(root).unwrap();
    let ids: Vec<_> = found.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["org.empty.dir", "org.other.name"]);
    assert!(
        found[0]
            .manifest
            .as_ref()
            .unwrap_err()
            .is("ext.invalid.unreadable")
    );
    assert!(
        found[1]
            .manifest
            .as_ref()
            .unwrap_err()
            .is("ext.invalid.id_mismatch")
    );
}

#[test]
fn remove_refuses_ids_that_leave_the_install_root() {
    let tmp = tempfile::tempdir().unwrap();
    let victim = tmp.path().join("victim");
    fs::create_dir_all(&victim).unwrap();
    let root = tmp.path().join("extensions");
    fs::create_dir_all(&root).unwrap();
    assert!(remove(&root, "../victim").is_err());
    assert!(victim.exists());
}

#[test]
fn the_source_reader_stays_inside_the_extension_directory() {
    let tmp = tempfile::tempdir().unwrap();
    if !links_allowed(tmp.path()) {
        return;
    }
    let dir = tmp.path().join("ext");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("main.lua"), "return 1").unwrap();
    fs::write(dir.join("sub/a.lua"), "return 2").unwrap();
    fs::write(tmp.path().join("outside.lua"), "return 3").unwrap();
    fs::write(dir.join("notes.txt"), "text").unwrap();
    // Links an installer would have refused, planted afterwards.
    symlink(tmp.path().join("outside.lua"), dir.join("escape.lua")).unwrap();
    symlink(tmp.path(), dir.join("up")).unwrap();

    let s = Sources::new(&dir).unwrap();
    assert_eq!(s.read(Some(b"main.lua")).unwrap(), b"return 1");
    assert_eq!(s.read(Some(b"./sub/a.lua")).unwrap(), b"return 2");
    for bad in [
        &b"../outside.lua"[..],
        b"sub/../../outside.lua",
        b"/etc/passwd.lua",
        b"escape.lua",
        b"up/outside.lua",
        b"notes.txt",
        b"main",
        b"",
    ] {
        let e = s.read(Some(bad)).unwrap_err();
        assert!(
            matches!(
                e.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::NotFound
            ),
            "{:?}: {e}",
            String::from_utf8_lossy(bad)
        );
    }
    assert!(s.read(None).is_err(), "stdin");
    assert!(s.module(b"../x").is_err());
    assert!(s.module(b"a b").is_err());
    assert_eq!(s.module(b"nothing").unwrap(), None);
    assert_eq!(s.module(b"main").unwrap().unwrap().0, b"return 1");
}

#[test]
fn install_never_copies_an_install_id() {
    // A copy of an installed folder must not bring the old install's token, or other
    // accounts' grants for the old install would apply to the new code.
    let tmp = tempfile::tempdir().unwrap();
    let (src, root) = (tmp.path().join("src"), tmp.path().join("extensions"));
    source(&src);
    fs::write(src.join(INSTALL_ID), "a".repeat(64)).unwrap();
    install(&src, &root).unwrap();
    let dest = root.join("org.example.ping");
    assert!(dest.join("main.lua").is_file());
    assert!(!dest.join(INSTALL_ID).exists());
}
