#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Threads through `MatrixService`, on Synapse and Conduit: threaded replies leave the main
//! timeline, the root carries the summary, the thread opens as its own timeline, a send from
//! it is an `m.thread` reply with the in-reply-to fallback, reading it sends a threaded
//! receipt, and the room lists its threads.
//!
//! Exclusions (the tests that exist only for Synapse):
//! - `the_thread_list_names_the_rooms_threads`: `Capability::ThreadList` (Conduit answers
//!   `/threads` with no threads)
//! - `the_thread_list_pages_to_its_end`: `Capability::ThreadList`, for the same reason
//! - `reading_a_thread_sends_a_threaded_receipt`: `Capability::ThreadedReceipts` (Conduit
//!   drops the receipt's `thread_id` and moves the room's unthreaded receipt instead)

use gacast_core::{Command, Event, EventId, RoomId, SendState, ThreadsPaging, TimelineItem};
use gacast_testbed::{ServerKind, Testbed};
use matrix_sdk::config::SyncSettings;
use matrix_sdk::ruma::{
    OwnedEventId, OwnedUserId, UserId,
    api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
    events::{
        receipt::{ReceiptThread, ReceiptType},
        relation::Thread,
        room::message::{Relation, RoomMessageEventContent},
    },
};
use tempfile::tempdir;

mod common;
use common::*;

fn thread_items(l: &Log) -> Vec<TimelineItem> {
    l.core
        .state()
        .thread
        .as_ref()
        .map(|t| t.items.clone())
        .unwrap_or_default()
}

/// Alice's public read receipt in `thread`, as Bob's client sees it after a sync.
async fn alice_receipt(
    bob_room: &matrix_sdk::Room,
    alice: &UserId,
    thread: &ReceiptThread,
) -> Option<OwnedEventId> {
    // A short poll: the loop that calls this waits for the receipt, not each sync.
    let settings = SyncSettings::default().timeout(std::time::Duration::from_millis(250));
    bob_room.client().sync_once(settings).await.unwrap();
    bob_room
        .load_user_receipt(ReceiptType::Read, thread, alice)
        .await
        .unwrap()
        .map(|(id, _)| id)
}

fn thread_text(l: &Log, text: &str) -> Option<TimelineItem> {
    thread_items(l)
        .into_iter()
        .find(|i| i.body.text().is_some_and(|t| t == text))
}

/// Bob's public room with a thread he started: the root and one reply in it. Alice is in the
/// room with it open. Returns the room, the root and Bob's view of the room.
async fn thread_room(
    tb: &Testbed,
    server: ServerKind,
    alice: &App,
) -> (RoomId, OwnedEventId, matrix_sdk::Room) {
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    // Bob is a bare SDK client: he starts the thread, and reads back what Alice sent.
    let bob = other_client(tb, "bob", "pw-bob-1").await;
    let mut req = CreateRoom::new();
    req.name = Some("Threads".into());
    req.preset = Some(RoomPreset::PublicChat);
    let bob_room = bob.create_room(req).await.unwrap();
    let root_id: OwnedEventId = bob_room
        .send(RoomMessageEventContent::text_plain("the root"))
        .await
        .unwrap()
        .response
        .event_id;
    let mut in_thread = RoomMessageEventContent::text_plain("bob in thread");
    in_thread.relates_to = Some(Relation::Thread(Thread::plain(
        root_id.clone(),
        root_id.clone(),
    )));
    bob_room.send(in_thread).await.unwrap();

    alice.login(tb, "alice", "pw-alice-1").await;
    let room = RoomId::new(bob_room.room_id().as_str()).unwrap();
    alice.dispatch(Command::Join {
        address: room.to_string(),
    });
    alice
        .wait_for("alice has the room", |l| {
            l.core.state().rooms.iter().any(|r| r.id == room)
        })
        .await;
    alice.dispatch(Command::SelectRoom(room.clone()));
    (room, root_id, bob_room)
}

