#![allow(dead_code)]

use {
    gacast_core::{Capability, CapabilityGrant, ExtStatus, Panel, PanelItem, RoomId},
    gacast_ext::{ExtensionHost, HostEvent, Limits, Manifest, StartSpec},
    std::{
        path::{Path, PathBuf},
        time::{Duration, Instant},
    },
};

pub fn room(id: &str) -> RoomId {
    RoomId::new(id).unwrap()
}

pub fn manifest_text(id: &str, caps: &[&str]) -> String {
    let caps: Vec<String> = caps.iter().map(|c| format!("{c:?}")).collect();
    format!(
        "id = {id:?}\nname = \"Test\"\nversion = \"1.0.0\"\napi = 1\ncapabilities = [{}]\n",
        caps.join(", ")
    )
}

/// Writes an extension directory under `root` and returns it with its parsed manifest.
pub fn write_ext(root: &Path, id: &str, caps: &[&str], main: &str) -> (PathBuf, Manifest) {
    let dir = root.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let text = manifest_text(id, caps);
    std::fs::write(dir.join("extension.toml"), &text).unwrap();
    std::fs::write(dir.join("main.lua"), main).unwrap();
    (dir, Manifest::parse(&text).unwrap())
}

pub fn grant(capability: Capability, rooms: &[&str]) -> CapabilityGrant {
    CapabilityGrant {
        capability,
        granted: !rooms.is_empty() || !capability.room_scoped(),
        rooms: rooms.iter().map(|r| room(r)).collect(),
    }
}

/// A slice long enough that a slow disk cannot trip the watchdog in tests that are not about it.
pub fn roomy() -> Limits {
    Limits {
        slice: Duration::from_secs(10),
        grace: Duration::from_secs(10),
    }
}

pub fn spec(dir: &Path, manifest: &Manifest, grants: Vec<CapabilityGrant>) -> StartSpec {
    let mut s = StartSpec::new(manifest.clone(), dir.to_owned(), grants);
    s.limits = roomy();
    s
}

/// Collects events until `done` returns true for one, or fails after `timeout`.
pub fn collect_until(
    host: &mut ExtensionHost,
    timeout: Duration,
    mut done: impl FnMut(&HostEvent) -> bool,
) -> Vec<HostEvent> {
    let end = Instant::now() + timeout;
    let mut seen = Vec::new();
    while let Some(ev) = host.wait(end.saturating_duration_since(Instant::now())) {
        let stop = done(&ev);
        seen.push(ev);
        if stop {
            return seen;
        }
    }
    panic!("timed out after {timeout:?}, saw {seen:#?}");
}

/// The next status of `id`.
pub fn next_status(host: &mut ExtensionHost, id: &str) -> ExtStatus {
    let seen = collect_until(
        host,
        Duration::from_secs(10),
        |e| matches!(e, HostEvent::Status { id: i, .. } if i == id),
    );
    match seen.into_iter().next_back() {
        Some(HostEvent::Status { status, .. }) => status,
        other => panic!("no status: {other:?}"),
    }
}

/// The next panel `id` sets, as its text items.
pub fn next_panel(host: &mut ExtensionHost) -> Panel {
    let seen = collect_until(host, Duration::from_secs(10), |e| {
        matches!(e, HostEvent::Panel { panel: Some(_), .. })
    });
    match seen.into_iter().next_back() {
        Some(HostEvent::Panel { panel: Some(p), .. }) => p,
        other => panic!("no panel: {other:?}"),
    }
}

pub fn texts(panel: &Panel) -> Vec<String> {
    panel
        .items
        .iter()
        .filter_map(|i| match i {
            PanelItem::Text(t) => Some(t.clone()),
            PanelItem::Button { .. } => None,
        })
        .collect()
}

/// A script prelude that reports `lines` (a Lua table of strings) as the panel text.
pub const REPORT: &str = r#"
local function report(lines)
  local items = {}
  for i, l in ipairs(lines) do items[i] = { kind = "text", text = tostring(l) } end
  panel.set { title = "report", items = items }
end
"#;
