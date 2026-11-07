#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
use gacast_core::{AuthState, Command, Event, ListDiff, NewRoom, PendingOp};
use matrix_sdk::ruma::{
    api::client::room::{
        Visibility,
        create_room::v3::{CreationContent, Request as CreateRoom, RoomPreset},
    },
    events::room::message::RoomMessageEventContent,
    room::RoomType,
    serde::Raw,
};
use tempfile::tempdir;

use gacast_testbed::ServerKind;

mod common;
use common::*;

fn space_request(name: &str) -> CreateRoom {
    let mut content = CreationContent::new();
    content.room_type = Some(RoomType::Space);
    let mut req = CreateRoom::new();
    req.name = Some(name.to_owned());
    req.preset = Some(RoomPreset::PrivateChat);
    req.creation_content = Some(Raw::new(&content).unwrap());
    req
}

async fn create_space_yields_insert_with_name(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::CreateRoom(NewRoom::space("Rust Club")));
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::CreateRoom)
    );
    app.wait_for("created", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::CreateRoom,
                    error: None
                }
            )
        })
    })
    .await;
    app.wait_for("space in state", |l| {
        l.core.state().spaces.iter().any(|s| s.name == "Rust Club")
    })
    .await;
    let g = app.sink.lock();
    let inserted = g.events.iter().any(|e| match e {
        Event::SpacesChanged(
            ListDiff::Insert { value, .. } | ListDiff::PushBack(value) | ListDiff::PushFront(value),
        ) => value.name == "Rust Club",
        Event::SpacesChanged(ListDiff::Append(v)) => v.iter().any(|s| s.name == "Rust Club"),
        _ => false,
    });
    assert!(inserted, "no insert diff: {:#?}", g.events);
    assert!(g.core.state().pending.is_empty());
    drop(g);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(create_space_yields_insert_with_name);

async fn invited_space_shows_up_after_join(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let space = bob.create_room(space_request("Bob's Space")).await.unwrap();
    space
        .invite_user_by_id(
            &matrix_sdk::ruma::UserId::parse(format!("@alice:{}", tb.server_name())).unwrap(),
        )
        .await
        .unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: space.room_id().to_string(),
    });
    app.wait_for("join finished", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::Join,
                    error: None
                }
            )
        })
    })
    .await;
    app.wait_for("space", |l| {
        l.core
            .state()
            .spaces
            .iter()
            .any(|s| s.name == "Bob's Space")
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(invited_space_shows_up_after_join);

async fn join_by_alias_and_by_link(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Lobby".into());
    req.room_alias_name = Some("gacast-lobby".into());
    req.visibility = Visibility::Public;
    req.preset = Some(RoomPreset::PublicChat);
    bob.create_room(req).await.unwrap();
    let mut req = CreateRoom::new();
    req.name = Some("Linked".into());
    req.room_alias_name = Some("gacast-linked".into());
    req.preset = Some(RoomPreset::PublicChat);
    bob.create_room(req).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: format!("#gacast-lobby:{}", tb.server_name()),
    });
    app.wait_for("lobby listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Lobby")
    })
    .await;
    app.wait_for("join finished", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::Join,
                    error: None
                }
            )
        })
    })
    .await;

    app.dispatch(Command::Join {
        address: format!("https://matrix.to/#/%23gacast-linked:{}", tb.server_name()),
    });
    app.wait_for("linked listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Linked")
    })
    .await;

    // A bad address finishes with an error and does not panic.
    app.dispatch(Command::Join {
        address: "nonsense".into(),
    });
    app.wait_for("bad join", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::Join,
                    error: Some(_)
                }
            )
        })
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(join_by_alias_and_by_link);

