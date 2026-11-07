#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Polls (MSC3381, the unstable events the SDK sends) through `MatrixService`, on Synapse and
//! Conduit, with two users of gacast: alice creates a disclosed poll, both vote, bob changes
//! his vote, bob may not end alice's poll without redact power, alice ends it, and both read
//! the final results back.
//!
//! A second test has a member without redact power end alice's poll from a plain SDK client:
//! gacast keeps the poll open and counts the votes after that end, until a moderator ends it.
//!
//! No exclusions: poll events are plain message events with references, which the SDK
//! aggregates on the client, so the tests run on both servers.

use gacast_core::{Command, NewPoll, Poll, PollKind, RoomId, TimelineBody, TimelineId};
use gacast_testbed::ServerKind;
use matrix_sdk::ruma::api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset};
use tempfile::tempdir;

mod common;
use common::*;

/// The poll of the open room with its item id, once the server has it.
fn poll_of(l: &Log) -> Option<(TimelineId, Poll)> {
    open_items(l).into_iter().find_map(|i| match i.body {
        TimelineBody::Poll(p) if i.event_id.is_some() => Some((i.id, *p)),
        _ => None,
    })
}

/// The votes on each answer, by answer text.
fn counts(p: &Poll) -> Vec<(String, u32)> {
    p.answers
        .iter()
        .map(|a| (a.text.clone(), a.votes))
        .collect()
}

fn answer_id(p: &Poll, text: &str) -> String {
    p.answers
        .iter()
        .find(|a| a.text == text)
        .unwrap()
        .id
        .clone()
}

