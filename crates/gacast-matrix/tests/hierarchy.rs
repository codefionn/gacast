//! Browse rooms: a space's `/hierarchy` read page by page, suggested children first, the
//! rooms the user is in marked joined, and joining a child from the list.
//!
//! Synapse and Conduit (v0.10.15) both serve `/_matrix/client/v1/rooms/{roomId}/hierarchy`, so
//! the main test runs on both. Walking several pages needs `Capability::HierarchyPaging`:
//! Conduit answers a `limit` of 1 with one child and no `next_batch`, so the rest never come.

use gacast_core::{Command, Event, RoomId};
use gacast_testbed::ServerKind;
use matrix_sdk::{
    Client, Room,
    ruma::{
        OwnedServerName,
        api::client::room::{
            Visibility, create_room::v3::CreationContent, create_room::v3::Request,
        },
        events::space::child::SpaceChildEventContent,
        room::RoomType,
        serde::Raw,
    },
};
use tempfile::tempdir;

mod common;
use common::*;

/// A public room (or space) of `client` named `name`.
async fn public(client: &Client, name: &str, space: bool) -> Room {
    let mut req = Request::new();
    req.name = Some(name.to_owned());
    req.visibility = Visibility::Private;
    req.preset = Some(matrix_sdk::ruma::api::client::room::create_room::v3::RoomPreset::PublicChat);
    if space {
        let mut content = CreationContent::new();
        content.room_type = Some(RoomType::Space);
        req.creation_content = Some(Raw::new(&content).unwrap());
    }
    client.create_room(req).await.expect("create room")
}

fn core_id(room: &Room) -> RoomId {
    RoomId::new(room.room_id().as_str()).unwrap()
}

/// Bob's space with three children: Alpha, Beta and Gamma, made in that order. Only Gamma is
/// suggested, so the server lists it last and the app first.
async fn space_with_three(bob: &Client, via: &OwnedServerName) -> (Room, [Room; 3]) {
    let space = public(bob, "Club", true).await;
    let alpha = public(bob, "Alpha", false).await;
    let beta = public(bob, "Beta", false).await;
    let gamma = public(bob, "Gamma", false).await;
    for (child, suggested) in [(&alpha, false), (&beta, false), (&gamma, true)] {
        let mut content = SpaceChildEventContent::new(vec![via.clone()]);
        content.suggested = suggested;
        space
            .send_state_event_for_key(child.room_id(), content)
            .await
            .expect("m.space.child");
    }
    (space, [alpha, beta, gamma])
}

fn pages_in(l: &Log) -> usize {
    l.events
        .iter()
        .filter(|e| matches!(e, Event::HierarchyPage { .. }))
        .count()
}

async fn joins(app: &App, address: &str, room: &RoomId) {
    app.dispatch(Command::Join {
        address: address.to_owned(),
    });
    app.wait_for("alice is in the room", |l| {
        l.core.state().rooms.iter().any(|r| r.id == *room)
    })
    .await;
}

/// Alice browses Bob's space and joins Beta. With `page_size`, the list comes in pages of
/// that many children.
async fn browse_and_join(server: ServerKind, page_size: Option<u32>) {
    let tb = testbed(server).await;
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let via: OwnedServerName = tb.server_name().parse().unwrap();
    let (space, [alpha, beta, gamma]) = space_with_three(&bob, &via).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let mut config = gacast_matrix::MatrixConfig::default();
    if let Some(n) = page_size {
        config = config.hierarchy_page_size(n);
    }
    let app = App::start_config(dir.path(), PASSPHRASE, config);
    app.login(&tb, "alice", "pw-alice-1").await;
    let space_id = core_id(&space);
    let (alpha_id, beta_id, gamma_id) = (core_id(&alpha), core_id(&beta), core_id(&gamma));
    app.dispatch(Command::Join {
        address: space_id.to_string(),
    });
    app.wait_for("alice is in the space", |l| {
        l.core.state().spaces.iter().any(|s| s.id == space_id)
    })
    .await;
    joins(&app, alpha_id.as_str(), &alpha_id).await;

    app.dispatch(Command::BrowseSpace {
        space: space_id.clone(),
        name: "Club".into(),
    });
    let mut asked = 1;
    loop {
        app.wait_for("a page is in", |l| pages_in(l) >= asked).await;
        let (error, next, empty) = {
            let l = app.sink.lock();
            let s = l.core.state();
            // Synapse counts the space toward `limit`; the adapter reads past such a page.
            let empty = l.events.iter().rev().find_map(|e| match e {
                Event::HierarchyPage { rooms, next, .. } => {
                    Some(rooms.is_empty() && next.is_some())
                }
                _ => None,
            });
            (s.hierarchy.error.clone(), s.hierarchy.next.clone(), empty)
        };
        assert_eq!(error, None, "the page failed");
        assert_eq!(empty, Some(false), "a page with no children offers more");
        if next.is_none() {
            break;
        }
        assert!(asked < 10, "the pages do not end");
        app.dispatch(Command::HierarchyMore);
        asked += 1;
    }
    if page_size.is_some() {
        assert!(asked > 1, "the list came in several pages");
    }
    let rows = app.sink.lock().core.state().hierarchy.rooms.clone();
    let order: Vec<_> = rows.iter().map(|r| r.id.clone()).collect();
    assert_eq!(
        order[0], gamma_id,
        "the suggested child comes first: {rows:#?}"
    );
    let mut rest = order[1..].to_vec();
    rest.sort();
    let mut want = vec![alpha_id.clone(), beta_id.clone()];
    want.sort();
    assert_eq!(rest, want, "every child once, and not the space");
    let row = |id: &RoomId| rows.iter().find(|r| r.id == *id).unwrap().clone();
    assert!(row(&gamma_id).suggested);
    assert!(row(&alpha_id).joined, "alice is in Alpha");
    assert!(!row(&beta_id).joined);
    assert_eq!(row(&beta_id).name.as_deref(), Some("Beta"));
    assert!(row(&beta_id).members >= 1);
    assert!(!row(&beta_id).via.is_empty());

    let beta_row = row(&beta_id);
    app.dispatch(Command::JoinSpaceChild {
        room: beta_id.clone(),
        via: beta_row.via,
    });
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .hierarchy
            .joining
            .contains(&beta_id)
    );
    app.wait_for("the join finished", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::SpaceChildJoined { room, .. } if *room == beta_id))
    })
    .await;
    {
        let l = app.sink.lock();
        let h = &l.core.state().hierarchy;
        assert!(
            h.join_errors.is_empty(),
            "joining failed: {:?}",
            h.join_errors
        );
        assert!(h.joined.contains(&beta_id));
    }
    app.wait_for("alice is in Beta", |l| {
        l.core.state().rooms.iter().any(|r| r.id == beta_id)
    })
    .await;
    tb.shutdown().await.unwrap();
}

async fn browse_lists_suggested_first_and_joins_a_child(server: ServerKind) {
    browse_and_join(server, None).await;
}
gacast_testbed::server_matrix!(browse_lists_suggested_first_and_joins_a_child);

/// One child per page, so the list is read in several pages and stays suggested first.
async fn browse_walks_the_pages(server: ServerKind) {
    browse_and_join(server, Some(1)).await;
}
gacast_testbed::server_matrix!(
    browse_walks_the_pages,
    needs = [Capability::HierarchyPaging]
);
