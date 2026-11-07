#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Push rules through `MatrixService`, on Synapse and Conduit: a room's own mode (mute, all
//! messages, back to the default), the account defaults for one-to-one and group rooms, a
//! keyword and the `@room` switch. Each change reaches the server's `m.push_rules`, which a
//! second client of the same user reads back through its own `NotificationSettings`, and
//! the app's core state shows the server's value once the SDK announces the change.
//!
//! No exclusions: push rules are in the spec and both servers implement them.

use gacast_core::{Command, NotificationMode};
use gacast_testbed::ServerKind;
use matrix_sdk::{
    Client,
    config::SyncSettings,
    notification_settings::{IsEncrypted, IsOneToOne, NotificationSettings, RoomNotificationMode},
    ruma::{
        api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
        push::RuleKind,
    },
};
use tempfile::tempdir;

mod common;
use common::*;

/// A second, bare client of a user that is already registered.
async fn second_login(tb: &gacast_testbed::Testbed, user: &str, pw: &str) -> Client {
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
    c
}

/// Syncs `alice` until her notification settings pass `check`.
async fn server_has<F>(alice: &Client, what: &str, check: F)
where
    F: for<'a> AsyncFn(&'a NotificationSettings) -> bool,
{
    for _ in 0..50 {
        alice.sync_once(SyncSettings::default()).await.unwrap();
        let settings = alice.notification_settings().await;
        if check(&settings).await {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the server never had {what}");
}

async fn push_rules_reach_the_server(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Quiet".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Quiet")
    })
    .await;
    app.wait_for("push rules read", |l| l.core.state().push_rules.is_some())
        .await;
    let rid = room_named(&app, "Quiet");
    let sdk_room = room.room_id().to_owned();
    let alice = second_login(&tb, "alice", "pw-alice-1").await;

    // A room's own mode.
    for mode in [NotificationMode::Mute, NotificationMode::AllMessages] {
        app.dispatch(Command::SetRoomNotificationMode {
            room: rid.clone(),
            mode: Some(mode),
        });
        app.wait_for("the room has its mode", |l| {
            l.core.state().room_modes.get(&rid) == Some(&mode)
        })
        .await;
        let want = match mode {
            NotificationMode::Mute => RoomNotificationMode::Mute,
            _ => RoomNotificationMode::AllMessages,
        };
        server_has(&alice, "the room's mode", async |s| {
            s.get_user_defined_room_notification_mode(&sdk_room).await == Some(want)
        })
        .await;
    }
    app.dispatch(Command::SetRoomNotificationMode {
        room: rid.clone(),
        mode: None,
    });
    app.wait_for("the room follows the default", |l| {
        !l.core.state().room_modes.contains_key(&rid)
    })
    .await;
    server_has(&alice, "no rule for the room", async |s| {
        s.get_user_defined_room_notification_mode(&sdk_room)
            .await
            .is_none()
    })
    .await;

    // The account defaults, the other way round from the spec's.
    app.dispatch(Command::SetDefaultNotificationMode {
        dm: true,
        mode: NotificationMode::MentionsAndKeywords,
    });
    app.dispatch(Command::SetDefaultNotificationMode {
        dm: false,
        mode: NotificationMode::AllMessages,
    });
    app.wait_for("the defaults changed", |l| {
        l.core.state().push_rules.as_ref().is_some_and(|p| {
            p.dm_default == NotificationMode::MentionsAndKeywords
                && p.group_default == NotificationMode::AllMessages
        })
    })
    .await;
    server_has(&alice, "the new defaults", async |s| {
        let dm = s
            .get_default_room_notification_mode(IsEncrypted::Yes, IsOneToOne::Yes)
            .await;
        let group = s
            .get_default_room_notification_mode(IsEncrypted::No, IsOneToOne::No)
            .await;
        dm == RoomNotificationMode::MentionsAndKeywordsOnly
            && group == RoomNotificationMode::AllMessages
    })
    .await;

    // A keyword, added and removed.
    app.dispatch(Command::AddKeyword("deploy".into()));
    app.wait_for("the keyword is listed", |l| {
        l.core
            .state()
            .push_rules
            .as_ref()
            .is_some_and(|p| p.keywords == ["deploy"])
    })
    .await;
    server_has(&alice, "the keyword", async |s| {
        s.enabled_keywords().await.contains("deploy")
    })
    .await;
    app.dispatch(Command::RemoveKeyword("deploy".into()));
    app.wait_for("the keyword is gone", |l| {
        l.core
            .state()
            .push_rules
            .as_ref()
            .is_some_and(|p| p.keywords.is_empty())
    })
    .await;
    server_has(&alice, "no keyword", async |s| {
        s.enabled_keywords().await.is_empty()
    })
    .await;

    // @room off.
    app.dispatch(Command::SetRoomMentionNotify(false));
    app.wait_for("@room is off", |l| {
        l.core
            .state()
            .push_rules
            .as_ref()
            .is_some_and(|p| !p.room_mention)
    })
    .await;
    server_has(&alice, "@room off", async |s| {
        let mut any = false;
        for rule in [".m.rule.is_room_mention", ".m.rule.roomnotif"] {
            match s.is_push_rule_enabled(RuleKind::Override, rule).await {
                Ok(true) => return false,
                Ok(false) => any = true,
                Err(_) => {}
            }
        }
        any
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(push_rules_reach_the_server);
