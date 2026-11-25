//! Sandbox, capability tables, handlers, watchdog, storage and the send limit, through the real
//! host and real VM threads. No homeserver is needed.

mod common;

use {
    common::*,
    gacast_core::{Capability, ExtStatus, Message},
    gacast_ext::{
        ExtensionHost, ExtensionStorage, HostEvent, IncomingCall, IncomingMessage, Limits,
        StartSpec,
    },
    gacast_store::{ExtensionDb, Key},
    std::time::{Duration, Instant},
};

fn message(room_id: &str, body: &str) -> IncomingMessage {
    IncomingMessage {
        room: room(room_id),
        sender: gacast_core::UserId::new("@bob:x").unwrap(),
        sender_name: Some("bob".to_owned()),
        body: body.to_owned(),
        event_id: gacast_core::EventId::new("$e1").unwrap(),
        ts: 1234,
    }
}

/// Runs `lua` as an extension with `panel` granted plus `extra`, and returns what it reported.
fn report_of(lua: &str, extra: &[(&str, Vec<gacast_core::CapabilityGrant>)]) -> Vec<String> {
    let root = tempfile::tempdir().unwrap();
    let mut caps = vec!["panel"];
    let mut grants = vec![grant(Capability::Panel, &[])];
    for (cap, g) in extra {
        caps.push(cap);
        grants.extend(g.clone());
    }
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.sandbox",
        &caps,
        &format!("{REPORT}\n{lua}"),
    );
    // A file that claims to be a binary chunk, for the sandbox test.
    std::fs::write(dir.join("bin.lua"), b"\x1bOXIMOND\0\0\0\0").unwrap();
    let mut host = ExtensionHost::new();
    host.start(spec(&dir, &manifest, grants)).unwrap();
    let events = collect_until(&mut host, Duration::from_secs(10), |e| match e {
        HostEvent::Panel { panel: Some(p), .. } => p.title == "report",
        HostEvent::Status { status, .. } => matches!(status, ExtStatus::Stopped(_)),
        _ => false,
    });
    match events.last() {
        Some(HostEvent::Panel { panel: Some(p), .. }) => texts(p),
        other => panic!("extension did not report: {events:#?} {other:?}"),
    }
}

#[test]
fn the_sandbox_has_no_host_access() {
    let out = report_of(
        r#"
        local function ok(f, ...) local r = table.pack(pcall(f, ...)); return r[1] and r[2] ~= nil end
        local lines = {}
        local function add(name, v) lines[#lines + 1] = name .. "=" .. tostring(v) end
        add("io", io)
        add("os", os)
        add("debug", debug)
        add("ffi", ffi)
        add("jit", jit)
        add("print", print)
        add("loadlib", package.loadlib)
        add("cpath", package.cpath)
        add("require_outside", ok(require, "../x"))
        add("require_abs", ok(require, "/etc/passwd"))
        add("loadfile_dotdot", ok(loadfile, "../x.lua"))
        add("loadfile_abs", ok(loadfile, "/etc/passwd.lua"))
        add("loadfile_not_lua", ok(loadfile, "extension.toml"))
        add("dofile_stdin", ok(pcall, dofile))
        add("dump", string.dump)
        local bin = string.char(27) .. "OXIMOND"
        add("load_binary", ok(load, bin))
        add("load_binary_mode_b", ok(load, bin, "x", "b"))
        add("load_text", ok(load, "return 1"))
        add("load_env", load("return x", "e", "t", { x = 7 })())
        add("loadfile_binary", ok(loadfile, "bin.lua"))
        add("require_binary", ok(require, "bin"))
        add("gacast_api", gacast.api)
        add("gacast_id", gacast.extension_id)
        report(lines)
        "#,
        &[],
    );
    let want = [
        "io=nil",
        "os=nil",
        "debug=nil",
        "ffi=nil",
        "jit=nil",
        "print=nil",
        "loadlib=nil",
        "cpath=",
        "require_outside=false",
        "require_abs=false",
        "loadfile_dotdot=false",
        "loadfile_abs=false",
        "loadfile_not_lua=false",
        "gacast_api=1",
        "gacast_id=org.test.sandbox",
        "dump=nil",
        "load_binary=false",
        "load_binary_mode_b=false",
        "load_text=true",
        "load_env=7",
        "loadfile_binary=false",
        "require_binary=false",
    ];
    for w in want {
        assert!(out.iter().any(|l| l == w), "missing {w:?} in {out:#?}");
    }
}

#[test]
fn require_reads_modules_from_the_extension_directory() {
    // The helper module the test above requires.
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.modules",
        &["panel"],
        &format!(
            "{REPORT}\nreport {{ require('helper').value, require('pkg.inner').name, require('pkg').name }}"
        ),
    );
    std::fs::write(dir.join("helper.lua"), "return { value = 42 }").unwrap();
    std::fs::create_dir(dir.join("pkg")).unwrap();
    std::fs::write(dir.join("pkg/inner.lua"), "return { name = 'inner' }").unwrap();
    std::fs::write(dir.join("pkg/init.lua"), "return { name = 'init' }").unwrap();
    let mut host = ExtensionHost::new();
    host.start(spec(&dir, &manifest, vec![grant(Capability::Panel, &[])]))
        .unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["42", "inner", "init"]);
}

