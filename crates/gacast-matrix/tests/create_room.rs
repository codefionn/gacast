//! `CreateRoom` with the options of the New room dialog: each access, the address and the
//! directory, encryption, federation, founders, spaces, and a second user joining.
//!
//! No exclusions: Synapse and Conduit (v0.10.15) both support the knock and restricted join rules
//! and room version 12 with founders, so every test runs on both.

use gacast_core::{Access, Command, Event, NewRoom, PendingOp, RoomId, RoomKind};
use gacast_testbed::{ServerKind, Testbed};
use matrix_sdk::{
    Client,
    ruma::{
        api::client::{directory::get_public_rooms_filtered, state::get_state_events},
        directory::Filter,
        room::JoinRuleKind,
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

/// Alice signed in to the app on a fresh server.
async fn alice(server: ServerKind) -> (Testbed, App, tempfile::TempDir) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    (tb, app, dir)
}

/// Creates what `new` describes and returns its id once the command finished.
async fn make(app: &App, new: NewRoom) -> RoomId {
    let is_space = new.kind == RoomKind::Space;
    if new.access == Access::Knock {
        // The adapter asks for the room versions in its own task after sign-in. The core refuses
        // Ask to join until that answer is in, so the request must not go out before it.
        app.wait_for("knock reported", |l| l.core.state().server_knock)
            .await;
    }
    let before = app
        .sink
        .lock()
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::CreateRoom,
                    ..
                }
            )
        })
        .count();
    app.dispatch(Command::CreateRoom(new));
    // A refused request never starts an operation, so nothing would finish. Say why at once.
    let problem = app.sink.lock().core.state().room_problem.clone();
    assert!(problem.is_none(), "the core refused the room: {problem:?}");
    app.wait_for("create finished", |l| {
        l.events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::OpFinished {
                        op: PendingOp::CreateRoom,
                        ..
                    }
                )
            })
            .count()
            > before
    })
    .await;
    assert_eq!(
        app.sink.lock().core.state().error_of(PendingOp::CreateRoom),
        None,
        "creating failed"
    );
    let l = app.sink.lock();
    let room = l
        .events
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::RoomCreated { room, space } => Some((room.clone(), *space)),
            _ => None,
        })
        .expect("RoomCreated");
    assert_eq!(
        room.1, is_space,
        "RoomCreated carries the kind that was asked for"
    );
    let room = room.0;
    // A new space is announced like a room, and it opens as a space.
    if is_space {
        assert_eq!(
            l.core.state().selection,
            gacast_core::Selection::Space(room.clone()),
            "the new space opens"
        );
    }
    room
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

fn event<'a>(state: &'a [Value], kind: &str, key: &str) -> Option<&'a Value> {
    state
        .iter()
        .find(|e| e["type"] == kind && e["state_key"] == key)
}

fn join_rule(state: &[Value]) -> String {
    event(state, "m.room.join_rules", "")
        .and_then(|e| e["content"]["join_rule"].as_str())
        .expect("join rule")
        .to_owned()
}

