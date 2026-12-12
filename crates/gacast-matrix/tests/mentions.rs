#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Mentions on Synapse and Conduit: a sent pill reaches the other side as a `matrix.to` link
//! with `m.mentions`, `@room` follows the power levels, and a received mention of the user
//! is marked and raises the room's highlight count. A pill arrives in a rich body, on the span
//! of its link.
//!
//! Exclusions: none. Every test runs on both servers.

use std::time::Duration;

use gacast_core::{Command, Mention, MentionTarget, RoomId, TimelineBody, UserId};
use gacast_testbed::ServerKind;
use matrix_sdk::{
    Client, Room,
    room::MessagesOptions,
    ruma::{
        OwnedUserId,
        api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
        events::{
            AnySyncMessageLikeEvent, AnySyncTimelineEvent, Mentions, SyncMessageLikeEvent,
            room::message::{MessageType, RoomMessageEventContent},
        },
        int,
    },
};
use tempfile::{TempDir, tempdir};

mod common;
use common::*;

/// Bob makes a public room "Pills", alice joins it in the app, bob says hello and alice opens
/// the room.
async fn pills(tb: &gacast_testbed::Testbed) -> (App, TempDir, Client, Room) {
    tb.homeserver(kind_of(tb))
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Pills".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Pills")
    })
    .await;
    room.send(RoomMessageEventContent::text_plain("hello"))
        .await
        .unwrap();
    app.dispatch(Command::SelectRoom(room_named(&app, "Pills")));
    app.wait_for("hello shown", |l| text_item(l, "hello").is_some())
        .await;
    (app, dir, bob, room)
}

fn pill_room(app: &App) -> RoomId {
    room_named(app, "Pills")
}

/// The content of the newest message in `room` whose body is `body`, read by bob.
async fn received(room: &Room, body: &str) -> RoomMessageEventContent {
    for _ in 0..120 {
        let page = room.messages(MessagesOptions::backward()).await.unwrap();
        for ev in page.chunk {
            let Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(
                SyncMessageLikeEvent::Original(msg),
            ))) = ev.raw().deserialize()
            else {
                continue;
            };
            if msg.content.body() == body {
                return msg.content;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("bob never received {body:?}");
}

fn formatted(content: &RoomMessageEventContent) -> String {
    match &content.msgtype {
        MessageType::Text(t) => t.formatted.as_ref().map(|f| f.body.clone()),
        _ => None,
    }
    .unwrap_or_default()
}

fn mentions(content: &RoomMessageEventContent) -> Mentions {
    content.mentions.clone().expect("m.mentions")
}

/// The words and target of each pill span of a rich body. Nothing for any other body.
fn pill_spans(body: &TimelineBody) -> Vec<(String, MentionTarget)> {
    let TimelineBody::Rich(rich) = body else {
        return Vec::new();
    };
    rich.blocks
        .iter()
        .flat_map(|b| b.spans())
        .filter_map(|s| Some((s.text.clone(), s.mention.clone()?)))
        .collect()
}

fn send(app: &App, body: &str, mentions: Vec<Mention>) {
    app.dispatch(Command::SendMentions {
        room: pill_room(app),
        body: body.to_owned(),
        mentions,
        reply_to: None,
        spoiler: false,
    });
}

/// A pill to bob arrives as a `matrix.to` link with bob in `m.mentions.user_ids`, and the
/// body keeps the name.
async fn a_pill_reaches_the_other_side_as_a_link_and_a_mention(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, bob, room) = pills(&tb).await;
    let bob_id = bob.user_id().unwrap().to_owned();
    send(
        &app,
        "thanks bob",
        vec![Mention {
            start: 7,
            end: 10,
            target: MentionTarget::User(UserId::new(bob_id.to_string()).unwrap()),
        }],
    );
    let content = received(&room, "thanks bob").await;
    let html = formatted(&content);
    assert!(
        html.contains(&format!("<a href=\"{}\">bob</a>", bob_id.matrix_to_uri())),
        "{html}"
    );
    let m = mentions(&content);
    assert!(m.user_ids.contains(&bob_id));
    assert!(!m.room);
    // Alice sees her own message, as the server has it, with the pill on a span of its rich
    // body.
    let bob_target = MentionTarget::User(UserId::new(bob_id.to_string()).unwrap());
    app.wait_for("own pill", |l| {
        text_item(l, "thanks bob").is_some_and(|i| {
            i.is_remote()
                && !i.mentions_me
                && pill_spans(&i.body) == [("bob".to_owned(), bob_target.clone())]
        })
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_pill_reaches_the_other_side_as_a_link_and_a_mention);

/// `@room` needs the power to notify the room: without it core drops the pill and
/// `m.mentions.room` stays off; once bob raises alice it goes out.
async fn at_room_follows_the_power_levels(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, bob, room) = pills(&tb).await;
    let everyone = || {
        vec![Mention {
            start: 0,
            end: 5,
            target: MentionTarget::Everyone,
        }]
    };
    assert!(
        !app.sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .any(|r| r.name == "Pills" && r.can_notify_room)
    );
    send(&app, "@room first", everyone());
    let content = received(&room, "@room first").await;
    assert!(!mentions(&content).room, "alice may not notify the room");

    let alice: OwnedUserId = format!("@alice:{}", room.own_user_id().server_name())
        .parse()
        .unwrap();
    // Bob's client needs the room's state to change its power levels.
    bob.sync_once(matrix_sdk::config::SyncSettings::default())
        .await
        .unwrap();
    room.update_power_levels(vec![(&*alice, int!(50))])
        .await
        .unwrap();
    app.wait_for("may notify", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.name == "Pills" && r.can_notify_room)
    })
    .await;
    send(&app, "@room second", everyone());
    let content = received(&room, "@room second").await;
    assert!(mentions(&content).room, "m.mentions.room is set");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(at_room_follows_the_power_levels);