#[test]
fn ungranted_tables_are_nil_and_granted_ones_exist() {
    let none = report_of(
        "report { tostring(messages), tostring(storage), tostring(panel ~= nil) }",
        &[],
    );
    assert_eq!(none, ["nil", "nil", "true"], "only the panel is granted");

    let all = report_of(
        "report { type(messages), type(messages.send), type(messages.rooms) }",
        &[
            (
                "messages.read",
                vec![grant(Capability::MessagesRead, &["!a:x"])],
            ),
            (
                "messages.send",
                vec![grant(Capability::MessagesSend, &["!a:x"])],
            ),
        ],
    );
    assert_eq!(all, ["table", "function", "function"]);

    // With only read granted, the table has no `send` at all.
    let read_only = report_of(
        "report { type(messages), type(messages.send), type(messages.rooms) }",
        &[(
            "messages.read",
            vec![grant(Capability::MessagesRead, &["!a:x"])],
        )],
    );
    assert_eq!(read_only, ["table", "nil", "function"]);

    // With only send granted, there is no `rooms` listing.
    let send_only = report_of(
        "report { type(messages), type(messages.send), type(messages.rooms) }",
        &[(
            "messages.send",
            vec![grant(Capability::MessagesSend, &["!a:x"])],
        )],
    );
    assert_eq!(send_only, ["table", "function", "nil"]);
}

#[test]
fn handlers_survive_garbage_collection() {
    let root = tempfile::tempdir().unwrap();
    let main = format!(
        "{REPORT}\ngacast.on('message', function(m) report {{ 'got', m.body }} end)\nfor i = 1, 2000 do local t = {{ i, tostring(i) }} end\ncollectgarbage('collect')\nreport {{ 'loaded' }}"
    );
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.gc",
        &["messages.read", "panel"],
        &main,
    );
    let mut host = ExtensionHost::new();
    host.start(spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::MessagesRead, &["!a:x"]),
            grant(Capability::Panel, &[]),
        ],
    ))
    .unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["loaded"]);
    assert_eq!(host.deliver_message(&message("!a:x", "hello")), 1);
    assert_eq!(texts(&next_panel(&mut host)), ["got", "hello"]);
}

#[test]
fn stopping_a_vm_that_catches_the_interrupt_does_not_hang() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.catcher",
        &["messages.read"],
        "gacast.on('message', function() while true do pcall(function() while true do end end) end end)",
    );
    let mut host = ExtensionHost::new();
    host.start(StartSpec::new(
        manifest,
        dir,
        vec![grant(Capability::MessagesRead, &["!a:x"])],
    ))
    .unwrap();
    assert_eq!(
        next_status(&mut host, "org.test.catcher"),
        ExtStatus::Running
    );
    assert_eq!(host.deliver_message(&message("!a:x", "hi")), 1);
    std::thread::sleep(Duration::from_millis(50));
    let before = Instant::now();
    host.stop("org.test.catcher");
    assert!(
        before.elapsed() < Duration::from_secs(1),
        "{:?}",
        before.elapsed()
    );
}

#[test]
fn only_the_requested_and_granted_capabilities_exist() {
    // Granted but not in the manifest: still absent.
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.unasked",
        &["panel"],
        &format!("{REPORT}\nreport {{ tostring(messages) }}"),
    );
    let mut host = ExtensionHost::new();
    host.start(spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::Panel, &[]),
            grant(Capability::MessagesRead, &["!a:x"]),
        ],
    ))
    .unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["nil"]);
}

