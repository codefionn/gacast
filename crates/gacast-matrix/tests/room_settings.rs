#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Room settings through `MatrixService`, on Synapse and Conduit: the settings of the open
//! room reach core with the user's power, and each change goes out and lands in the room state
//! that another client reads back: name, topic, picture upload and removal, join rule
//! (public, then restricted to a space of the user), history visibility, a new address made
//! through the room directory and set as the main address, publishing to the room directory,
//! and encryption. A member without power gets every control refused.
//!
//! | test                                         | Synapse | Conduit |
//! |----------------------------------------------|---------|---------|
//! | an_admin_changes_every_setting               | yes     | yes     |
//! | a_member_without_power_may_change_nothing    | yes     | yes     |
//!
//! No exclusions: every setting is a spec'd state event or directory call both servers have.

use gacast_core::{
    Command, Event, HistoryVisibility, JoinRule, RoomId, RoomSettings, SettingChange,
    SettingsField, SettingsPower,
};
use gacast_testbed::{ServerKind, Testbed};
use matrix_sdk::{
    Client,
    ruma::{
        api::client::{
            room::{Visibility, create_room::v3::Request as CreateRoom},
            state::get_state_events,
        },
        room::RoomType,
        serde::Raw,
    },
};
use serde_json::Value;
use tempfile::tempdir;

mod common;
use common::*;

/// A bare client for a user that already exists.
async fn login_client(tb: &Testbed, user: &str, pw: &str) -> Client {
    let c = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .expect("client");
    c.matrix_auth()
        .login_username(user, pw)
        .send()
        .await
        .expect("login");
    c.sync_once(Default::default()).await.expect("sync");
    c
}

/// Every state event of the room, as JSON, read from the server.
async fn state(client: &Client, room: &RoomId) -> Vec<Value> {
    let id = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    let response = client
        .send(get_state_events::v3::Request::new(id))
        .await
        .expect("state");
    response
        .room_state
        .iter()
        .map(|e: &Raw<_>| serde_json::from_str(e.json().get()).unwrap())
        .collect()
}

fn content(state: &[Value], kind: &str) -> Value {
    state
        .iter()
        .find(|e| e["type"] == kind && e["state_key"] == "")
        .map(|e| e["content"].clone())
        .unwrap_or(Value::Null)
}

fn settings(app: &App) -> Option<RoomSettings> {
    app.sink
        .lock()
        .core
        .state()
        .room_settings
        .as_ref()
        .and_then(|p| p.settings.clone())
}

/// Sends `change` and waits for its answer, which must be a success.
async fn change(app: &App, room: &RoomId, change: SettingChange) {
    let field = change.field();
    let before = saved(app, field);
    app.dispatch(Command::ChangeRoomSetting {
        room: room.clone(),
        change: change.clone(),
    });
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .room_settings
            .as_ref()
            .is_some_and(|p| p.saving.contains(&field)),
        "core refused {change:?}"
    );
    app.wait_for_within(&format!("{change:?} saved"), 60, |l| {
        count(l, field) > before
    })
    .await;
    let error = app
        .sink
        .lock()
        .core
        .state()
        .room_settings
        .as_ref()
        .and_then(|p| p.errors.get(&field).cloned());
    assert_eq!(error, None, "{change:?} failed");
}

fn count(l: &Log, field: SettingsField) -> usize {
    l.events
        .iter()
        .filter(|e| matches!(e, Event::RoomSettingSaved { field: f, .. } if *f == field))
        .count()
}

fn saved(app: &App, field: SettingsField) -> usize {
    count(&app.sink.lock(), field)
}

