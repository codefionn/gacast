use {
    gacast_core::{Capability, Message},
    gacast_ext::{Manifest, check_id},
};

const GOOD: &str = r#"
id = "org.example.ping"
name = "Ping"
version = "1.2.3"
description = "Answers !ping"
api = 1
entry = "src/main.lua"
capabilities = ["messages.read", "messages.send", "panel", "storage", "calls.read"]
"#;

#[test]
fn a_full_manifest_parses() {
    let m = Manifest::parse(GOOD).unwrap();
    assert_eq!(m.id, "org.example.ping");
    assert_eq!(m.entry, "src/main.lua");
    assert_eq!(m.capabilities, Capability::ALL);
}

#[test]
fn defaults_are_main_lua_and_no_capabilities() {
    let m = Manifest::parse("id='org.a.b'\nname='A'\nversion='0.1.0'\napi=1\n").unwrap();
    assert_eq!(m.entry, "main.lua");
    assert!(m.capabilities.is_empty());
    assert_eq!(m.description, "");
}

fn err(text: &str) -> Message {
    Manifest::parse(text).expect_err(text)
}

fn with(line_from: &str, line_to: &str) -> String {
    GOOD.replace(line_from, line_to)
}

#[test]
fn invalid_manifests_say_why() {
    let unknown = err(&format!("{GOOD}\nextra = 1"));
    assert!(unknown.is("ext.invalid.parse"), "unknown field");
    assert!(
        unknown
            .text_arg("error")
            .is_some_and(|e| e.contains("extra"))
    );
    let cap = err(&with("\"panel\"", "\"cameras\""));
    assert!(cap.is("ext.invalid.capability_unknown"));
    assert_eq!(cap.text_arg("name"), Some("cameras"));
    assert!(err(&with("\"panel\"", "\"storage\"")).is("ext.invalid.capability_twice"));
    let api = err(&with("api = 1", "api = 2"));
    assert!(api.is("ext.invalid.api"));
    assert_eq!(api.text_arg("api"), Some("2"));
    let version = err(&with("version = \"1.2.3\"", "version = \"1.2\""));
    assert!(version.is("ext.invalid.version"));
    assert_eq!(version.text_arg("version"), Some("1.2"));
    assert!(err(&with("name = \"Ping\"", "name = \"  \"")).is("ext.invalid.name"));
    assert!(err(&with("src/main.lua", "../main.lua")).is("ext.invalid.entry"));
    assert!(err(&with("src/main.lua", "/etc/x.lua")).is("ext.invalid.entry"));
    assert!(err(&with("src/main.lua", "main.txt")).is("ext.invalid.entry"));
    assert!(err("not toml at all = =").is("ext.invalid.parse"));
    let missing = err("name='A'\nversion='1.0.0'\napi=1");
    assert!(missing.is("ext.invalid.parse"), "missing id");
    assert!(missing.text_arg("error").is_some_and(|e| e.contains("id")));
    let long = "x".repeat(501);
    assert!(err(&with("Answers !ping", &long)).is("ext.invalid.description"));
}

#[test]
fn ids_are_lowercase_reverse_dns() {
    for ok in [
        "a.b",
        "abc",
        "org.example.ping",
        "my-ext.v2",
        &"a".repeat(64),
    ] {
        assert_eq!(check_id(ok), Ok(()), "{ok}");
    }
    for bad in [
        "ab",
        "",
        "Org.example",
        "org_example",
        "org/example",
        "../x",
        "org..example",
        ".org.example",
        "org.example.",
        "-org",
        "org example",
        &"a".repeat(65),
        "org.é",
        "con",
        "nul.ext",
        "com1.test",
    ] {
        assert!(check_id(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn manifest_rejects_control_bidi_and_oversized_version() {
    assert!(err(&with("name = \"Ping\"", "name = \"Ping\\u0007\"")).is("ext.invalid.name"));
    assert!(err(&with("name = \"Ping\"", "name = \"Ping\\u202E\"")).is("ext.invalid.name"));
    assert!(err(&with("Answers !ping", "Answers \\u202Eping")).is("ext.invalid.description"));
    let long_ver = format!("1.0.0+{}", "a".repeat(70));
    assert!(err(&with("1.2.3", &long_ver)).is("ext.invalid.version"));
}