#[test]
fn registering_a_handler_without_the_capability_is_a_lua_error() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.nogrant",
        &["messages.read"],
        "gacast.on('message', function() end)",
    );
    let mut host = ExtensionHost::new();
    // Requested but not granted.
    host.start(spec(&dir, &manifest, vec![])).unwrap();
    let events = collect_until(&mut host, Duration::from_secs(10), |e| {
        matches!(e, HostEvent::Status { .. })
    });
    let Some(HostEvent::Status {
        status: ExtStatus::Stopped(why),
        ..
    }) = events.last()
    else {
        panic!("{events:#?}")
    };
    assert!(
        why.describe().contains("messages.read"),
        "{}",
        why.describe()
    );
    assert!(
        events.iter().any(|e| matches!(
            e,
            HostEvent::Error { error: Some(m), .. } if m.contains("messages.read")
        )),
        "the error is also the last error: {events:#?}"
    );

    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.nopanel",
        &[],
        "gacast.on('panel_button', function() end)",
    );
    host.start(spec(&dir, &manifest, vec![])).unwrap();
    let ExtStatus::Stopped(why) = next_status(&mut host, "org.test.nopanel") else {
        panic!()
    };
    assert!(why.describe().contains("panel"), "{}", why.describe());

    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.nosuch",
        &[],
        "gacast.on('nope', function() end)",
    );
    host.start(spec(&dir, &manifest, vec![])).unwrap();
    let ExtStatus::Stopped(why) = next_status(&mut host, "org.test.nosuch") else {
        panic!()
    };
    assert!(
        why.describe().contains("unknown event"),
        "{}",
        why.describe()
    );
}

#[test]
fn messages_reach_only_extensions_granted_that_room() {
    let root = tempfile::tempdir().unwrap();
    let main = format!(
        "{REPORT}\ngacast.on('message', function(m) report {{ m.room, m.sender, m.sender_name, m.body, m.event_id, m.ts }} end)\nreport {{ 'loaded', messages.rooms()[1].id, messages.rooms()[1].name }}"
    );
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.reader",
        &["messages.read", "panel"],
        &main,
    );
    let mut host = ExtensionHost::new();
    let mut s = spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::MessagesRead, &["!a:x"]),
            grant(Capability::Panel, &[]),
        ],
    );
    s.room_names = vec![(room("!a:x"), "Room A".to_owned())];
    host.start(s).unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["loaded", "!a:x", "Room A"]);

    assert_eq!(host.deliver_message(&message("!b:x", "secret")), 0);
    assert_eq!(host.deliver_message(&message("!a:x", "!ping")), 1);
    assert_eq!(
        texts(&next_panel(&mut host)),
        ["!a:x", "@bob:x", "bob", "!ping", "$e1", "1234"]
    );
}

#[test]
fn a_load_time_busy_loop_is_stopped_within_a_second() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(root.path(), "org.test.spin", &[], "while true do end");
    let mut host = ExtensionHost::new();
    let started = Instant::now();
    host.start(StartSpec::new(manifest, dir, vec![])).unwrap();
    let status = next_status(&mut host, "org.test.spin");
    assert_eq!(status, ExtStatus::Stopped(Message::new("ext.reason.slice")));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    assert!(!host.is_running("org.test.spin"));
}

#[test]
fn a_handler_busy_loop_is_stopped_within_a_second() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.spinner",
        &["messages.read"],
        "gacast.on('message', function() while true do end end)",
    );
    let mut host = ExtensionHost::new();
    host.start(StartSpec::new(
        manifest,
        dir,
        vec![grant(Capability::MessagesRead, &["!a:x"])],
    ))
    .unwrap();
    assert_eq!(
        next_status(&mut host, "org.test.spinner"),
        ExtStatus::Running
    );
    let started = Instant::now();
    assert_eq!(host.deliver_message(&message("!a:x", "hi")), 1);
    let status = next_status(&mut host, "org.test.spinner");
    assert_eq!(status, ExtStatus::Stopped(Message::new("ext.reason.slice")));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    // A stopped extension takes no more events.
    assert_eq!(host.deliver_message(&message("!a:x", "again")), 0);
}

#[test]
fn a_script_that_catches_the_interrupt_is_still_stopped() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.stubborn",
        &[],
        "while true do pcall(function() while true do end end) end",
    );
    let mut host = ExtensionHost::new();
    let started = Instant::now();
    host.start(StartSpec::new(manifest, dir, vec![])).unwrap();
    let status = next_status(&mut host, "org.test.stubborn");
    assert_eq!(status, ExtStatus::Stopped(Message::new("ext.reason.slice")));
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
    // Stopping the host does not wait for the abandoned thread.
    let before = Instant::now();
    host.stop("org.test.stubborn");
    assert!(before.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_stopped_extension_starts_again() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(root.path(), "org.test.again", &[], "while true do end");
    let mut host = ExtensionHost::new();
    host.start(StartSpec::new(manifest.clone(), dir.clone(), vec![]))
        .unwrap();
    assert!(matches!(
        next_status(&mut host, "org.test.again"),
        ExtStatus::Stopped(_)
    ));
    std::fs::write(dir.join("main.lua"), "-- fixed").unwrap();
    host.start(StartSpec::new(manifest, dir, vec![])).unwrap();
    assert_eq!(next_status(&mut host, "org.test.again"), ExtStatus::Running);
    assert!(host.is_running("org.test.again"));
}