/// Reads the room state until `pred` holds for it.
async fn state_until(client: &Client, room: &RoomId, what: &str, pred: impl Fn(&[Value]) -> bool) {
    for _ in 0..100 {
        if pred(&state(client, room).await) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!(
        "the room state never showed {what}: {:?}",
        state(client, room).await
    );
}

async fn open(app: &App, room: &RoomId) {
    app.dispatch(Command::SelectRoom(room.clone()));
    app.wait_for("the settings of the room", |l| {
        l.core
            .state()
            .room_settings
            .as_ref()
            .is_some_and(|p| p.room == *room && p.settings.is_some())
    })
    .await;
    app.dispatch(Command::OpenRoomSettings { room: room.clone() });
}

async fn an_admin_changes_every_setting(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bare = login_client(&tb, "alice", "pw-alice-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Settings".into());
    let sdk_room = bare.create_room(req).await.unwrap();
    let room = RoomId::new(sdk_room.room_id().as_str()).unwrap();
    let mut req = CreateRoom::new();
    req.name = Some("Home space".into());
    let mut creation = matrix_sdk::ruma::api::client::room::create_room::v3::CreationContent::new();
    creation.room_type = Some(RoomType::Space);
    req.creation_content = Some(Raw::new(&creation).unwrap());
    let space = bare.create_room(req).await.unwrap();
    let space = RoomId::new(space.room_id().as_str()).unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.id == room)
    })
    .await;
    open(&app, &room).await;
    let s = settings(&app).unwrap();
    assert_eq!(s.name, "Settings");
    assert_eq!(s.join_rule, JoinRule::Invite);
    assert!(!s.encrypted);
    assert_eq!(s.published, Some(false));
    assert_eq!(
        s.power,
        SettingsPower {
            name: true,
            topic: true,
            avatar: true,
            join_rule: true,
            history: true,
            aliases: true,
            encryption: true,
            directory: true,
        },
        "the creator may change everything"
    );
    let server_name = s.server.clone();

    change(&app, &room, SettingChange::Name("Renamed".into())).await;
    change(
        &app,
        &room,
        SettingChange::Topic("All about settings".into()),
    )
    .await;
    state_until(&bare, &room, "name and topic", |st| {
        content(st, "m.room.name")["name"] == "Renamed"
            && content(st, "m.room.topic")["topic"] == "All about settings"
    })
    .await;

    // A picture from a file, then none.
    let png = dir.path().join("avatar.png");
    image::RgbImage::from_pixel(8, 8, image::Rgb([0x20, 0x80, 0xE0]))
        .save(&png)
        .unwrap();
    change(&app, &room, SettingChange::Avatar(Some(png))).await;
    state_until(&bare, &room, "a picture", |st| {
        content(st, "m.room.avatar")["url"]
            .as_str()
            .is_some_and(|u| u.starts_with("mxc://"))
    })
    .await;
    app.wait_for("the picture in the settings", |l| {
        l.core
            .state()
            .room_settings
            .as_ref()
            .and_then(|p| p.settings.as_ref())
            .is_some_and(|s| s.avatar.is_some())
    })
    .await;
    change(&app, &room, SettingChange::Avatar(None)).await;
    state_until(&bare, &room, "no picture", |st| {
        content(st, "m.room.avatar")["url"].is_null()
    })
    .await;

    change(&app, &room, SettingChange::JoinRule(JoinRule::Public)).await;
    state_until(&bare, &room, "public", |st| {
        content(st, "m.room.join_rules")["join_rule"] == "public"
    })
    .await;
    change(
        &app,
        &room,
        SettingChange::JoinRule(JoinRule::Restricted(Some(space.clone()))),
    )
    .await;
    state_until(&bare, &room, "restricted to the space", |st| {
        let rules = content(st, "m.room.join_rules");
        rules["join_rule"] == "restricted" && rules["allow"][0]["room_id"] == space.as_str()
    })
    .await;

    change(
        &app,
        &room,
        SettingChange::History(HistoryVisibility::Joined),
    )
    .await;
    state_until(&bare, &room, "history from joining", |st| {
        content(st, "m.room.history_visibility")["history_visibility"] == "joined"
    })
    .await;

    // A new address through the directory, then the main one.
    let alias = format!("#settings-room:{server_name}");
    change(&app, &room, SettingChange::AddAlias("settings-room".into())).await;
    state_until(&bare, &room, "the address among the others", |st| {
        content(st, "m.room.canonical_alias")["alt_aliases"]
            .as_array()
            .is_some_and(|a| a.iter().any(|x| *x == alias.as_str()))
    })
    .await;
    let resolved = bare
        .resolve_room_alias(&matrix_sdk::ruma::OwnedRoomAliasId::try_from(alias.as_str()).unwrap())
        .await
        .expect("the address is in the directory");
    assert_eq!(resolved.room_id.as_str(), room.as_str());
    app.wait_for("the address in the settings", |l| {
        l.core
            .state()
            .room_settings
            .as_ref()
            .and_then(|p| p.settings.as_ref())
            .is_some_and(|s| s.alt_aliases.contains(&alias))
    })
    .await;
    change(
        &app,
        &room,
        SettingChange::SetCanonical(Some(alias.clone())),
    )
    .await;
    state_until(&bare, &room, "the main address", |st| {
        content(st, "m.room.canonical_alias")["alias"] == alias.as_str()
    })
    .await;

    change(&app, &room, SettingChange::Published(true)).await;
    let visibility = sdk_room
        .privacy_settings()
        .get_room_visibility()
        .await
        .unwrap();
    assert_eq!(visibility, Visibility::Public);
    app.wait_for("published in the settings", |l| {
        l.core
            .state()
            .room_settings
            .as_ref()
            .and_then(|p| p.settings.as_ref())
            .is_some_and(|s| s.published == Some(true))
    })
    .await;

    app.dispatch(Command::AskRoomEncryption { ask: true });
    change(&app, &room, SettingChange::EnableEncryption).await;
    state_until(&bare, &room, "encryption", |st| {
        content(st, "m.room.encryption")["algorithm"] == "m.megolm.v1.aes-sha2"
    })
    .await;
    app.wait_for("encrypted in the settings", |l| {
        l.core
            .state()
            .room_settings
            .as_ref()
            .and_then(|p| p.settings.as_ref())
            .is_some_and(|s| s.encrypted)
    })
    .await;
    // One way: there is nothing more to turn on.
    assert!(
        app.sink
            .lock()
            .core
            .dispatch(Command::ChangeRoomSetting {
                room: room.clone(),
                change: SettingChange::EnableEncryption,
            })
            .is_none()
    );
    tb.shutdown().await.unwrap();
}

