//! The license inventory behind the Licenses card of profile settings. The file
//! `licenses/libraries.toml` names every library gacast links and the license its crate
//! declares. This test computes the same list from `cargo metadata` and fails when the two
//! part ways. After a dependency change, regenerate the file:
//!
//!     GACAST_UPDATE_LICENSES=1 cargo test -p gacast-ui --test licenses
//!
//! It also pins the three parts that are not a library (gacast, Rust and the denoise model)
//! to the documents that state their licenses.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use gacast_ui::licenses::{self, Library};

/// The generated inventory.
fn inventory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("licenses/libraries.toml")
}

/// `cargo metadata` for the workspace: the dependency graph every gacast binary is built
/// from. Locked, so the test never changes what it checks. It runs offline first. The graph
/// spans every OS, and a build only downloads the crates of its own, so on a fresh checkout
/// (a Windows one lacks the Linux-only crates) it runs again with the network, still locked.
fn metadata() -> serde_json::Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let run_with = |offline: bool| {
        let mut command = Command::new(&cargo);
        command.args(["metadata", "--format-version", "1", "--locked"]);
        if offline {
            command.arg("--offline");
        }
        command
            .arg("--manifest-path")
            .arg(&manifest)
            .output()
            .expect("cargo metadata runs")
    };
    let mut run = run_with(true);
    if !run.status.success() && String::from_utf8_lossy(&run.stderr).contains("--offline") {
        run = run_with(false);
    }
    assert!(
        run.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    serde_json::from_slice(&run.stdout).expect("cargo metadata prints JSON")
}

/// Every library the `gacast` binary links: reachable from it through the normal and build
/// dependencies, minus the workspace's own crates. The workspace crates are gacast itself,
/// which the card shows as one row.
fn linked_libraries() -> Vec<Library> {
    let meta = metadata();
    let packages = meta["packages"].as_array().expect("a package list");
    let by_id: HashMap<&str, &serde_json::Value> = packages
        .iter()
        .map(|p| (p["id"].as_str().expect("a package id"), p))
        .collect();
    let nodes: HashMap<&str, &serde_json::Value> = meta["resolve"]["nodes"]
        .as_array()
        .expect("a resolve list")
        .iter()
        .map(|n| (n["id"].as_str().expect("a node id"), n))
        .collect();
    let members: HashSet<&str> = meta["workspace_members"]
        .as_array()
        .expect("a member list")
        .iter()
        .filter_map(|id| id.as_str())
        .collect();
    let roots: Vec<&str> = packages
        .iter()
        .filter(|p| p["name"] == "gacast" && p["source"].is_null())
        .map(|p| p["id"].as_str().expect("a package id"))
        .collect();
    assert_eq!(roots.len(), 1, "one gacast binary, found {roots:?}");

    // Walk the graph from the binary, over the edges that end up in it or build it.
    let mut seen: HashSet<&str> = HashSet::new();
    let mut stack = roots;
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        for dep in nodes[id]["deps"].as_array().expect("a dep list") {
            let kinds = dep["dep_kinds"].as_array().expect("a dep kind list");
            let links = kinds
                .iter()
                .any(|k| matches!(k["kind"].as_str(), None | Some("normal") | Some("build")));
            if links {
                stack.push(dep["pkg"].as_str().expect("a dep id"));
            }
        }
    }

    let mut libraries: Vec<Library> = seen
        .iter()
        .filter(|id| !members.contains(*id))
        .map(|id| {
            let package = by_id[id];
            let name = package["name"].as_str().expect("a package name").to_owned();
            let license = package["license"]
                .as_str()
                .unwrap_or_else(|| panic!("{} {id} declares no license", package["version"]));
            Library {
                name,
                version: package["version"].as_str().expect("a version").to_owned(),
                license: license.to_owned(),
            }
        })
        .collect();
    libraries.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.version.cmp(&b.version)));
    libraries
}

/// The inventory file, with `libraries` sorted by name.
fn render(libraries: &[Library]) -> String {
    let mut out = String::from(
        "# Every library gacast links, with the license its crate declares. Generated from\n\
         # `cargo metadata` and checked into the repository, so what a build ships is\n\
         # reviewable. Regenerate after a dependency change:\n\
         #\n\
         #     GACAST_UPDATE_LICENSES=1 cargo test -p gacast-ui --test licenses\n\
         #\n\
         # tests/licenses.rs fails when this file is out of date. Do not edit by hand.\n",
    );
    out.push_str("libraries = [\n");
    for library in libraries {
        let field = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
        out.push_str(&format!(
            "  {{ name = \"{}\", version = \"{}\", license = \"{}\" }},\n",
            field(&library.name),
            field(&library.version),
            field(&library.license)
        ));
    }
    out.push_str("]\n");
    out
}

#[test]
fn the_inventory_lists_every_library_the_build_uses() {
    let expected = linked_libraries();
    assert!(!expected.is_empty(), "no libraries were found");
    if std::env::var_os("GACAST_UPDATE_LICENSES").is_some() {
        std::fs::write(inventory(), render(&expected)).expect("the inventory is written");
    }
    let source = std::fs::read_to_string(inventory()).expect("the inventory is there");
    assert_eq!(
        licenses::parse(&source),
        expected,
        "licenses/libraries.toml is out of date. Regenerate it:\n\
         \x20   GACAST_UPDATE_LICENSES=1 cargo test -p gacast-ui --test licenses"
    );
}

/// The parts that are no library carry the license of the document that states it.
#[test]
fn the_fixed_parts_match_their_documents() {
    let manifest =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml"))
            .expect("the workspace manifest");
    assert!(
        manifest.contains(&format!("license = \"{}\"", licenses::APP_LICENSE)),
        "the app license differs from the workspace manifest"
    );
    let model_dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../gacast-denoise/models/gtcrn"
    );
    let source = std::fs::read_to_string(format!("{model_dir}/SOURCE.md")).expect("SOURCE.md");
    assert!(
        source.contains(&format!("License: {}", licenses::MODEL_LICENSE)),
        "the model license differs from SOURCE.md"
    );
    assert!(
        Path::new(&format!("{model_dir}/LICENSE")).exists(),
        "the model ships its license"
    );
}