#[test]
fn three_handler_errors_in_a_minute_stop_the_extension() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.errors",
        &["messages.read"],
        "gacast.on('message', function() error('boom') end)",
    );
    let mut host = ExtensionHost::new();
    host.start(spec(
        &dir,
        &manifest,
        vec![grant(Capability::MessagesRead, &["!a:x"])],
    ))
    .unwrap();
    assert_eq!(
        next_status(&mut host, "org.test.errors"),
        ExtStatus::Running
    );
    for n in 1..=3 {
        assert_eq!(
            host.deliver_message(&message("!a:x", "x")),
            1,
            "message {n}"
        );
        let events = collect_until(&mut host, Duration::from_secs(10), |e| {
            matches!(e, HostEvent::Error { error: Some(_), .. })
        });
        let Some(HostEvent::Error {
            error: Some(text), ..
        }) = events.last()
        else {
            panic!()
        };
        assert!(text.contains("boom"), "{text}");
        if n < 3 {
            assert!(
                host.is_running("org.test.errors"),
                "still running after {n}"
            );
        }
    }
    let ExtStatus::Stopped(why) = next_status(&mut host, "org.test.errors") else {
        panic!("not stopped")
    };
    assert!(why.is("ext.stop.errors"), "{}", why.describe());
}

#[test]
fn storage_enforces_its_limits() {
    let root = tempfile::tempdir().unwrap();
    let acc = root.path().join("acc");
    let key = Key::from_bytes([3; 32]);
    let main = format!(
        r#"{REPORT}
        local function bad(f, ...) return not (pcall(f, ...)) end
        local lines = {{}}
        local function add(n, v) lines[#lines + 1] = n .. "=" .. tostring(v) end
        add("empty_key", bad(storage.set, "", "v"))
        add("long_key", bad(storage.set, string.rep("k", 257), "v"))
        add("max_key", not bad(storage.set, string.rep("k", 256), "v"))
        add("big_value", bad(storage.set, "big", string.rep("v", 64 * 1024 + 1)))
        add("max_value", not bad(storage.set, "max", string.rep("v", 64 * 1024)))
        add("number_value", bad(storage.set, "n", 1))
        add("nil_value", bad(storage.set, "n", nil))
        add("missing", tostring(storage.get("nope")))
        local stored = 0
        for i = 1, 40 do
          if pcall(storage.set, "fill" .. i, string.rep("f", 60 * 1024)) then stored = stored + 1 end
        end
        add("fill_stored", stored)
        add("fill_stopped_before_40", stored < 40)
        storage.remove("fill1")
        add("space_after_remove", pcall(storage.set, "again", string.rep("a", 60 * 1024)))
        local n = 0
        for _ in ipairs(storage.keys()) do n = n + 1 end
        add("keys", n)
        report(lines)
        "#
    );
    let (dir, manifest) = write_ext(root.path(), "org.test.store", &["panel", "storage"], &main);
    let mut host = ExtensionHost::new();
    let (acc2, key2) = (acc.clone(), Key::from_bytes([3; 32]));
    let mut s = spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::Panel, &[]),
            grant(Capability::Storage, &[]),
        ],
    );
    s.storage = Some(Box::new(move || {
        let db = ExtensionDb::open(&acc2, "org.test.store", &key2).map_err(|e| e.to_string())?;
        Ok(Box::new(db) as Box<dyn ExtensionStorage>)
    }));
    host.start(s).unwrap();
    let out = texts(&next_panel(&mut host));
    for w in [
        "empty_key=true",
        "long_key=true",
        "max_key=true",
        "big_value=true",
        "max_value=true",
        "number_value=true",
        "nil_value=true",
        "missing=nil",
        "fill_stopped_before_40=true",
        "space_after_remove=true",
    ] {
        assert!(out.iter().any(|l| l == w), "missing {w:?} in {out:#?}");
    }
    // 1 MiB minus the 64 KiB value and the 256-byte key already stored: 15 fills of 60 KiB fit.
    let stored: usize = out
        .iter()
        .find_map(|l| l.strip_prefix("fill_stored="))
        .unwrap()
        .parse()
        .unwrap();
    assert!((14..=16).contains(&stored), "{stored}");
    // Data survives a restart; the file is in the account's ext directory.
    host.stop("org.test.store");
    let mut db = ExtensionDb::open(&acc, "org.test.store", &key).unwrap();
    assert!(db.get("max").unwrap().is_some());
    drop(db);
    assert!(acc.join("ext/org.test.store.db").is_file());
}