async fn a_member_without_power_may_change_nothing(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Bobs room".into());
    req.preset = Some(matrix_sdk::ruma::api::client::room::create_room::v3::RoomPreset::PublicChat);
    let sdk_room = bob.create_room(req).await.unwrap();
    let room = RoomId::new(sdk_room.room_id().as_str()).unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.id == room)
    })
    .await;
    open(&app, &room).await;
    app.wait_for("the power levels read", |l| {
        l.core
            .state()
            .room_settings
            .as_ref()
            .and_then(|p| p.settings.as_ref())
            .is_some_and(|s| s.name == "Bobs room")
    })
    .await;
    let s = settings(&app).unwrap();
    assert_eq!(
        s.power,
        SettingsPower::default(),
        "a new member may change nothing"
    );
    for c in [
        SettingChange::Name("Mine now".into()),
        SettingChange::Topic("x".into()),
        SettingChange::JoinRule(JoinRule::Invite),
        SettingChange::History(HistoryVisibility::Joined),
        SettingChange::AddAlias("mine".into()),
        SettingChange::Published(true),
        SettingChange::EnableEncryption,
    ] {
        assert!(
            app.sink
                .lock()
                .core
                .dispatch(Command::ChangeRoomSetting {
                    room: room.clone(),
                    change: c.clone(),
                })
                .is_none(),
            "{c:?} went out"
        );
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(an_admin_changes_every_setting);
gacast_testbed::server_matrix!(a_member_without_power_may_change_nothing);
