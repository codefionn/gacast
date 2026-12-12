#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Room previews, reactions, replies, edits, deletes, attachments and the directory search
//! through `MatrixService`, on Synapse and Conduit.
//!
//! No exclusions: every test runs on both servers.

use gacast_core::{
    Command, Event, ItemOpKind, MediaState, PendingOp, RoomId, SaveState, SendState, TimelineBody,
    TimelineItem, UserId,
};
use gacast_matrix::MatrixConfig;
use gacast_testbed::ServerKind;
use matrix_sdk::ruma::api::client::room::{
    Visibility,
    create_room::v3::{Request as CreateRoom, RoomPreset},
};
use tempfile::tempdir;

mod common;
use common::*;

async fn wait_op(app: &App, op: PendingOp) {
    app.wait_for("op finished", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::OpFinished { op: o, error: None } if *o == op))
    })
    .await;
}

/// Alice and Bob in an encrypted DM that both have open.
async fn dm(tb: &gacast_testbed::Testbed, alice: &App, bob: &App) -> RoomId {
    alice.login(tb, "alice", "pw-alice-1").await;
    bob.login(tb, "bob", "pw-bob-1").await;
    alice.dispatch(Command::CreateDm {
        user: UserId::new(format!("@bob:{}", tb.server_name())).unwrap(),
    });
    wait_op(alice, PendingOp::CreateDm).await;
    let room = selected_room(alice);
    alice
        .wait_for("alice dm listed encrypted", |l| {
            l.core
                .state()
                .rooms
                .iter()
                .any(|r| r.id == room && r.encrypted && r.is_dm)
        })
        .await;
    bob.dispatch(Command::Join {
        address: room.to_string(),
    });
    // The invite lists the room before the join is through. A timeline opened on the invite
    // can miss what arrives after the join, so wait for the joined room, as dm_between does.
    bob.wait_for("bob joined the dm", |l| {
        l.core
            .state()
            .rooms
            .iter()
            .any(|r| r.id == room && !r.is_invited())
    })
    .await;
    bob.dispatch(Command::SelectRoom(room.clone()));
    bob.wait_for("bob timeline open", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::TimelineChanged { .. }))
    })
    .await;
    room
}

async fn register_both(tb: &gacast_testbed::Testbed, server: ServerKind) {
    for (user, pw) in [("alice", "pw-alice-1"), ("bob", "pw-bob-1")] {
        tb.homeserver(server)
            .unwrap()
            .register_user(user, pw)
            .await
            .unwrap();
    }
}

/// Sends `body` as `app` and waits until the server has it. Returns the sent item.
async fn send(app: &App, room: &RoomId, body: &str) -> TimelineItem {
    app.dispatch(Command::SendText {
        room: room.clone(),
        body: body.to_owned(),
    });
    let sent = |l: &Log| {
        text_item(l, body).filter(|i| i.send_state == SendState::Sent && i.event_id.is_some())
    };
    app.wait_for("the message is sent", |l| sent(l).is_some())
        .await;
    sent(&app.sink.lock()).unwrap()
}

fn item_op_done(l: &Log, kind: ItemOpKind) -> bool {
    l.events
        .iter()
        .any(|e| matches!(e, Event::ItemOpFinished { kind: k, error: None, .. } if *k == kind))
}