#[test]
fn extensions_cannot_see_each_others_storage() {
    let root = tempfile::tempdir().unwrap();
    let acc = root.path().join("acc");
    let setup = |id: &str, main: &str| {
        let (dir, manifest) = write_ext(
            root.path(),
            id,
            &["panel", "storage"],
            &format!("{REPORT}\n{main}"),
        );
        let mut s = spec(
            &dir,
            &manifest,
            vec![
                grant(Capability::Panel, &[]),
                grant(Capability::Storage, &[]),
            ],
        );
        let (acc, id) = (acc.clone(), id.to_owned());
        s.storage = Some(Box::new(move || {
            let db = ExtensionDb::open(&acc, &id, &Key::from_bytes([3; 32]))
                .map_err(|e| e.to_string())?;
            Ok(Box::new(db) as Box<dyn ExtensionStorage>)
        }));
        s
    };
    let mut host = ExtensionHost::new();
    host.start(setup(
        "org.test.a",
        "storage.set('shared-name', 'from a'); report { storage.get('shared-name') }",
    ))
    .unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["from a"]);
    host.start(setup(
        "org.test.b",
        "local n = 0 for _ in ipairs(storage.keys()) do n = n + 1 end report { tostring(storage.get('shared-name')), n }",
    ))
    .unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["nil", "0"]);
    assert!(acc.join("ext/org.test.a.db").is_file());
    assert!(acc.join("ext/org.test.b.db").is_file());
    // And a restart of a still has its own value.
    host.start(setup("org.test.a", "report { storage.get('shared-name') }"))
        .unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["from a"]);
}

#[test]
fn storage_that_cannot_open_stops_the_extension() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(root.path(), "org.test.nostore", &["storage"], "");
    let mut host = ExtensionHost::new();
    let mut s = spec(&dir, &manifest, vec![grant(Capability::Storage, &[])]);
    s.storage = Some(Box::new(|| Err("disk gone".to_owned())));
    host.start(s).unwrap();
    let ExtStatus::Stopped(why) = next_status(&mut host, "org.test.nostore") else {
        panic!()
    };
    assert!(why.describe().contains("disk gone"), "{}", why.describe());
}

#[test]
fn sending_is_limited_to_granted_rooms_size_and_ten_per_minute() {
    let root = tempfile::tempdir().unwrap();
    let main = format!(
        r#"{REPORT}
        local lines = {{}}
        local function add(n, v) lines[#lines + 1] = n .. "=" .. tostring(v) end
        add("other_room", pcall(messages.send, "!z:x", "hi"))
        add("empty", pcall(messages.send, "!a:x", ""))
        add("too_long", pcall(messages.send, "!a:x", string.rep("x", 4097)))
        add("max_size", pcall(messages.send, "!a:x", string.rep("x", 4096)))
        local ok = 1
        for i = 1, 14 do
          if pcall(messages.send, "!a:x", "m" .. i) then ok = ok + 1 end
        end
        add("sent", ok)
        local _, err = pcall(messages.send, "!a:x", "late")
        add("limit_error", err)
        report(lines)
        "#
    );
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.sender",
        &["messages.send", "panel"],
        &main,
    );
    let mut host = ExtensionHost::new();
    host.start(spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::MessagesSend, &["!a:x"]),
            grant(Capability::Panel, &[]),
        ],
    ))
    .unwrap();
    let events = collect_until(&mut host, Duration::from_secs(10), |e| {
        matches!(e, HostEvent::Panel { panel: Some(_), .. })
    });
    let sends = events
        .iter()
        .filter(|e| matches!(e, HostEvent::Send { room: r, .. } if *r == room("!a:x")))
        .count();
    assert_eq!(sends, 10, "{events:#?}");
    let Some(HostEvent::Panel { panel: Some(p), .. }) = events.last() else {
        panic!()
    };
    let out = texts(p);
    for w in [
        "other_room=false",
        "empty=false",
        "too_long=false",
        "max_size=true",
        "sent=10",
    ] {
        assert!(out.iter().any(|l| l == w), "missing {w:?} in {out:#?}");
    }
    let limit = out.iter().find(|l| l.starts_with("limit_error=")).unwrap();
    assert!(limit.contains("rate limit"), "{limit}");
}