async fn threads_leave_the_main_timeline_and_open_on_their_own(server: ServerKind) {
    let tb = testbed(server).await;
    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    let (room, root_id, bob_room) = thread_room(&tb, server, &alice).await;
    let bob_id = bob_room.client().user_id().unwrap().to_string();
    let root = EventId::new(root_id.as_str()).unwrap();

    // The root shows with its summary; the reply stays out of the main timeline.
    alice
        .wait_for("the root carries the thread summary", |l| {
            text_item(l, "the root").is_some_and(|i| {
                i.thread.as_ref().is_some_and(|t| {
                    t.replies == 1
                        && t.latest.as_ref().is_some_and(|q| {
                            q.body.text() == Some("bob in thread") && q.sender.as_str() == bob_id
                        })
                })
            })
        })
        .await;
    assert!(text_item(&alice.sink.lock(), "bob in thread").is_none());

    // The thread opens as its own timeline with the root and Bob's reply.
    alice.dispatch(Command::OpenThread {
        room: room.clone(),
        root: root.clone(),
    });
    alice
        .wait_for("the thread shows its reply", |l| {
            thread_text(l, "bob in thread").is_some()
        })
        .await;

    // Alice answers in the thread.
    alice.dispatch(Command::SendThreadReply {
        room: room.clone(),
        root: root.clone(),
        body: "alice in thread".into(),
        mentions: Vec::new(),
        spoiler: false,
    });
    alice
        .wait_for("alice's thread reply is sent", |l| {
            thread_text(l, "alice in thread")
                .is_some_and(|i| i.send_state == SendState::Sent && i.event_id.is_some())
        })
        .await;
    let sent = thread_text(&alice.sink.lock(), "alice in thread")
        .and_then(|i| i.event_id)
        .unwrap();

    // What the server has: an `m.thread` relation to the root with the in-reply-to fallback.
    let sent_id = OwnedEventId::try_from(sent.as_str()).unwrap();
    let event = bob_room.event(&sent_id, None).await.unwrap();
    let json: serde_json::Value = event.raw().deserialize_as().unwrap();
    let relates = &json["content"]["m.relates_to"];
    assert_eq!(relates["rel_type"], "m.thread", "{json}");
    assert_eq!(relates["event_id"], root_id.as_str(), "{json}");
    assert_eq!(relates["is_falling_back"], true, "{json}");
    assert!(
        relates["m.in_reply_to"]["event_id"].is_string(),
        "no in-reply-to fallback: {json}"
    );

    // The main timeline still has no reply, and the summary counts both.
    alice
        .wait_for("the summary counts alice's reply", |l| {
            text_item(l, "the root").is_some_and(|i| {
                i.thread.as_ref().is_some_and(|t| {
                    t.replies == 2
                        && t.latest
                            .as_ref()
                            .is_some_and(|q| q.body.text() == Some("alice in thread"))
                })
            })
        })
        .await;
    assert!(text_item(&alice.sink.lock(), "alice in thread").is_none());

    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(threads_leave_the_main_timeline_and_open_on_their_own);

/// Reading a thread sends a threaded receipt on its newest message, and the room's own
/// receipts stay where they were.
async fn reading_a_thread_sends_a_threaded_receipt(server: ServerKind) {
    let tb = testbed(server).await;
    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    let (room, root_id, bob_room) = thread_room(&tb, server, &alice).await;
    let root = EventId::new(root_id.as_str()).unwrap();
    alice
        .wait_for("the root shows", |l| text_item(l, "the root").is_some())
        .await;
    alice.dispatch(Command::OpenThread {
        room: room.clone(),
        root: root.clone(),
    });
    alice
        .wait_for("the thread shows its reply", |l| {
            thread_text(l, "bob in thread").is_some_and(|i| i.event_id.is_some())
        })
        .await;
    let newest = thread_text(&alice.sink.lock(), "bob in thread")
        .and_then(|i| i.event_id)
        .unwrap();
    let newest = OwnedEventId::try_from(newest.as_str()).unwrap();
    let alice_id: OwnedUserId = format!(
        "@alice:{}",
        bob_room.client().user_id().unwrap().server_name()
    )
    .try_into()
    .unwrap();
    let unthreaded = alice_receipt(&bob_room, &alice_id, &ReceiptThread::Unthreaded).await;
    let main = alice_receipt(&bob_room, &alice_id, &ReceiptThread::Main).await;
    alice.dispatch(Command::MarkThreadRead {
        room: room.clone(),
        root,
        up_to: None,
        private: false,
    });
    let in_thread = ReceiptThread::Thread(root_id.clone());
    let mut seen = None;
    for _ in 0..40 {
        seen = alice_receipt(&bob_room, &alice_id, &in_thread).await;
        if seen.as_ref() == Some(&newest) {
            break;
        }
    }
    assert_eq!(seen, Some(newest), "bob sees alice's threaded receipt");
    assert_eq!(
        alice_receipt(&bob_room, &alice_id, &ReceiptThread::Unthreaded).await,
        unthreaded,
        "the unthreaded receipt stays"
    );
    assert_eq!(
        alice_receipt(&bob_room, &alice_id, &ReceiptThread::Main).await,
        main,
        "the main timeline's receipt stays"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    reading_a_thread_sends_a_threaded_receipt,
    needs = [Capability::ThreadedReceipts]
);

/// A thread send that fails shows as failed in the thread, and its retry sends it into the
/// thread once Alice is back in the room.
async fn a_failed_thread_send_is_retried_into_the_thread(server: ServerKind) {
    let tb = testbed(server).await;
    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    let (room, root_id, _bob_room) = thread_room(&tb, server, &alice).await;
    let root = EventId::new(root_id.as_str()).unwrap();
    alice
        .wait_for("the root shows", |l| text_item(l, "the root").is_some())
        .await;
    alice.dispatch(Command::OpenThread {
        room: room.clone(),
        root: root.clone(),
    });
    alice
        .wait_for("the thread shows its reply", |l| {
            thread_text(l, "bob in thread").is_some()
        })
        .await;

    // Alice leaves from a second device, so the send from the thread is refused.
    let other = matrix_sdk::Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .unwrap();
    other
        .matrix_auth()
        .login_username("alice", "pw-alice-1")
        .send()
        .await
        .unwrap();
    other.sync_once(Default::default()).await.unwrap();
    let sdk_room = matrix_sdk::ruma::RoomId::parse(room.as_str()).unwrap();
    other
        .get_room(&sdk_room)
        .expect("room")
        .leave()
        .await
        .unwrap();
    alice
        .wait_for("room gone", |l| {
            !l.core.state().rooms.iter().any(|r| r.id == room)
        })
        .await;
    alice.dispatch(Command::SendThreadReply {
        room: room.clone(),
        root: root.clone(),
        body: "lost in thread".into(),
        mentions: Vec::new(),
        spoiler: false,
    });
    alice
        .wait_for("the failed send shows in the thread", |l| {
            thread_text(l, "lost in thread")
                .is_some_and(|i| matches!(i.send_state, SendState::Failed(_)))
        })
        .await;
    let failed = thread_text(&alice.sink.lock(), "lost in thread").unwrap();

    // Back in the room, the retry goes into the thread.
    other.join_room_by_id(&sdk_room).await.unwrap();
    alice
        .wait_for("room back", |l| {
            l.core.state().rooms.iter().any(|r| r.id == room)
        })
        .await;
    alice.dispatch(Command::RetrySend {
        room: room.clone(),
        item: failed.id.clone(),
    });
    alice
        .wait_for("the retry is sent in the thread", |l| {
            thread_text(l, "lost in thread")
                .is_some_and(|i| i.send_state == SendState::Sent && i.event_id.is_some())
        })
        .await;
    assert!(text_item(&alice.sink.lock(), "lost in thread").is_none());
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_failed_thread_send_is_retried_into_the_thread);

/// Opening thread A, then B, then A again before B is built shows A's messages: the open
/// thread sends its items again instead of leaving core with an empty list.
async fn reopening_a_thread_quickly_shows_its_messages(server: ServerKind) {
    let tb = testbed(server).await;
    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    let (room, root_id, bob_room) = thread_room(&tb, server, &alice).await;
    let a = EventId::new(root_id.as_str()).unwrap();
    bob_room
        .send(RoomMessageEventContent::text_plain("the other root"))
        .await
        .unwrap();
    alice
        .wait_for("both roots show", |l| {
            text_item(l, "the root").is_some() && text_item(l, "the other root").is_some()
        })
        .await;
    let b = text_item(&alice.sink.lock(), "the other root")
        .and_then(|i| i.event_id)
        .unwrap();
    let open = |root: &EventId| Command::OpenThread {
        room: room.clone(),
        root: root.clone(),
    };
    alice.dispatch(open(&a));
    alice
        .wait_for("thread A shows its reply", |l| {
            thread_text(l, "bob in thread").is_some()
        })
        .await;
    alice.dispatch(open(&b));
    alice.dispatch(open(&a));
    alice
        .wait_for("thread A shows its reply again", |l| {
            l.core.state().thread.as_ref().is_some_and(|t| t.root == a)
                && thread_text(l, "bob in thread").is_some()
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(reopening_a_thread_quickly_shows_its_messages);

async fn the_thread_list_names_the_rooms_threads(server: ServerKind) {
    let tb = testbed(server).await;
    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    let (room, root_id, _bob_room) = thread_room(&tb, server, &alice).await;
    let root = EventId::new(root_id.as_str()).unwrap();
    alice
        .wait_for("the room is open", |l| text_item(l, "the root").is_some())
        .await;
    alice.dispatch(Command::OpenThreads { room: room.clone() });
    alice
        .wait_for("the thread list has the thread", |l| {
            l.events.iter().any(|e| {
                matches!(e, Event::ThreadsChanged { threads, .. }
                    if threads.iter().any(|t| t.root == root && t.replies >= 1))
            })
        })
        .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    the_thread_list_names_the_rooms_threads,
    needs = [Capability::ThreadList]
);

/// More threads than Synapse lists in one `/threads` page (5 by default): the list loads a
/// page at a time on request until the server has no more.
async fn the_thread_list_pages_to_its_end(server: ServerKind) {
    const THREADS: usize = 12;
    let tb = testbed(server).await;
    let dir = tempdir().unwrap();
    let alice = App::start(dir.path());
    let (room, root_id, bob_room) = thread_room(&tb, server, &alice).await;
    let mut roots = vec![EventId::new(root_id.as_str()).unwrap()];
    for n in 1..THREADS {
        let root: OwnedEventId = bob_room
            .send(RoomMessageEventContent::text_plain(format!("root {n}")))
            .await
            .unwrap()
            .response
            .event_id;
        let mut reply = RoomMessageEventContent::text_plain(format!("reply {n}"));
        reply.relates_to = Some(Relation::Thread(Thread::plain(root.clone(), root.clone())));
        bob_room.send(reply).await.unwrap();
        roots.push(EventId::new(root.as_str()).unwrap());
    }
    // The newest root: "the root" itself may be older than the first page of the room.
    alice
        .wait_for("the room is open", |l| {
            text_item(l, &format!("root {}", THREADS - 1)).is_some()
        })
        .await;
    alice.dispatch(Command::OpenThreads { room: room.clone() });
    alice
        .wait_for("the first page is in", |l| {
            let s = l.core.state();
            s.threads.is_some() && s.threads_paging != ThreadsPaging::Loading
        })
        .await;
    {
        let g = alice.sink.lock();
        let s = g.core.state();
        let first = s.threads.as_ref().map_or(0, |(_, rows)| rows.len());
        assert!(
            first < THREADS,
            "one page holds {first} of {THREADS} threads"
        );
        assert_eq!(s.threads_paging, ThreadsPaging::More);
    }
    let listed = |l: &Log| {
        l.core
            .state()
            .threads
            .as_ref()
            .map_or(0, |(_, rows)| rows.len())
    };
    let mut pages = 1;
    while alice.sink.lock().core.state().threads_paging != ThreadsPaging::End {
        let before = listed(&alice.sink.lock());
        alice.dispatch(Command::LoadMoreThreads { room: room.clone() });
        assert_eq!(
            alice.sink.lock().core.state().threads_paging,
            ThreadsPaging::Loading,
            "core shows the page loading at once"
        );
        alice
            .wait_for("the next page is in", |l| {
                let paging = l.core.state().threads_paging;
                paging == ThreadsPaging::End
                    || (paging == ThreadsPaging::More && listed(l) > before)
            })
            .await;
        pages += 1;
        assert!(pages <= THREADS, "the list never ends");
    }
    assert!(pages > 1, "the threads came in more than one page");
    alice
        .wait_for("every thread is listed", |l| {
            l.core
                .state()
                .threads
                .as_ref()
                .is_some_and(|(_, rows)| roots.iter().all(|r| rows.iter().any(|t| t.root == *r)))
        })
        .await;
    // At the end, asking again sends nothing.
    alice.dispatch(Command::LoadMoreThreads { room: room.clone() });
    assert_eq!(
        alice.sink.lock().core.state().threads_paging,
        ThreadsPaging::End
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    the_thread_list_pages_to_its_end,
    needs = [Capability::ThreadList]
);
