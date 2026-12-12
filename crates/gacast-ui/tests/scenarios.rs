//! Every scenario renders and passes its own assertions.

mod common;

use std::path::PathBuf;
use std::process::Command;

use common::serial;
use gacast_ui::scenario::{Scenario, build, check};
use strum::IntoEnumIterator;

#[test]
fn spec_scenario_names_exist() {
    let names: Vec<&str> = Scenario::iter().map(Scenario::name).collect();
    assert_eq!(
        names,
        [
            "login",
            "login-server",
            "login-methods-oauth",
            "login-methods-sso",
            "login-browser-wait",
            "login-device-grant",
            "login-pending",
            "login-error",
            "signup",
            "signup-email",
            "signup-browser",
            "passphrase-create",
            "passphrase-unlock",
            "passphrase-start-over",
            "home-empty",
            "home-spaces",
            "space-rooms",
            "space-add-rooms",
            "space-add-rooms-empty",
            "space-add-rooms-filtered",
            "space-add-rooms-selected",
            "space-remove-room",
            "homeserver-rooms",
            "homeserver-spaces",
            "room-timeline",
            "room-composer",
            "composer-reply",
            "composer-edit",
            "composer-emoji",
            "composer-mention",
            "composer-room-mention",
            "room-mentions",
            "room-formatted-mention",
            "typing-one",
            "typing-two",
            "typing-several",
            "room-sending",
            "room-trust",
            "room-reactions",
            "room-edit-history",
            "room-edit-history-loading",
            "room-edit-history-failed",
            "room-forward",
            "room-forward-filtered",
            "room-forward-failed",
            "room-pinned",
            "room-pinned-all",
            "room-forward-sending",
            "room-forward-no-rooms",
            "room-pinned-loading",
            "room-pinned-failed",
            "room-pinned-jump-failed",
            "room-pinned-one",
            "room-pinned-unpinned",
            "room-sticker-location",
            "room-location-dialog",
            "room-location-error",
            "room-location-failed",
            "room-reply",
            "room-attachments",
            "room-paste-picture",
            "room-paste-picture-spoiler",
            "composer-spoiler",
            "composer-edit-last",
            "room-picture-enlarged",
            "room-audio-idle",
            "room-audio-playing",
            "room-audio-paused",
            "room-audio-voice",
            "room-audio-failed",
            "room-video-idle",
            "room-video-playing",
            "room-video-enlarged",
            "room-video-failed",
            "room-voice-idle",
            "room-voice-recording",
            "room-voice-no-microphone",
            "room-message-actions",
            "room-formatted",
            "room-spoiler",
            "room-spoiler-revealed",
            "room-emote-notice",
            "room-read-receipts",
            "room-unread-marker",
            "room-list-marked-unread",
            "settings-receipts-off",
            "settings-os-notifications",
            "settings-os-notifications-off",
            "room-list-tagged",
            "room-list-muted",
            "room-list-voice",
            "settings-notifications",
            "settings-notifications-loading",
            "room-tombstone",
            "room-predecessor",
            "room-link-preview",
            "room-link-preview-no-image",
            "dm-invites",
            "new-dm",
            "go-to",
            "go-to-typed",
            "new-room",
            "new-room-public",
            "new-room-advanced",
            "new-space",
            "home-accounts",
            "home-notifications",
            "notice-identity-display-name",
            "notice-removed-from-room",
            "notice-update-available",
            "notice-update-by-hand",
            "notice-update-installed",
            "rail-badge",
            "rail-hidden-servers",
            "add-space",
            "explore",
            "room-list-filter",
            "room-list-filter-empty",
            "explore-search",
            "explore-search-empty",
            "space-hierarchy",
            "space-hierarchy-loading",
            "space-hierarchy-empty",
            "space-hierarchy-error",
            "settings-account",
            "settings-security",
            "settings-security-unverified",
            "settings-account-classic-sync",
            "settings-narrow",
            "recovery-key",
            "dehydration-off",
            "dehydration-on",
            "dehydration-stale",
            "dehydration-unavailable",
            "verification-incoming",
            "verification-emoji",
            "verification-done",
            "verify-panel-emoji",
            "verify-panel-narrow",
            "verify-panel-sending",
            "verify-panel-starting",
            "room-identity-warning",
            "user-panel",
            "user-panel-violation",
            "user-panel-ignored",
            "ignore-confirm",
            "settings-ignored-empty",
            "settings-ignored",
            "member-list",
            "member-list-compact",
            "member-list-roles",
            "member-list-creator",
            "member-list-moderation",
            "member-menu",
            "member-kick",
            "member-ban-failed",
            "member-unban-sending",
            "report-message",
            "room-menu",
            "report-room-failed",
            "thread-panel",
            "thread-list",
            "thread-list-loading-more",
            "thread-list-end",
            "thread-list-more-failed",
            "thread-list-first-page-failed",
            "thread-mention",
            "thread-panel-compact",
            "thread-list-compact",
            "thread-spoiler",
            "room-media-spoiler",
            "room-media-spoiler-shown",
            "room-search-results",
            "room-search-empty",
            "room-search-loading",
            "room-search-encrypted",
            "room-search-error",
            "room-search-jumping",
            "room-search-jump-failed",
            "room-search-compact",
            "timeline-sender-marks",
            "login-qr",
            "login-qr-check-code",
            "link-device-qr",
            "link-device-check-code",
            "settings-extensions",
            "extension-grants",
            "extension-panel",
            "call-available",
            "call-active",
            "settings-audio",
            "audio-call-server",
            "noise-settings",
            "audio-denoise-device",
            "audio-mic-test",
            "audio-gate-meter",
            "echo-setup",
            "echo-setup-running",
            "echo-setup-others",
            "echo-setup-details",
            "call-video",
            "call-wide",
            "call-theater",
            "call-theater-no-chat",
            "call-focus",
            "call-full",
            "screen-picker",
            "call-volume-menu",
            "call-narrow",
            "call-video-narrow",
            "call-search",
            "call-search-narrow",
            "room-history-loading",
            "room-history-failed",
            "video-settings",
            "verify-qr-show",
            "verify-qr-scan",
            "lock-screen",
            "lock-error",
            "lock-passphrase",
            "lock-in-call",
            "settings-security-lock",
            "settings-security-storage",
            "settings-security-storage-none",
            "settings-account-password-browser",
            "settings-account-download",
            "settings-account-identity",
            "settings-account-identity-avatar",
            "settings-account-identity-saving",
            "settings-account-identity-error",
            "settings-account-deactivate",
            "settings-account-deactivate-oauth",
            "settings-account-threepids-empty",
            "settings-account-threepids",
            "settings-account-email-sending",
            "settings-account-email-sent",
            "settings-account-email-failed",
            "settings-general",
            "settings-logs",
            "settings-logs-filtered",
            "settings-logs-loading",
            "settings-logs-no-match",
            "settings-updates",
            "settings-updates-unsupported",
            "settings-appearance",
            "layout-editor",
            "layout-editor-narrow",
            "layout-import-error",
            "settings-changelog",
            "settings-licenses",
            "settings-licenses-end",
            "setup-language",
            "setup-appearance",
            "setup-sign-in",
            "setup-done",
            "setup-narrow",
            "poll-create",
            "poll-create-invalid",
            "poll-open-disclosed",
            "poll-end-ask",
            "poll-open-undisclosed",
            "poll-ended",
            "power-levels-admin",
            "power-levels-read-only",
            "power-levels-moderator",
            "power-levels-lower-self",
            "power-levels-last-admin",
            "power-levels-creator",
            "knock-requests",
            "knock-preview",
            "knock-pending",
            "knock-invited",
            "room-leave",
            "room-leave-last-admin",
            "room-leave-private",
            "space-menu",
            "space-leave",
            "space-settings",
            "space-settings-edited",
            "space-settings-saved",
            "space-settings-access",
            "room-invite",
            "room-invite-results",
            "room-invite-preview",
            "room-invite-failed",
            "room-settings-admin",
            "room-settings-member",
            "room-settings-encryption",
            "room-settings-save-error",
            "room-settings-access",
            "room-settings-addresses",
            "room-settings-messages",
            "presence-members",
            "presence-user-panel",
            "presence-dms",
            "presence-none",
            "presence-status",
            "settings-keys-export",
            "settings-keys-export-mismatch",
            "settings-keys-export-running",
            "settings-keys-import",
            "settings-keys-import-done",
            "settings-keys-import-wrong-passphrase",
            "settings-keys-import-bad-file",
        ]
    );
}