#[test]
fn a_panel_is_limited_to_fifty_items_and_plain_text() {
    let out = report_of(
        r#"
        local items = {}
        for i = 1, 51 do items[i] = { kind = "text", text = "x" } end
        local lines = {}
        local function add(n, v) lines[#lines + 1] = n .. "=" .. tostring(v) end
        add("fifty_one", pcall(panel.set, { title = "t", items = items }))
        items[51] = nil
        add("fifty", pcall(panel.set, { title = "t", items = items }))
        add("big_text", pcall(panel.set, { title = "t", items = { { kind = "text", text = string.rep("x", 2049) } } }))
        add("bad_kind", pcall(panel.set, { title = "t", items = { { kind = "html", text = "<b>" } } }))
        add("button_without_id", pcall(panel.set, { title = "t", items = { { kind = "button", label = "l" } } }))
        report(lines)
        "#,
        &[],
    );
    assert_eq!(
        out,
        [
            "fifty_one=false",
            "fifty=true",
            "big_text=false",
            "bad_kind=false",
            "button_without_id=false"
        ]
    );
}

#[test]
fn panel_buttons_reach_the_handler() {
    let root = tempfile::tempdir().unwrap();
    let main = format!(
        r#"{REPORT}
        local n = 0
        local function show()
          panel.set {{ title = "Counter", items = {{
            {{ kind = "text", text = tostring(n) }},
            {{ kind = "button", id = "add", label = "Add one" }},
          }} }}
        end
        gacast.on("panel_button", function(id) if id == "add" then n = n + 1 end show() end)
        show()
        "#
    );
    let (dir, manifest) = write_ext(root.path(), "org.test.counter", &["panel"], &main);
    let mut host = ExtensionHost::new();
    host.start(spec(&dir, &manifest, vec![grant(Capability::Panel, &[])]))
        .unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["0"]);
    assert!(host.panel_button("org.test.counter", "add"));
    assert!(host.panel_button("org.test.counter", "add"));
    assert_eq!(texts(&next_panel(&mut host)), ["1"]);
    assert_eq!(texts(&next_panel(&mut host)), ["2"]);
    assert!(!host.panel_button("org.test.missing", "add"));
}

#[test]
fn a_panel_table_is_absent_without_the_grant() {
    let root = tempfile::tempdir().unwrap();
    // `panel` is not requested, so the table does not exist and the script errors at load.
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.nopanel2",
        &[],
        "panel.set { title = 'x', items = {} }",
    );
    let mut host = ExtensionHost::new();
    host.start(spec(&dir, &manifest, vec![grant(Capability::Panel, &[])]))
        .unwrap();
    let ExtStatus::Stopped(why) = next_status(&mut host, "org.test.nopanel2") else {
        panic!()
    };
    assert!(why.describe().contains("nil"), "{}", why.describe());
}

#[test]
fn a_replaced_instance_reports_nothing_more() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(root.path(), "org.test.swap", &[], "");
    let mut host = ExtensionHost::new();
    host.start(spec(&dir, &manifest, vec![])).unwrap();
    host.start(spec(&dir, &manifest, vec![])).unwrap();
    // Only the second instance's start shows: one Running.
    std::thread::sleep(Duration::from_millis(300));
    let running = host
        .drain()
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                HostEvent::Status {
                    status: ExtStatus::Running,
                    ..
                }
            )
        })
        .count();
    assert_eq!(running, 1);
}

#[test]
fn limits_default_to_a_100_ms_slice() {
    assert_eq!(Limits::default().slice, Duration::from_millis(100));
}

#[test]
fn room_names_can_change_while_the_extension_runs() {
    let root = tempfile::tempdir().unwrap();
    let main = "gacast.on('panel_button', function() \
        panel.set { title = 'Rooms', items = { { kind = 'text', text = messages.rooms()[1].name } } } \
        end)";
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.names",
        &["messages.read", "panel"],
        main,
    );
    let mut host = ExtensionHost::new();
    let mut s = spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::MessagesRead, &["!a:x"]),
            grant(Capability::Panel, &[]),
        ],
    );
    s.room_names = vec![(room("!a:x"), "Before".to_owned())];
    host.start(s).unwrap();
    assert_eq!(next_status(&mut host, "org.test.names"), ExtStatus::Running);

    assert!(host.panel_button("org.test.names", "go"));
    assert_eq!(texts(&next_panel(&mut host)), ["Before"]);

    // The list holds a room the extension may not read: it never sees it.
    host.set_room_names(&[
        (room("!a:x"), "After".to_owned()),
        (room("!b:x"), "Secret".to_owned()),
    ]);
    assert!(host.panel_button("org.test.names", "go"));
    assert_eq!(texts(&next_panel(&mut host)), ["After"]);
}

fn call(room_id: &str, users: &[&str]) -> IncomingCall {
    IncomingCall {
        room: room(room_id),
        members: users
            .iter()
            .map(|u| gacast_core::CallMember {
                user: gacast_core::UserId::new(*u).unwrap(),
                device: "D1".to_owned(),
                display_name: Some("Bea".to_owned()),
            })
            .collect(),
    }
}

