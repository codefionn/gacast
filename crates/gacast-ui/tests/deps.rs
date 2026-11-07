//! Layering (SOUL 3.9): the UI crate depends on core, schnellui and small pure
//! crates only. Never on matrix-sdk, tokio, the store or the platform crate.

#[test]
fn direct_dependencies_are_the_allowed_ones() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("manifest");
    let mut in_deps = false;
    let mut deps = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_deps = line == "[dependencies]";
        } else if in_deps && !line.is_empty() && !line.starts_with('#') {
            deps.push(line.split(['=', ' ']).next().unwrap_or_default().to_owned());
        }
    }
    deps.sort();
    assert_eq!(
        deps,
        [
            "clap",
            "gacast-core",
            "qrcode",
            "schnellui",
            "schnellui-icons-md",
            "serde",
            "serde_json",
            "strum",
            "toml",
            "zeroize"
        ]
    );
    for banned in [
        "matrix-sdk",
        "tokio",
        "gacast-store",
        "gacast-platform",
        "gacast-matrix",
    ] {
        assert!(
            !manifest.contains(banned),
            "{banned} must not appear in the manifest"
        );
    }
}