async fn private_makes_an_invite_only_room(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let room = make(&app, NewRoom::room("Closed", None)).await;
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    let s = state(&c, &room).await;
    assert_eq!(join_rule(&s), "invite");
    assert!(event(&s, "m.room.encryption", "").is_some());
    assert_eq!(
        event(&s, "m.room.name", "").unwrap()["content"]["name"],
        "Closed"
    );
    // The call membership stays open to every member.
    let levels = event(&s, "m.room.power_levels", "").unwrap();
    assert_eq!(
        levels["content"]["events"]["org.matrix.msc3401.call.member"],
        0
    );
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(private_makes_an_invite_only_room);

async fn space_members_makes_a_restricted_room(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let space = make(&app, NewRoom::space("Club")).await;
    let room = make(&app, NewRoom::room("Members", Some(space.clone()))).await;
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    let s = state(&c, &room).await;
    assert_eq!(join_rule(&s), "restricted");
    let allow = &event(&s, "m.room.join_rules", "").unwrap()["content"]["allow"];
    assert_eq!(allow[0]["type"], "m.room_membership");
    assert_eq!(allow[0]["room_id"], space.as_str());
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(space_members_makes_a_restricted_room);

async fn ask_to_join_makes_a_knock_room(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let room = make(
        &app,
        NewRoom::room("Knock", None).with_access(Access::Knock),
    )
    .await;
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    assert_eq!(join_rule(&state(&c, &room).await), "knock");
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(ask_to_join_makes_a_knock_room);

async fn public_resolves_its_alias_and_is_in_the_directory(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let mut new = NewRoom::room("Open house", None).with_access(Access::Public);
    new.alias = Some("open-house".into());
    new.topic = Some("Come in".into());
    let room = make(&app, new).await;
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    let s = state(&c, &room).await;
    assert_eq!(join_rule(&s), "public");
    assert_eq!(
        event(&s, "m.room.topic", "").unwrap()["content"]["topic"],
        "Come in"
    );
    assert!(
        event(&s, "m.room.encryption", "").is_none(),
        "public rooms start unencrypted"
    );
    let alias = format!("#open-house:{}", server.server_name());
    let alias = matrix_sdk::ruma::RoomAliasId::parse(alias).unwrap();
    let resolved = c.resolve_room_alias(&alias).await.expect("resolves");
    assert_eq!(resolved.room_id.as_str(), room.as_str());
    let mut req = get_public_rooms_filtered::v3::Request::new();
    req.filter = Filter::new();
    let listed = c.public_rooms_filtered(req).await.expect("directory");
    assert!(
        listed
            .chunk
            .iter()
            .any(|r| r.room_id.as_str() == room.as_str() && r.join_rule == JoinRuleKind::Public),
        "not in the directory"
    );
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(public_resolves_its_alias_and_is_in_the_directory);

async fn a_taken_address_is_refused(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let mut new = NewRoom::room("One", None).with_access(Access::Public);
    new.alias = Some("taken".into());
    make(&app, new.clone()).await;
    app.dispatch(Command::CreateRoom(new));
    app.wait_for("refused", |l| {
        l.core.state().error_of(PendingOp::CreateRoom).is_some()
    })
    .await;
    let error = app
        .sink
        .lock()
        .core
        .state()
        .error_of(PendingOp::CreateRoom)
        .cloned();
    assert_eq!(error, Some("err.room_in_use".into()));
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(a_taken_address_is_refused);

async fn encryption_off_has_no_encryption_event(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let mut new = NewRoom::room("Plain", None);
    new.encrypted = false;
    let plain = make(&app, new).await;
    let on = make(&app, NewRoom::room("Sealed", None)).await;
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    assert!(event(&state(&c, &plain).await, "m.room.encryption", "").is_none());
    assert!(event(&state(&c, &on).await, "m.room.encryption", "").is_some());
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(encryption_off_has_no_encryption_event);

async fn federate_off_is_in_the_create_content(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let mut new = NewRoom::room("Local", None);
    new.federate = false;
    let local = make(&app, new).await;
    let open = make(&app, NewRoom::room("Federated", None)).await;
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    let create = |s: Vec<Value>| event(&s, "m.room.create", "").unwrap()["content"].clone();
    assert_eq!(create(state(&c, &local).await)["m.federate"], false);
    assert!(
        create(state(&c, &open).await)
            .get("m.federate")
            .is_none_or(|f| f == true)
    );
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(federate_off_is_in_the_create_content);

async fn a_founder_is_an_additional_creator_and_invited(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let bob_id = gacast_core::UserId::new(bob.user_id().unwrap().as_str()).unwrap();
    let mut new = NewRoom::room("Founded", None);
    new.founders = vec![bob_id.clone()];
    let room = make(&app, new).await;
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    let s = state(&c, &room).await;
    let create = event(&s, "m.room.create", "").unwrap();
    assert_eq!(create["content"]["room_version"], "12");
    assert_eq!(create["content"]["additional_creators"][0], bob_id.as_str());
    let member = event(&s, "m.room.member", bob_id.as_str()).expect("bob's membership");
    assert_eq!(member["content"]["membership"], "invite");
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(a_founder_is_an_additional_creator_and_invited);

async fn a_space_has_its_type_and_a_room_in_it_has_parent_and_child(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let space = make(&app, NewRoom::space("Club")).await;
    let room = make(&app, NewRoom::room("general", Some(space.clone()))).await;
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    let space_state = state(&c, &space).await;
    let create = event(&space_state, "m.room.create", "").unwrap();
    assert_eq!(create["content"]["type"], "m.space");
    assert!(event(&space_state, "m.room.encryption", "").is_none());
    assert!(event(&space_state, "m.space.child", room.as_str()).is_some());
    let room_state = state(&c, &room).await;
    assert!(event(&room_state, "m.space.parent", space.as_str()).is_some());
    assert!(
        event(&room_state, "m.room.create", "").unwrap()["content"]
            .get("type")
            .is_none()
    );
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(a_space_has_its_type_and_a_room_in_it_has_parent_and_child);

async fn a_second_user_joins_through_the_space(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let space = make(&app, NewRoom::space("Club")).await;
    let room = make(&app, NewRoom::room("Members", Some(space.clone()))).await;
    let alice_client = login_client(&tb, "alice", "pw-alice-1").await;
    let sdk_space = matrix_sdk::ruma::RoomId::parse(space.as_str()).unwrap();
    let sdk_room = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    // Bob is not in the space yet, so the room refuses him.
    let via = vec![tb.server_name().parse().unwrap()];
    assert!(
        bob.join_room_by_id_or_alias((&*sdk_room).into(), &via)
            .await
            .is_err()
    );
    alice_client
        .get_room(&sdk_space)
        .unwrap()
        .invite_user_by_id(bob.user_id().unwrap())
        .await
        .unwrap();
    bob.join_room_by_id(&sdk_space)
        .await
        .expect("joins the space");
    bob.join_room_by_id_or_alias((&*sdk_room).into(), &via)
        .await
        .expect("joins the room through the space");
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(a_second_user_joins_through_the_space);

async fn a_second_user_knocks(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let room = make(
        &app,
        NewRoom::room("Knock", None).with_access(Access::Knock),
    )
    .await;
    let sdk_room = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    let via = vec![tb.server_name().parse().unwrap()];
    let knocked = bob
        .knock(sdk_room.clone().into(), None, via)
        .await
        .expect("knocks");
    assert_eq!(knocked.state(), matrix_sdk::RoomState::Knocked);
    let c = login_client(&tb, "alice", "pw-alice-1").await;
    let s = state(&c, &room).await;
    let member = event(&s, "m.room.member", bob.user_id().unwrap().as_str()).expect("knock");
    assert_eq!(member["content"]["membership"], "knock");
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(a_second_user_knocks);

/// The space as the user sees it in the app state, once it is there.
fn space_named(app: &App, name: &str) -> Option<gacast_core::Space> {
    app.sink
        .lock()
        .core
        .state()
        .spaces
        .iter()
        .find(|s| s.name == name)
        .cloned()
}

async fn only_a_user_with_the_power_can_add_children(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let space = make(&app, NewRoom::space("Club")).await;
    app.wait_for("alice sees the space", |l| {
        l.core.state().spaces.iter().any(|s| s.name == "Club")
    })
    .await;
    assert!(space_named(&app, "Club").unwrap().can_add_children);

    // Bob joins as a plain member, who has no power to send m.space.child.
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let alice_client = login_client(&tb, "alice", "pw-alice-1").await;
    let sdk_space = matrix_sdk::ruma::RoomId::parse(space.as_str()).unwrap();
    alice_client
        .get_room(&sdk_space)
        .unwrap()
        .invite_user_by_id(bob.user_id().unwrap())
        .await
        .unwrap();
    bob.join_room_by_id(&sdk_space).await.expect("joins");
    let dir = tempdir().unwrap();
    let bob_app = App::start(dir.path());
    bob_app.login(&tb, "bob", "pw-bob-1").await;
    bob_app
        .wait_for("bob sees the space", |l| {
            l.core.state().spaces.iter().any(|s| s.name == "Club")
        })
        .await;
    assert!(!space_named(&bob_app, "Club").unwrap().can_add_children);
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(only_a_user_with_the_power_can_add_children);

async fn the_server_reports_the_knock_join_rule(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    app.wait_for("knock reported", |l| l.core.state().server_knock)
        .await;
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(the_server_reports_the_knock_join_rule);

async fn the_server_reports_the_restricted_join_rule(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    // The adapter sends the two answers as separate events, so wait for this one itself.
    app.wait_for("restricted reported", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::RestrictedOffered(true)))
    })
    .await;
    assert!(app.sink.lock().core.state().server_restricted);
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(the_server_reports_the_restricted_join_rule);

async fn asking_for_the_room_offers_again_reports_both_answers_again(server: ServerKind) {
    let (tb, app, _dir) = alice(server).await;
    let count = |l: &Log| {
        l.events
            .iter()
            .filter(|e| matches!(e, Event::KnockOffered(_)))
            .count()
    };
    let count_restricted = |l: &Log| {
        l.events
            .iter()
            .filter(|e| matches!(e, Event::RestrictedOffered(_)))
            .count()
    };
    // The answers to the request at sign-in.
    app.wait_for("both answers at sign-in", |l| {
        count(l) >= 1 && count_restricted(l) >= 1
    })
    .await;
    let (knock, restricted) = {
        let l = app.sink.lock();
        (count(&l), count_restricted(&l))
    };
    // What the New room dialog sends when it opens.
    app.dispatch(Command::AskRoomOffers);
    app.wait_for("both answers again", |l| {
        count(l) > knock && count_restricted(l) > restricted
    })
    .await;
    tb.shutdown().await.unwrap();
}
gacast_testbed::server_matrix!(asking_for_the_room_offers_again_reports_both_answers_again);