async fn reactions_replies_edits_and_deletes_reach_the_other_side(server: ServerKind) {
    let tb = testbed(server).await;
    register_both(&tb, server).await;
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    let room = dm(&tb, &alice, &bob).await;
    let alice_id = UserId::new(format!("@alice:{}", tb.server_name())).unwrap();
    let bob_id = UserId::new(format!("@bob:{}", tb.server_name())).unwrap();

    let first = send(&alice, &room, "first").await;
    assert!(first.can_edit, "an own sent text can be edited");
    bob.wait_for("bob got it", |l| text_item(l, "first").is_some())
        .await;

    // The room list of both shows the message, decrypted, with who sent it.
    let preview_is = |l: &Log, text: &str, own: bool| {
        l.core.state().rooms.iter().any(|r| {
            r.id == room
                && r.preview.as_ref().is_some_and(|p| {
                    p.own == own && p.sender == alice_id && p.body.text().is_some_and(|t| t == text)
                })
        })
    };
    bob.wait_for("bob's list previews the message", |l| {
        preview_is(l, "first", false)
    })
    .await;
    alice
        .wait_for("alice's list previews her message", |l| {
            preview_is(l, "first", true)
        })
        .await;

    // Bob reacts. He sees his reaction at once, Alice sees it as his.
    let bobs = text_item(&bob.sink.lock(), "first").unwrap();
    assert!(!bobs.can_edit, "someone else's message cannot be edited");
    bob.dispatch(Command::ToggleReaction {
        room: room.clone(),
        item: bobs.id.clone(),
        key: "👍".into(),
    });
    assert!(bob.sink.lock().core.state().item_ops.contains_key(&bobs.id));
    bob.wait_for("bob sees his reaction", |l| {
        text_item(l, "first").is_some_and(|i| {
            i.reactions
                .iter()
                .any(|r| r.key == "👍" && r.own && r.count == 1)
        })
    })
    .await;
    bob.wait_for("the reaction is queued", |l| {
        item_op_done(l, ItemOpKind::React) && l.core.state().item_ops.is_empty()
    })
    .await;
    alice
        .wait_for("alice sees bob's reaction", |l| {
            text_item(l, "first").is_some_and(|i| {
                i.reactions
                    .iter()
                    .any(|r| r.key == "👍" && !r.own && r.senders == [bob_id.clone()])
            })
        })
        .await;
    // Alice adds the same one: two people, and now it is hers too.
    alice.dispatch(Command::ToggleReaction {
        room: room.clone(),
        item: first.id.clone(),
        key: "👍".into(),
    });
    bob.wait_for("bob sees two", |l| {
        text_item(l, "first")
            .is_some_and(|i| i.reactions.iter().any(|r| r.key == "👍" && r.count == 2))
    })
    .await;
    // Bob takes his back, once the server has it.
    bob.dispatch(Command::ToggleReaction {
        room: room.clone(),
        item: bobs.id.clone(),
        key: "👍".into(),
    });
    alice
        .wait_for("alice sees only her own", |l| {
            text_item(l, "first").is_some_and(|i| {
                i.reactions
                    .iter()
                    .all(|r| r.key == "👍" && r.own && r.count == 1)
                    && i.reactions.len() == 1
            })
        })
        .await;

    // Bob answers. Alice sees whom and what he answered.
    bob.dispatch(Command::SendReply {
        room: room.clone(),
        to: bobs.event_id.clone().unwrap(),
        body: "an answer".into(),
    });
    alice
        .wait_for("alice sees the answer with its quote", |l| {
            text_item(l, "an answer").is_some_and(|i| {
                i.reply_to.as_ref().is_some_and(|r| {
                    Some(&r.event_id) == first.event_id.as_ref()
                        && r.quoted.as_ref().is_some_and(|q| {
                            q.sender == alice_id && q.body.text().is_some_and(|t| t == "first")
                        })
                })
            })
        })
        .await;

    // Alice edits. Both show the new text, marked as edited.
    alice.dispatch(Command::EditMessage {
        room: room.clone(),
        item: first.id.clone(),
        body: "first, fixed".into(),
    });
    for (who, app) in [("alice", &alice), ("bob", &bob)] {
        app.wait_for(&format!("{who} sees the edit"), |l| {
            text_item(l, "first, fixed").is_some_and(|i| i.edited)
                && text_item(l, "first").is_none()
        })
        .await;
    }
    alice
        .wait_for("the edit is queued", |l| item_op_done(l, ItemOpKind::Edit))
        .await;
    // The preview follows the newest message, which is Bob's answer.
    alice
        .wait_for("alice's list previews the answer", |l| {
            l.core.state().rooms.iter().any(|r| {
                r.id == room
                    && r.preview
                        .as_ref()
                        .is_some_and(|p| !p.own && p.body.text().is_some_and(|t| t == "an answer"))
            })
        })
        .await;

    // Alice deletes. Both show a deleted message in its place.
    alice.dispatch(Command::DeleteMessage {
        room: room.clone(),
        item: first.id.clone(),
    });
    let deleted = |l: &Log| {
        open_items(l).iter().any(|i| {
            i.sender == alice_id
                && matches!(&i.body, TimelineBody::Other(m) if m.id() == "timeline.kind.deleted")
        }) && text_item(l, "first, fixed").is_none()
    };
    for (who, app) in [("alice", &alice), ("bob", &bob)] {
        app.wait_for(&format!("{who} sees it deleted"), deleted)
            .await;
    }
    alice
        .wait_for("the delete is queued", |l| {
            item_op_done(l, ItemOpKind::Delete)
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(reactions_replies_edits_and_deletes_reach_the_other_side);

fn png(width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 40, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

async fn a_picture_and_a_file_are_sent_encrypted_shown_and_saved(server: ServerKind) {
    let tb = testbed(server).await;
    register_both(&tb, server).await;
    let (da, db, files, downloads) = (
        tempdir().unwrap(),
        tempdir().unwrap(),
        tempdir().unwrap(),
        tempdir().unwrap(),
    );
    let alice = App::start(da.path());
    let bob = App::start_config(
        db.path(),
        PASSPHRASE,
        MatrixConfig::default().downloads(downloads.path()),
    );
    let room = dm(&tb, &alice, &bob).await;

    let picture = files.path().join("dot.png");
    std::fs::write(&picture, png(6, 4)).unwrap();
    let notes = files.path().join("notes.txt");
    std::fs::write(&notes, b"the notes of the meeting").unwrap();

    alice.dispatch(Command::SendFile {
        room: room.clone(),
        path: picture,
        thread: None,
        spoiler: false,
    });
    assert!(
        alice
            .sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::SendFile)
    );
    wait_op(&alice, PendingOp::SendFile).await;
    let image_of = |l: &Log| {
        open_items(l).into_iter().find_map(|i| match &i.body {
            TimelineBody::Image(a) if a.name == "dot.png" => Some((i.clone(), a.clone())),
            _ => None,
        })
    };
    // Alice sees her picture while it uploads and once it is sent.
    alice
        .wait_for("alice's picture is sent", |l| {
            image_of(l).is_some_and(|(i, _)| i.own && i.send_state == SendState::Sent)
        })
        .await;
    bob.wait_for("bob got the picture", |l| image_of(l).is_some())
        .await;
    let (_, attachment) = image_of(&bob.sink.lock()).unwrap();
    assert_eq!((attachment.width, attachment.height), (Some(6), Some(4)));
    assert_eq!(attachment.mime.as_deref(), Some("image/png"));
    let media = attachment.media.clone().expect("the picture has media");

    // The room is encrypted, so what the server stores is not a PNG: fetching it without the
    // key gives bytes the decoder cannot read.
    let bare = other_client(&tb, "carol", "pw-carol-1").await;
    let request = matrix_sdk::media::MediaRequestParameters {
        source: matrix_sdk::ruma::events::room::MediaSource::Plain(media.as_str().into()),
        format: matrix_sdk::media::MediaFormat::File,
    };
    let stored = bare
        .media()
        .get_media_content(&request, false)
        .await
        .expect("the server has the media");
    assert!(
        image::load_from_memory(&stored).is_err(),
        "the stored media is a readable picture"
    );

    // Bob loads the pixels: decrypted and decoded.
    bob.dispatch(Command::LoadMedia {
        room: room.clone(),
        media: media.clone(),
    });
    assert_eq!(
        bob.sink.lock().core.state().media.get(&media),
        Some(&MediaState::Loading)
    );
    bob.wait_for("bob has the pixels", |l| {
        matches!(l.core.state().media.get(&media), Some(MediaState::Ready(_)))
    })
    .await;
    {
        let g = bob.sink.lock();
        let Some(MediaState::Ready(pixels)) = g.core.state().media.get(&media) else {
            unreachable!()
        };
        assert_eq!((pixels.width, pixels.height), (6, 4));
        assert_eq!(&pixels.rgba[..4], &[200, 30, 40, 255]);
    }

    // A plain file arrives as a file and saves to the downloads folder, decrypted.
    alice.dispatch(Command::SendFile {
        room: room.clone(),
        path: notes,
        thread: None,
        spoiler: false,
    });
    let file_of = |l: &Log| {
        open_items(l).into_iter().find_map(|i| match &i.body {
            TimelineBody::File(a) if a.name == "notes.txt" => Some((i.clone(), a.clone())),
            _ => None,
        })
    };
    bob.wait_for("bob got the file", |l| file_of(l).is_some())
        .await;
    let (item, attachment) = file_of(&bob.sink.lock()).unwrap();
    assert_eq!(attachment.size, Some(24));
    bob.dispatch(Command::SaveAttachment {
        room: room.clone(),
        item: item.id.clone(),
    });
    assert_eq!(
        bob.sink.lock().core.state().saves.get(&item.id),
        Some(&SaveState::Saving)
    );
    bob.wait_for("the file is saved", |l| {
        matches!(
            l.core.state().saves.get(&item.id),
            Some(SaveState::Saved(_) | SaveState::Failed(_))
        )
    })
    .await;
    let saved = match bob.sink.lock().core.state().saves.get(&item.id).cloned() {
        Some(SaveState::Saved(path)) => path,
        other => panic!("not saved: {other:?}"),
    };
    assert_eq!(
        std::path::Path::new(&saved),
        downloads.path().join("notes.txt")
    );
    assert_eq!(std::fs::read(&saved).unwrap(), b"the notes of the meeting");
    // A second save keeps the first file.
    bob.dispatch(Command::SaveAttachment {
        room: room.clone(),
        item: item.id.clone(),
    });
    bob.wait_for("the second copy is saved", |l| {
        matches!(
            l.core.state().saves.get(&item.id),
            Some(SaveState::Saved(p)) if *p != saved
        )
    })
    .await;
    assert!(downloads.path().join("notes (1).txt").exists());

    // Alice has no downloads folder: saving says so and writes nothing.
    let (mine, _) = file_of(&alice.sink.lock()).unwrap();
    alice.dispatch(Command::SaveAttachment {
        room: room.clone(),
        item: mine.id.clone(),
    });
    alice
        .wait_for("alice's save failed", |l| {
            matches!(
                l.core.state().saves.get(&mine.id),
                Some(SaveState::Failed(m)) if m.id() == "err.no_download_dir"
            )
        })
        .await;

    // A file that is not there fails the send with a message, and nothing is queued.
    alice.dispatch(Command::SendFile {
        room: room.clone(),
        path: files.path().join("missing.bin"),
        thread: None,
        spoiler: false,
    });
    alice
        .wait_for("the missing file is reported", |l| {
            l.core
                .state()
                .errors
                .get(&PendingOp::SendFile)
                .is_some_and(|m| m.id() == "err.attach_read")
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_picture_and_a_file_are_sent_encrypted_shown_and_saved);

// Relies on the testbed's `room_list_publication_rules: [{action: allow}]`.
async fn explore_search_finds_rooms_by_name(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    for (name, alias) in [("Rust Lounge", "rust-lounge"), ("Gardening", "gardening")] {
        let mut req = CreateRoom::new();
        req.name = Some(name.into());
        req.room_alias_name = Some(alias.into());
        req.visibility = Visibility::Public;
        req.preset = Some(RoomPreset::PublicChat);
        bob.create_room(req).await.unwrap();
    }
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    let names = |l: &Log| -> Vec<String> {
        l.core
            .state()
            .explore
            .rooms
            .iter()
            .filter_map(|r| r.name.clone())
            .collect()
    };
    let search = |term: &str| Command::SearchExplore {
        term: term.to_owned(),
        server: None,
    };
    // Synapse fills its directory in the background, so ask until the room shows up.
    for _ in 0..30 {
        app.dispatch(search("rust"));
        {
            let g = app.sink.lock();
            assert!(!g.core.state().explore.loaded);
            assert!(g.core.state().pending.contains(&PendingOp::SearchExplore));
        }
        app.wait_for("search answered", |l| {
            l.core.state().explore.loaded
                && !l.core.state().pending.contains(&PendingOp::SearchExplore)
        })
        .await;
        if !names(&app.sink.lock()).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    assert_eq!(names(&app.sink.lock()), ["Rust Lounge"]);
    assert_eq!(app.sink.lock().core.state().explore.term, "rust");

    // A term nothing matches gives an empty, loaded list and no error.
    app.dispatch(search("no-such-room-anywhere"));
    app.wait_for("empty answer", |l| {
        l.core.state().explore.loaded && !l.core.state().pending.contains(&PendingOp::SearchExplore)
    })
    .await;
    {
        let g = app.sink.lock();
        assert!(names(&g).is_empty());
        assert!(
            !g.core
                .state()
                .errors
                .contains_key(&PendingOp::SearchExplore)
        );
    }

    // An empty term lists the whole directory again.
    app.dispatch(search(""));
    app.wait_for("both rooms listed", |l| {
        let n = names(l);
        l.core.state().explore.loaded
            && n.contains(&"Rust Lounge".to_owned())
            && n.contains(&"Gardening".to_owned())
    })
    .await;

    // A server name that is no server name fails with a message and an empty list.
    app.dispatch(Command::SearchExplore {
        term: "rust".into(),
        server: Some("not a server".into()),
    });
    app.wait_for("bad server reported", |l| {
        l.core
            .state()
            .errors
            .get(&PendingOp::SearchExplore)
            .is_some_and(|m| m.id() == "err.bad_server_name")
    })
    .await;
    assert!(app.sink.lock().core.state().explore.loaded);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(explore_search_finds_rooms_by_name);