#[test]
fn the_calls_table_is_absent_without_calls_read() {
    let out = report_of("report { tostring(calls) }", &[]);
    assert_eq!(out, ["nil"]);

    // Messages alone do not bring the table either.
    let out = report_of(
        "report { tostring(calls) }",
        &[(
            "messages.read",
            vec![grant(Capability::MessagesRead, &["!a:x"])],
        )],
    );
    assert_eq!(out, ["nil"]);

    let out = report_of(
        "report { type(calls), type(calls.active) }",
        &[("calls.read", vec![grant(Capability::CallsRead, &["!a:x"])])],
    );
    assert_eq!(out, ["table", "function"]);
}

#[test]
fn a_call_handler_needs_calls_read() {
    let root = tempfile::tempdir().unwrap();
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.nocalls",
        &["panel"],
        "gacast.on('call', function() end)",
    );
    let mut host = ExtensionHost::new();
    host.start(spec(&dir, &manifest, vec![grant(Capability::Panel, &[])]))
        .unwrap();
    let ExtStatus::Stopped(why) = next_status(&mut host, "org.test.nocalls") else {
        panic!()
    };
    assert!(why.describe().contains("calls.read"), "{}", why.describe());
}

#[test]
fn calls_reach_only_extensions_granted_that_room() {
    let root = tempfile::tempdir().unwrap();
    let main = format!(
        "{REPORT}\ngacast.on('call', function(c) local m = c.members[1]; report {{ c.room, #c.members, m and m.user or 'none', m and m.name or '', #calls.active(c.room) }} end)\nreport {{ 'loaded', #calls.active('!a:x') }}"
    );
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.callwatch",
        &["calls.read", "panel"],
        &main,
    );
    let mut host = ExtensionHost::new();
    host.start(spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::CallsRead, &["!a:x"]),
            grant(Capability::Panel, &[]),
        ],
    ))
    .unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["loaded", "0"]);

    // A room that is not granted reaches nobody.
    assert_eq!(host.deliver_call(&call("!b:x", &["@bob:x"])), 0);
    assert_eq!(host.deliver_call(&call("!a:x", &["@bob:x"])), 1);
    assert_eq!(
        texts(&next_panel(&mut host)),
        ["!a:x", "1", "@bob:x", "Bea", "1"]
    );
    // The call ends: no members, an empty list.
    assert_eq!(host.deliver_call(&call("!a:x", &[])), 1);
    assert_eq!(
        texts(&next_panel(&mut host)),
        ["!a:x", "0", "none", "", "0"]
    );
}

/// The calls running at start fill `calls.active` without an event, and only for granted rooms.
#[test]
fn calls_at_start_fill_calls_active_without_an_event_for_granted_rooms_only() {
    let root = tempfile::tempdir().unwrap();
    let main = format!(
        "{REPORT}\ngacast.on('call', function(c) report {{ 'event' }} end)\ngacast.on('panel_button', function() report {{ #calls.active('!a:x'), pcall(calls.active, '!b:x') and 'open' or 'refused' }} end)\nreport {{ 'loaded' }}"
    );
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.snap",
        &["calls.read", "panel"],
        &main,
    );
    let mut host = ExtensionHost::new();
    let mut sp = spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::CallsRead, &["!a:x"]),
            grant(Capability::Panel, &[]),
        ],
    );
    sp.calls = vec![
        call("!a:x", &["@bob:x", "@eve:x"]),
        call("!b:x", &["@bob:x"]),
    ];
    host.start(sp).unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["loaded"]);
    assert!(host.panel_button("org.test.snap", "go"));
    assert_eq!(texts(&next_panel(&mut host)), ["2", "refused"]);
}

/// Starts an extension that is busy for a while on a message, so its inbox fills up.
fn busy_call_reader(root: &std::path::Path, id: &str) -> ExtensionHost {
    let main = format!(
        "{REPORT}\ngacast.on('message', function() for i = 1, 400000000 do end end)\ngacast.on('panel_button', function() local m = calls.active('!a:x'); report {{ #m, m[1] and m[1].user or 'none' }} end)\nreport {{ 'loaded' }}"
    );
    let (dir, manifest) = write_ext(root, id, &["calls.read", "messages.read", "panel"], &main);
    let mut host = ExtensionHost::new();
    let mut sp = spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::CallsRead, &["!a:x"]),
            grant(Capability::MessagesRead, &["!a:x"]),
            grant(Capability::Panel, &[]),
        ],
    );
    sp.limits.slice = Duration::from_secs(30);
    host.start(sp).unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["loaded"]);
    host
}

/// Pushes more events than the inbox holds while the VM is busy.
fn overfill(host: &mut ExtensionHost) {
    assert_eq!(host.deliver_message(&message("!a:x", "slow")), 1);
    for i in 0..200 {
        host.deliver_call(&call("!a:x", &[&format!("@u{i}:x")]));
    }
}