#[test]
fn every_scenario_passes_its_checks() {
    // The scenario frames are deep; run on a big stack, not the 2 MiB test thread.
    on_big_stack(|| {
        let _guard = serial();
        for scenario in Scenario::iter() {
            let mut built =
                build(scenario).unwrap_or_else(|e| panic!("{}: build: {e}", scenario.name()));
            built.ui.sync(&mut built.app);
            built.app.frame();
            check(scenario, &built).unwrap_or_else(|e| panic!("{}: {e}", scenario.name()));
            no_ring_the_keyboard_did_not_ask_for(scenario, &built);
        }
    });
}

/// The scenarios click like a mouse and press no Tab, so no control but a text field wears
/// the keyboard's ring. A text field wears it whenever it has focus, as in a browser.
fn no_ring_the_keyboard_did_not_ask_for(scenario: Scenario, built: &gacast_ui::scenario::Built) {
    use schnellui::scene::WidgetKind;
    let Some(id) = built.app.focus_ring_target() else {
        return;
    };
    let kind = built.app.scene().node(id).map(|node| node.kind);
    assert!(
        matches!(kind, Some(WidgetKind::TextInput | WidgetKind::TextArea)),
        "{}: the keyboard ring is on a {kind:?} no key moved focus to",
        scenario.name()
    );
}