async fn join_open(app: &App, room: &str) -> RoomId {
    app.dispatch(Command::Join {
        address: room.to_owned(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Polls")
    })
    .await;
    let rid = room_named(app, "Polls");
    app.dispatch(Command::SelectRoom(rid.clone()));
    rid
}

async fn wait_counts(app: &App, what: &str, want: &[(&str, u32)], total: u32) {
    let want: Vec<(String, u32)> = want.iter().map(|(t, n)| ((*t).to_owned(), *n)).collect();
    app.wait_for(what, |l| {
        poll_of(l).is_some_and(|(_, p)| counts(&p) == want && p.total_votes == total)
    })
    .await;
}

async fn two_users_vote_change_and_end_a_poll(server: ServerKind) {
    let tb = testbed(server).await;
    let carol = other_client(&tb, "carol", "pw-carol-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Polls".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = carol.create_room(req).await.unwrap();
    let address = room.room_id().to_string();
    let hs = tb.homeserver(server).unwrap();
    hs.register_user("alice", "pw-alice-1").await.unwrap();
    hs.register_user("bob", "pw-bob-1").await.unwrap();

    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;
    let rid = join_open(&alice, &address).await;
    let bob_rid = join_open(&bob, &address).await;
    assert_eq!(rid, bob_rid);

    // Alice creates a disclosed poll through the dialog.
    alice.dispatch(Command::OpenPollDialog { room: rid.clone() });
    alice.dispatch(Command::CreatePoll {
        room: rid.clone(),
        poll: NewPoll {
            question: "Lunch?".into(),
            answers: vec!["Pizza".into(), "Soup".into()],
            kind: PollKind::Disclosed,
        },
    });
    alice
        .wait_for("the dialog closes", |l| {
            l.core.state().poll_dialog.is_none()
        })
        .await;
    for app in [&alice, &bob] {
        app.wait_for("the poll", |l| {
            poll_of(l).is_some_and(|(_, p)| p.question == "Lunch?" && !p.ended)
        })
        .await;
    }
    let (alice_item, p) = poll_of(&alice.sink.lock()).unwrap();
    let (bob_item, _) = poll_of(&bob.sink.lock()).unwrap();
    let (pizza, soup) = (answer_id(&p, "Pizza"), answer_id(&p, "Soup"));

    // Both vote for pizza.
    alice.dispatch(Command::VotePoll {
        room: rid.clone(),
        item: alice_item.clone(),
        answer: pizza.clone(),
    });
    bob.dispatch(Command::VotePoll {
        room: rid.clone(),
        item: bob_item.clone(),
        answer: pizza.clone(),
    });
    for app in [&alice, &bob] {
        wait_counts(app, "two votes for pizza", &[("Pizza", 2), ("Soup", 0)], 2).await;
    }

    // Bob changes his mind.
    bob.dispatch(Command::VotePoll {
        room: rid.clone(),
        item: bob_item.clone(),
        answer: soup.clone(),
    });
    for app in [&alice, &bob] {
        wait_counts(app, "bob's vote moved", &[("Pizza", 1), ("Soup", 1)], 2).await;
    }
    let own = |app: &App| {
        poll_of(&app.sink.lock())
            .unwrap()
            .1
            .own_vote()
            .map(str::to_owned)
    };
    assert_eq!(own(&alice), Some(pizza.clone()));
    assert_eq!(own(&bob), Some(soup.clone()));

    // Bob neither started it nor may redact: core does not let him end it.
    assert!(
        bob.sink
            .lock()
            .core
            .dispatch(Command::EndPoll {
                room: rid.clone(),
                item: bob_item.clone(),
            })
            .is_none()
    );

    // Alice ends her poll; both see the final results.
    alice.dispatch(Command::EndPoll {
        room: rid.clone(),
        item: alice_item,
    });
    for app in [&alice, &bob] {
        app.wait_for("the poll ended", |l| {
            poll_of(l).is_some_and(|(_, p)| p.ended)
        })
        .await;
        let p = poll_of(&app.sink.lock()).unwrap().1;
        assert_eq!(
            counts(&p),
            [("Pizza".to_owned(), 1), ("Soup".to_owned(), 1)]
        );
        assert_eq!(p.winners(), [pizza.as_str(), soup.as_str()], "a tie");
    }
    // An ended poll takes no more votes.
    assert!(
        bob.sink
            .lock()
            .core
            .dispatch(Command::VotePoll {
                room: rid.clone(),
                item: bob_item,
                answer: pizza,
            })
            .is_none()
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(two_users_vote_change_and_end_a_poll);

async fn only_the_creator_or_a_redactor_ends_a_poll(server: ServerKind) {
    use matrix_sdk::ruma::events::{
        poll::unstable_end::UnstablePollEndEventContent, room::message::RoomMessageEventContent,
    };
    let tb = testbed(server).await;
    // Carol makes the room and is its admin; dave is a plain member.
    let carol = other_client(&tb, "carol", "pw-carol-1").await;
    let dave = other_client(&tb, "dave", "pw-dave-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Polls".into());
    req.preset = Some(RoomPreset::PublicChat);
    let carol_room = carol.create_room(req).await.unwrap();
    let address = carol_room.room_id().to_string();
    let dave_room = dave.join_room_by_id(carol_room.room_id()).await.unwrap();
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();

    let da = tempdir().unwrap();
    let alice = App::start(da.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    let rid = join_open(&alice, &address).await;
    alice.dispatch(Command::OpenPollDialog { room: rid.clone() });
    alice.dispatch(Command::CreatePoll {
        room: rid.clone(),
        poll: NewPoll {
            question: "Lunch?".into(),
            answers: vec!["Pizza".into(), "Soup".into()],
            kind: PollKind::Disclosed,
        },
    });
    alice
        .wait_for("the poll", |l| {
            poll_of(l).is_some_and(|(_, p)| p.question == "Lunch?")
        })
        .await;
    let (item, p) = poll_of(&alice.sink.lock()).unwrap();
    let pizza = answer_id(&p, "Pizza");
    let start = open_items(&alice.sink.lock())
        .into_iter()
        .find(|i| i.id == item)
        .and_then(|i| i.event_id)
        .unwrap();
    let start = matrix_sdk::ruma::OwnedEventId::try_from(start.as_str()).unwrap();

    // Dave neither started the poll nor may redact. His end, then a message after it.
    dave_room
        .send(UnstablePollEndEventContent::new("ended", start.clone()))
        .await
        .unwrap();
    dave_room
        .send(RoomMessageEventContent::text_plain("after dave's end"))
        .await
        .unwrap();
    alice
        .wait_for("dave's message", |l| {
            text_item(l, "after dave's end").is_some()
        })
        .await;
    assert!(
        !poll_of(&alice.sink.lock()).unwrap().1.ended,
        "an end from dave ends nothing"
    );

    // Alice votes after dave's end, and her vote counts.
    alice.dispatch(Command::VotePoll {
        room: rid.clone(),
        item: item.clone(),
        answer: pizza.clone(),
    });
    wait_counts(&alice, "alice's vote", &[("Pizza", 1), ("Soup", 0)], 1).await;
    assert!(!poll_of(&alice.sink.lock()).unwrap().1.ended);

    // Carol may redact, so her end counts, though the SDK already took dave's.
    carol_room
        .send(UnstablePollEndEventContent::new("ended", start))
        .await
        .unwrap();
    alice
        .wait_for("carol ended the poll", |l| {
            poll_of(l).is_some_and(|(_, p)| p.ended)
        })
        .await;
    let p = poll_of(&alice.sink.lock()).unwrap().1;
    assert_eq!(
        counts(&p),
        [("Pizza".to_owned(), 1), ("Soup".to_owned(), 0)]
    );
    assert_eq!(p.winners(), [pizza.as_str()]);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(only_the_creator_or_a_redactor_ends_a_poll);