/// Asks the extension what `calls.active` says until it answers with `want` or time runs out.
fn calls_active_becomes(host: &mut ExtensionHost, id: &str, want: &[&str]) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        host.flush_calls();
        if host.panel_button(id, "go") {
            std::thread::sleep(Duration::from_millis(100));
            let last = host.drain().into_iter().rev().find_map(|e| match e {
                HostEvent::Panel { panel: Some(p), .. } => Some(p),
                _ => None,
            });
            if last.is_some_and(|p| texts(&p) == want) {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("calls.active never became {want:?}");
}

#[test]
fn a_full_inbox_does_not_leave_calls_active_stale() {
    let root = tempfile::tempdir().unwrap();
    let mut host = busy_call_reader(root.path(), "org.test.fullcalls");
    overfill(&mut host);
    // The last state sent was one person, @u199. It reaches the extension although the inbox
    // refused it at first.
    calls_active_becomes(&mut host, "org.test.fullcalls", &["1", "@u199:x"]);
    // The call ends while the inbox is full again: the end is not lost either.
    overfill(&mut host);
    host.deliver_call(&call("!a:x", &[]));
    calls_active_becomes(&mut host, "org.test.fullcalls", &["0", "none"]);
}

#[test]
fn a_call_running_at_start_is_visible_at_load_and_hides_devices() {
    let root = tempfile::tempdir().unwrap();
    let main = format!(
        "{REPORT}\nlocal m = calls.active('!a:x')\nreport {{ #m, tostring(m[1].device), m[1].user }}"
    );
    let (dir, manifest) = write_ext(
        root.path(),
        "org.test.seeded",
        &["calls.read", "panel"],
        &main,
    );
    let mut host = ExtensionHost::new();
    let mut sp = spec(
        &dir,
        &manifest,
        vec![
            grant(Capability::CallsRead, &["!a:x"]),
            grant(Capability::Panel, &[]),
        ],
    );
    sp.calls = vec![
        call("!a:x", &["@bob:x", "@eve:x"]),
        call("!b:x", &["@bob:x"]),
    ];
    host.start(sp).unwrap();
    assert_eq!(texts(&next_panel(&mut host)), ["2", "nil", "@bob:x"]);
}

#[test]
fn lua_sandbox_blocks_binary_chunks_via_load_reader_and_caps_handlers() {
    let out = report_of(
        r#"
        local lines = {}
        local function add(n, v) lines[#lines + 1] = n .. "=" .. tostring(v) end
        -- Reader function returning Lua bytecode header must be rejected in text-only mode.
        local sent = false
        local f, err = load(function()
            if sent then return nil end
            sent = true
            return "\27LuaQ"
        end)
        add("reader_binary", f == nil)
        -- Registering more than MAX_HANDLERS (32) must error.
        local ok_all = true
        for i = 1, 32 do
            local ok = pcall(gacast.on, "panel_button", function() end)
            if not ok then ok_all = false end
        end
        add("thirty_two", ok_all)
        local ok33 = pcall(gacast.on, "panel_button", function() end)
        add("thirty_three", ok33)
        report(lines)
        "#,
        &[],
    );
    assert_eq!(
        out,
        [
            "reader_binary=true",
            "thirty_two=true",
            "thirty_three=false"
        ]
    );
}

#[test]
fn bom_or_shebang_prefixed_binary_lua_files_are_refused() {
    let root = tempfile::tempdir().unwrap();
    for (id, payload) in [
        ("org.test.bombin", b"\xEF\xBB\xBF\x1BLuaQ".as_slice()),
        ("org.test.shbin", b"#!/usr/bin/env lua\n\x1BLuaQ".as_slice()),
    ] {
        let dir = root.path().join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let toml =
            format!("id = '{id}'\nname = 'Bin'\nversion = '1.0.0'\napi = 1\nentry = 'main.lua'\n");
        std::fs::write(dir.join("extension.toml"), &toml).unwrap();
        std::fs::write(dir.join("main.lua"), payload).unwrap();
        let manifest = gacast_ext::Manifest::parse(&toml).unwrap();
        let mut host = ExtensionHost::new();
        host.start(spec(&dir, &manifest, vec![])).unwrap();
        let events = collect_until(&mut host, Duration::from_secs(2), |e| {
            matches!(
                e,
                HostEvent::Status {
                    id: sid,
                    status: ExtStatus::Stopped(_)
                } if sid == id
            )
        });
        let stopped = events.iter().any(|e| {
            matches!(
                e,
                HostEvent::Status {
                    id: sid,
                    status: ExtStatus::Stopped(_)
                } if sid == id
            )
        });
        assert!(stopped, "{id} should have failed to load: {events:#?}");
    }
}