#[test]
fn every_scenario_passes_its_checks_in_german() {
    // The scenario frames are deep; run on a big stack, not the 2 MiB test thread.
    on_big_stack(|| {
        let _guard = serial();
        for scenario in Scenario::iter() {
            let mut built = gacast_ui::scenario::build_in(scenario, gacast_ui::Language::De)
                .unwrap_or_else(|e| panic!("{}: build in de: {e}", scenario.name()));
            built.ui.sync(&mut built.app);
            built.app.frame();
            check(scenario, &built).unwrap_or_else(|e| panic!("{} in de: {e}", scenario.name()));
        }
    });
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gacast-ui-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

#[test]
fn binary_renders_png_and_a11y_json_for_every_scenario() {
    let out = scratch("shots");
    let status = Command::new(env!("CARGO_BIN_EXE_gacast-ui-scenarios"))
        .args(["--all", "--check", "--out-dir"])
        .arg(&out)
        .status()
        .expect("run scenarios binary");
    assert!(status.success(), "scenarios binary failed");
    for scenario in Scenario::iter() {
        let png = std::fs::read(out.join(format!("{}.png", scenario.name())))
            .unwrap_or_else(|e| panic!("{} png: {e}", scenario.name()));
        assert!(
            png.starts_with(&[0x89, b'P', b'N', b'G']),
            "{} is not a png",
            scenario.name()
        );
        assert!(
            png.len() > 1_000,
            "{} png is suspiciously small",
            scenario.name()
        );
        let json = std::fs::read_to_string(out.join(format!("{}.json", scenario.name())))
            .unwrap_or_else(|e| panic!("{} json: {e}", scenario.name()));
        assert!(
            json.contains("\"role\""),
            "{} dump has no roles",
            scenario.name()
        );
    }
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn binary_lists_scenarios_and_runs_one_with_check() {
    let listed = Command::new(env!("CARGO_BIN_EXE_gacast-ui-scenarios"))
        .arg("--list")
        .output()
        .expect("run --list");
    let text = String::from_utf8(listed.stdout).expect("utf8");
    assert_eq!(text.lines().count(), Scenario::iter().count());

    let out = scratch("one");
    let png = out.join("home.png");
    let json = out.join("home.json");
    let status = Command::new(env!("CARGO_BIN_EXE_gacast-ui-scenarios"))
        .args(["--scenario", "home-spaces", "--check", "--out"])
        .arg(&png)
        .arg("--dump-a11y")
        .arg(&json)
        .status()
        .expect("run one scenario");
    assert!(status.success());
    assert!(png.exists() && json.exists());
    let _ = std::fs::remove_dir_all(out);
}

/// Typing in the room settings does not build the form again, so the field keeps the keyboard
/// and the next key lands in it.
#[test]
fn the_room_settings_name_keeps_the_keyboard_while_typing() {
    let _guard = serial();
    on_big_stack(|| {
        use gacast_ui::names::room_settings;
        use schnellui::UiKey;
        use schnellui::a11y::Role;

        let mut built = build(Scenario::SpaceSettings).expect("space settings");
        let field = built
            .app
            .find_widget(Role::TextInput, Some(room_settings::SPACE_NAME))
            .expect("the name field");
        built.app.pointer_focus(Some(field));
        gacast_ui::scenario::settle(&built.ui, &mut built.app);
        for _ in 0..3 {
            built.app.dispatch_key(UiKey::Space { shift: false });
            gacast_ui::scenario::settle(&built.ui, &mut built.app);
        }
        let field = built
            .app
            .find_widget(Role::TextInput, Some(room_settings::SPACE_NAME))
            .expect("the name field");
        assert_eq!(
            built.app.focused_widget(),
            Some(field),
            "the field keeps the keyboard"
        );
        let tree = schnellui::a11y::dump_tree(built.app.scene());
        let json = serde_json::to_string(&tree).expect("json");
        assert!(
            json.contains("Rust Lang   "),
            "every key landed in the field"
        );
    });
}

fn on_big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}
