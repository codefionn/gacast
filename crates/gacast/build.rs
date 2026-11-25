//! Puts the app's metadata into the binary: on Windows the icon, the version information
//! Explorer and the Store read, and the application manifest; on macOS the Info.plist. Other
//! targets take theirs from packaging/ (the .desktop file, the AppStream metainfo).

use std::{env, fs, path::Path};

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let packaging = Path::new(&manifest_dir).join("../../packaging");
    let out_dir = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let version = env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION");
    println!("cargo:rerun-if-changed=build.rs");
    match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => windows(&packaging, Path::new(&out_dir), &version),
        Ok("macos") => macos(&packaging, Path::new(&out_dir), &version),
        _ => {}
    }
}

/// A string literal for a resource script: quotes doubled, backslashes escaped.
fn rc_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\"\""))
}

fn windows(packaging: &Path, out_dir: &Path, version: &str) {
    let icon = packaging.join("windows/gacast.ico");
    let manifest = packaging.join("windows/gacast.exe.manifest");
    for path in [&icon, &manifest] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    // VERSIONINFO takes four 16-bit numbers. A pre-release suffix only shows in the strings.
    let part = |name: &str| {
        env::var(name)
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(0)
    };
    let numbers = format!(
        "{},{},{},0",
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH")
    );
    let version = rc_string(version);
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON {icon}
1 24 {manifest}
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEFLAGSMASK 0x3F
FILEFLAGS 0x0
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Fionn Langhans"
      VALUE "FileDescription", "gacast"
      VALUE "FileVersion", {version}
      VALUE "InternalName", "gacast"
      VALUE "LegalCopyright", "Copyright (c) 2026 Fionn Langhans"
      VALUE "OriginalFilename", "gacast.exe"
      VALUE "ProductName", "gacast"
      VALUE "ProductVersion", {version}
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = rc_string(&icon.display().to_string()),
        manifest = rc_string(&manifest.display().to_string()),
    );
    let script = out_dir.join("gacast.rc");
    fs::write(&script, rc).expect("write gacast.rc");
    // Required: a release without its icon and manifest must not build quietly.
    if let Err(e) =
        embed_resource::compile_for(&script, ["gacast"], embed_resource::NONE).manifest_required()
    {
        panic!("{e}");
    }
}

fn macos(packaging: &Path, out_dir: &Path, version: &str) {
    let template = packaging.join("macos/Info.plist");
    println!("cargo:rerun-if-changed={}", template.display());
    let plist = fs::read_to_string(&template)
        .expect("read packaging/macos/Info.plist")
        .replace("@VERSION@", version);
    let path = out_dir.join("Info.plist");
    fs::write(&path, plist).expect("write Info.plist");
    println!(
        "cargo:rustc-link-arg-bin=gacast=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        path.display()
    );
}
