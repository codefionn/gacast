#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Pinned messages through `MatrixService`, on Synapse and Conduit: a pin made elsewhere shows
//! in the pinned bar's list with its words, pinning follows the power levels, a pin and an
//! unpin by the user reach the room state that another client reads back, and a jump to a
//! pinned message that is not loaded loads older messages until it is.
//!
//! No exclusions: `m.room.pinned_events` is a plain state event, so every test runs on both
//! servers.

use gacast_core::{Command, EventId, PinnedMessage, TimelineBody};
use gacast_testbed::ServerKind;
use matrix_sdk::ruma::{
    OwnedEventId, UserId as SdkUserId,
    api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
    events::room::message::RoomMessageEventContent,
    int,
};
use tempfile::tempdir;

mod common;
use common::*;

/// The pinned list of the open room as core holds it.
fn pins(l: &Log) -> Vec<PinnedMessage> {
    l.core
        .state()
        .pins
        .as_ref()
        .map(|p| p.list.clone())
        .unwrap_or_default()
}

fn words(pin: &PinnedMessage) -> Option<String> {
    match pin.body.as_ref()? {
        TimelineBody::Text(t) => Some(t.clone()),
        TimelineBody::Rich(r) => Some(r.plain.clone()),
        _ => None,
    }
}

fn core_id(id: &OwnedEventId) -> EventId {
    EventId::new(id.as_str()).unwrap()
}

async fn pins_follow_power_levels_and_reach_the_room_state(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Pins".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();
    // An old message, pinned by bob, under enough newer ones that it is not loaded at first.
    let old = room
        .send(RoomMessageEventContent::text_plain("pinned long ago"))
        .await
        .unwrap()
        .response
        .event_id;
    assert!(room.pin_event(&old).await.unwrap());
    for n in 0..60 {
        room.send(RoomMessageEventContent::text_plain(format!("filler {n}")))
            .await
            .unwrap();
    }
    room.send(RoomMessageEventContent::text_plain("pin me"))
        .await
        .unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Pins")
    })
    .await;
    let rid = room_named(&app, "Pins");
    app.dispatch(Command::SelectRoom(rid.clone()));
    app.wait_for("the newest message", |l| {
        text_item(l, "pin me").is_some_and(|i| i.event_id.is_some())
    })
    .await;

    // Bob's pin shows with its words, fetched from the server.
    app.wait_for("bob's pin with its words", |l| {
        pins(l)
            .iter()
            .any(|p| words(p).as_deref() == Some("pinned long ago"))
    })
    .await;

    // A public room gives a new member no say over its state: no pin.
    let summary = |app: &App| {
        app.sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .find(|r| r.id == rid)
            .cloned()
            .unwrap()
    };
    assert!(!summary(&app).can_pin, "no power, no pin");
    let mine = text_item(&app.sink.lock(), "pin me").unwrap();
    let mine_event = mine.event_id.clone().unwrap();
    assert!(
        app.sink
            .lock()
            .core
            .dispatch(Command::PinMessage {
                room: rid.clone(),
                event: mine_event.clone(),
            })
            .is_none()
    );

    // Bob makes alice a moderator: now she may.
    let alice_id = SdkUserId::parse(format!("@alice:{}", tb.server_name())).unwrap();
    // Bob's bare client reads the power levels from its synced state.
    bob.sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .unwrap();
    room.update_power_levels(vec![(&alice_id, int!(50))])
        .await
        .unwrap();
    app.wait_for("alice may pin", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == rid && r.can_pin)
    })
    .await;

    app.dispatch(Command::PinMessage {
        room: rid.clone(),
        event: mine_event.clone(),
    });
    app.wait_for("two pins, the new one first", |l| {
        let list = pins(l);
        list.len() == 2 && words(&list[0]).as_deref() == Some("pin me")
    })
    .await;
    // Bob reads the room state back from the server.
    let read_back = || async {
        room.load_pinned_events()
            .await
            .unwrap()
            .unwrap_or_default()
            .iter()
            .map(core_id)
            .collect::<Vec<_>>()
    };
    let mut state = Vec::new();
    for _ in 0..50 {
        state = read_back().await;
        if state.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(state, [core_id(&old), mine_event.clone()]);

    // A jump to bob's old pin loads older messages until it is there.
    let old_id = core_id(&old);
    let loaded = |l: &Log| {
        open_items(l)
            .iter()
            .any(|i| i.event_id.as_ref() == Some(&old_id))
    };
    if !loaded(&app.sink.lock()) {
        app.dispatch(Command::JumpToEvent {
            room: rid.clone(),
            event: old_id.clone(),
        });
        app.wait_for("the old pin is loaded", |l| {
            loaded(l) && l.core.state().jump.is_none()
        })
        .await;
    }
    assert!(text_item(&app.sink.lock(), "pinned long ago").is_some());

    // Unpinning takes it out of the room state too.
    app.dispatch(Command::UnpinMessage {
        room: rid.clone(),
        event: mine_event,
    });
    app.wait_for("only bob's pin is left", |l| {
        let list = pins(l);
        list.len() == 1 && list[0].event == old_id
    })
    .await;
    for _ in 0..50 {
        state = read_back().await;
        if state.len() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(state, [old_id]);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(pins_follow_power_levels_and_reach_the_room_state);