// The room directory answers, even when it is empty.
async fn explore_answers_with_loaded_list(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::OpenExplore);
    assert!(!app.sink.lock().core.state().explore.loaded);
    app.wait_for("public rooms", |l| l.core.state().explore.loaded)
        .await;
    assert!(
        app.sink
            .lock()
            .events
            .iter()
            .any(|e| matches!(e, Event::PublicRooms(_)))
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(explore_answers_with_loaded_list);

// Relies on the testbed's `room_list_publication_rules: [{action: allow}]`.
async fn explore_lists_published_room(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Public Hall".into());
    req.room_alias_name = Some("public-hall".into());
    req.topic = Some("Everyone is welcome".into());
    req.visibility = Visibility::Public;
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::OpenExplore);
    assert!(!app.sink.lock().core.state().explore.loaded);
    // Synapse fills its directory from room stats in the background, so the
    // room can take a moment. Ask again until it shows up.
    let listed = |l: &Log| {
        l.core
            .state()
            .explore
            .rooms
            .iter()
            .any(|r| r.name.as_deref() == Some("Public Hall"))
    };
    for _ in 0..30 {
        app.wait_for("public rooms", |l| l.core.state().explore.loaded)
            .await;
        if listed(&app.sink.lock()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        app.dispatch(Command::OpenExplore);
    }
    let g = app.sink.lock();
    let found = g
        .core
        .state()
        .explore
        .rooms
        .iter()
        .find(|r| r.name.as_deref() == Some("Public Hall"))
        .expect("room listed");
    assert_eq!(found.id.as_str(), room.room_id().as_str());
    assert_eq!(found.topic.as_deref(), Some("Everyone is welcome"));
    assert!(!found.is_space);
    drop(g);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(explore_lists_published_room);

async fn timeline_receives_message_from_second_client(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Chat".into());
    req.preset = Some(RoomPreset::PublicChat);
    let room = bob.create_room(req).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: room.room_id().to_string(),
    });
    app.wait_for("room listed", |l| {
        l.core.state().rooms.iter().any(|r| r.name == "Chat")
    })
    .await;
    let id = app
        .sink
        .lock()
        .core
        .state()
        .rooms
        .iter()
        .find(|r| r.name == "Chat")
        .unwrap()
        .id
        .clone();
    assert!(
        !app.sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .find(|r| r.id == id)
            .unwrap()
            .encrypted
    );

    app.dispatch(Command::SelectRoom(id.clone()));
    app.wait_for("timeline opened", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::TimelineChanged { .. }))
    })
    .await;
    room.send(RoomMessageEventContent::text_plain("hello from bob"))
        .await
        .unwrap();
    app.wait_for("message", |l| {
        l.core.state().timeline.as_ref().is_some_and(|(r, items)| {
            *r == id
                && items.iter().any(|i| {
                    i.body.text().is_some_and(|t| t == "hello from bob")
                        && i.sender.as_str() == format!("@bob:{}", tb.server_name())
                })
        })
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(timeline_receives_message_from_second_client);

async fn space_avatar_arrives_as_rgba_set_diff(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;

    let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let mime: mime::Mime = "image/png".parse().unwrap();
    let up = bob.media().upload(&mime, png, None).await.unwrap();

    let space = bob.create_room(space_request("Pictured")).await.unwrap();
    space.set_avatar_url(&up.content_uri, None).await.unwrap();
    space
        .invite_user_by_id(
            &matrix_sdk::ruma::UserId::parse(format!("@alice:{}", tb.server_name())).unwrap(),
        )
        .await
        .unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    app.dispatch(Command::Join {
        address: space.room_id().to_string(),
    });
    app.wait_for("thumbnail", |l| {
        l.core.state().spaces.iter().any(|s| {
            s.name == "Pictured" && s.avatar.as_ref().is_some_and(|a| a.thumbnail.is_some())
        })
    })
    .await;
    let g = app.sink.lock();
    let t = g.core.state().spaces[0]
        .avatar
        .as_ref()
        .unwrap()
        .thumbnail
        .clone()
        .unwrap();
    assert_eq!(t.rgba.len() as u32, t.width * t.height * 4);
    assert_eq!(&t.rgba[..4], &[255, 0, 0, 255]);
    // The space appeared first (initials), then a Set carried the pixels.
    assert!(
        g.events
            .iter()
            .any(|e| matches!(e, Event::SpacesChanged(ListDiff::Set { .. })))
    );
    drop(g);
    let _ = AuthState::Ready;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(space_avatar_arrives_as_rgba_set_diff);

async fn join_without_invite_is_not_a_password_error(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("ivy", "pw-ivy-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob2", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Private".into());
    req.room_alias_name = Some("gacast-private".into());
    req.preset = Some(RoomPreset::PrivateChat);
    bob.create_room(req).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "ivy", "pw-ivy-1").await;
    app.dispatch(Command::Join {
        address: format!("#gacast-private:{}", tb.server_name()),
    });
    app.wait_for("join refused", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::Join,
                    error: Some(_)
                }
            )
        })
    })
    .await;
    {
        let g = app.sink.lock();
        for e in &g.events {
            if let Event::OpFinished { error: Some(m), .. } = e {
                assert!(
                    !m.is("err.bad_credentials"),
                    "wrong wording: {}",
                    m.describe()
                );
            }
        }
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(join_without_invite_is_not_a_password_error);

async fn selecting_two_rooms_in_a_row_ends_on_the_last(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("rhea", "pw-rhea-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob2", "pw-bob-1").await;
    let mut rooms = Vec::new();
    for name in ["First", "Second"] {
        let mut req = CreateRoom::new();
        req.name = Some(name.into());
        req.preset = Some(RoomPreset::PublicChat);
        rooms.push(bob.create_room(req).await.unwrap());
    }
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "rhea", "pw-rhea-1").await;
    for (r, name) in rooms.iter().zip(["First", "Second"]) {
        app.dispatch(Command::Join {
            address: r.room_id().to_string(),
        });
        // Core allows one join at a time.
        app.wait_for("room listed", |l| {
            l.core.state().rooms.iter().any(|x| x.name == name)
        })
        .await;
    }
    let id_of = |name: &str| {
        app.sink
            .lock()
            .core
            .state()
            .rooms
            .iter()
            .find(|r| r.name == name)
            .unwrap()
            .id
            .clone()
    };
    let (a, b) = (id_of("First"), id_of("Second"));
    app.dispatch(Command::SelectRoom(a));
    app.dispatch(Command::SelectRoom(b.clone()));
    rooms[1]
        .send(RoomMessageEventContent::text_plain("for the second"))
        .await
        .unwrap();
    app.wait_for("second timeline", |l| {
        l.core.state().timeline.as_ref().is_some_and(|(r, items)| {
            *r == b
                && items
                    .iter()
                    .any(|i| i.body.text().is_some_and(|t| t == "for the second"))
        })
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(selecting_two_rooms_in_a_row_ends_on_the_last);