/// Bob mentions alice with a pill: alice's timeline marks the pill and the mention, and the
/// room list counts a highlight.
async fn a_received_mention_is_marked_and_highlights_the_room(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, bob, room) = pills(&tb).await;
    // Leave the room open elsewhere, so the mention stays unread.
    let mut req = CreateRoom::new();
    req.name = Some("Elsewhere".into());
    req.preset = Some(RoomPreset::PublicChat);
    let other = bob.create_room(req).await.unwrap();
    app.dispatch(Command::Join {
        address: other.room_id().to_string(),
    });
    app.wait_for("other room", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Elsewhere")
    })
    .await;
    app.dispatch(Command::SelectRoom(room_named(&app, "Elsewhere")));

    let alice: OwnedUserId = format!("@alice:{}", room.own_user_id().server_name())
        .parse()
        .unwrap();
    let html = format!("hey <a href=\"{}\">alice</a>, look", alice.matrix_to_uri());
    let content = RoomMessageEventContent::text_html("hey alice, look", html)
        .add_mentions(Mentions::with_user_ids([alice.clone()]));
    room.send(content).await.unwrap();

    app.wait_for("highlight", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.name == "Pills" && r.highlight >= 1)
    })
    .await;
    app.dispatch(Command::SelectRoom(pill_room(&app)));
    let me = UserId::new(alice.to_string()).unwrap();
    app.wait_for("marked pill", |l| {
        text_item(l, "hey alice, look").is_some_and(|i| {
            i.mentions_me
                && i.mentioned.contains(&me)
                && pill_spans(&i.body) == [("alice".to_owned(), MentionTarget::User(me.clone()))]
        })
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_received_mention_is_marked_and_highlights_the_room);

/// The raw content of the newest event in `room` whose body is `body`, read by bob.
async fn received_json(room: &Room, body: &str) -> serde_json::Value {
    for _ in 0..120 {
        let page = room.messages(MessagesOptions::backward()).await.unwrap();
        for ev in page.chunk {
            let Ok(raw) = serde_json::from_str::<serde_json::Value>(ev.raw().json().get()) else {
                continue;
            };
            if raw["content"]["body"] == body {
                return raw["content"].clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("bob never received {body:?}");
}

/// A message marked as a spoiler arrives as one `data-mx-spoiler` span round all of it with
/// the plain words in `body`, and alice sees her own hidden. A picture marked as a spoiler
/// carries the MSC4193 mark; one sent without it does not.
async fn a_spoiler_message_and_a_spoiler_picture_reach_the_other_side(server: ServerKind) {
    let tb = testbed(server).await;
    let (app, _dir, _bob, room) = pills(&tb).await;
    app.dispatch(Command::SendMentions {
        room: pill_room(&app),
        body: "the **butler** did it".to_owned(),
        mentions: Vec::new(),
        reply_to: None,
        spoiler: true,
    });
    let content = received(&room, "the **butler** did it").await;
    assert_eq!(
        formatted(&content),
        "<span data-mx-spoiler>the <strong>butler</strong> did it</span>"
    );
    app.wait_for("own spoiler hidden", |l| {
        text_item(l, "the **butler** did it").is_some_and(|i| {
            let TimelineBody::Rich(rich) = &i.body else {
                return false;
            };
            i.is_remote()
                && rich.spoilers() == 1
                && rich
                    .blocks
                    .iter()
                    .flat_map(|b| b.spans())
                    .all(|s| s.spoiler == Some(0))
        })
    })
    .await;

    let files = tempdir().unwrap();
    let picture = |name: &str| {
        let path = files.path().join(name);
        image::RgbaImage::from_pixel(4, 3, image::Rgba([200, 30, 30, 255]))
            .save(&path)
            .unwrap();
        path
    };
    for (name, spoiler) in [("secret.png", true), ("open.png", false)] {
        app.dispatch(Command::SendFile {
            room: pill_room(&app),
            path: picture(name),
            thread: None,
            spoiler,
        });
        let raw = received_json(&room, name).await;
        assert_eq!(raw["msgtype"], "m.image", "{raw}");
        let mark = &raw["page.codeberg.everypizza.msc4193.spoiler"];
        if spoiler {
            assert_eq!(mark, &serde_json::Value::Bool(true), "{raw}");
        } else {
            assert!(mark.is_null(), "{raw}");
        }
    }
    // Alice reads the mark back from her own timeline: the marked picture shows covered.
    app.wait_for("own spoiler picture covered", |l| {
        let marked = |name: &str| {
            common::open_items(l)
                .into_iter()
                .find_map(|i| match &i.body {
                    TimelineBody::Image(file) if file.name == name && i.is_remote() => {
                        Some(file.spoiler)
                    }
                    _ => None,
                })
        };
        marked("secret.png") == Some(true) && marked("open.png") == Some(false)
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_spoiler_message_and_a_spoiler_picture_reach_the_other_side);
