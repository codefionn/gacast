#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Room key export and import through `MatrixService`, on Synapse and Conduit.
//!
//! No exclusions: export and import are client-side (the SDK encrypts the file), so every
//! test runs on both servers.

use gacast_core::{
    Command, CrossSigning, KeyDirection, Message, MessageTrust, NewRoom, PendingOp, Selection,
    SendState, TimelineBody,
};
use tempfile::tempdir;
use zeroize::Zeroizing;

use gacast_testbed::ServerKind;

mod common;
use common::*;

const PW: &str = "pw-alice-1";
const KEY_PASS: &str = "correct horse battery staple";

async fn login_ready(app: &App, tb: &gacast_testbed::Testbed, user: &str, pw: &str) {
    app.login(tb, user, pw).await;
    app.wait_for("cross-signing", |l| {
        l.core.state().trust.cross_signing == CrossSigning::Ready
    })
    .await;
}

fn pass(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.to_owned())
}

/// Runs an import of `path` with `passphrase` and returns why it failed, or `None`.
async fn import(app: &App, path: &std::path::Path, passphrase: &str) -> Option<Message> {
    app.dispatch(Command::OpenKeyDialog(KeyDirection::Import));
    app.dispatch(Command::ImportRoomKeys {
        path: path.to_path_buf(),
        passphrase: pass(passphrase),
    });
    app.wait_for("import ended", |l| {
        !l.core.state().pending.contains(&PendingOp::ImportRoomKeys)
    })
    .await;
    app.sink
        .lock()
        .core
        .state()
        .error_of(PendingOp::ImportRoomKeys)
        .cloned()
}

async fn a_fresh_session_imports_the_exported_keys_and_reads_old_messages(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", PW)
        .await
        .unwrap();
    let (d1, d2, files) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    let alice1 = App::start(d1.path());
    login_ready(&alice1, &tb, "alice", PW).await;

    alice1.dispatch(Command::CreateRoom(NewRoom::room("history", None)));
    alice1
        .wait_for("room created", |l| {
            !l.core.state().pending.contains(&PendingOp::CreateRoom)
                && matches!(l.core.state().selection, Selection::Room(_))
        })
        .await;
    let room = selected_room(&alice1);
    // A message sent before the client knows the room is encrypted goes out in the clear,
    // and then there is no key to export.
    alice1
        .wait_for("encryption known", |l| {
            open_items(l).iter().any(|i| {
                matches!(&i.body, TimelineBody::Notice(m) if m.id() == "timeline.notice.encrypted")
            })
        })
        .await;
    alice1.dispatch(Command::SendText {
        room: room.clone(),
        body: "before the export".into(),
    });
    alice1
        .wait_for("sent", |l| {
            text_item(l, "before the export").is_some_and(|i| i.send_state == SendState::Sent)
        })
        .await;
    let trust = text_item(&alice1.sink.lock(), "before the export")
        .unwrap()
        .trust;
    assert!(
        matches!(trust, MessageTrust::Encrypted | MessageTrust::Unverified(_)),
        "sent without encryption: {trust:?}"
    );

    // The app makes the file before the adapter writes it.
    let file = files.path().join("alice-keys.txt");
    std::fs::File::create(&file).unwrap();
    alice1.dispatch(Command::OpenKeyDialog(KeyDirection::Export));
    alice1.dispatch(Command::ExportRoomKeys {
        path: file.clone(),
        passphrase: pass(KEY_PASS),
    });
    alice1
        .wait_for("export ended", |l| {
            !l.core.state().pending.contains(&PendingOp::ExportRoomKeys)
        })
        .await;
    assert_eq!(
        alice1
            .sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::ExportRoomKeys),
        None
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.starts_with("-----BEGIN MEGOLM SESSION DATA-----"),
        "{text}"
    );
    assert!(!text.contains("before the export"));
    // The first session goes away, so the second gets the key from the file alone.
    drop(alice1);

    let alice2 = App::start(d2.path());
    login_ready(&alice2, &tb, "alice", PW).await;
    alice2
        .wait_for("room listed", |l| {
            l.core.state().rooms.iter().any(|r| r.id == room)
        })
        .await;
    alice2.dispatch(Command::SelectRoom(room));
    // Without the file the old message cannot be read.
    alice2
        .wait_for_within("old message undecryptable", 60, |l| {
            open_items(l)
                .iter()
                .any(|i| i.body == TimelineBody::Encrypted)
        })
        .await;
    assert!(text_item(&alice2.sink.lock(), "before the export").is_none());

    // A wrong passphrase and a file that is no export get their own messages.
    assert_eq!(
        import(&alice2, &file, "not the passphrase").await,
        Some(Message::new("keys.wrong_passphrase"))
    );
    let bad = files.path().join("bad.txt");
    std::fs::write(&bad, "hello").unwrap();
    assert_eq!(
        import(&alice2, &bad, KEY_PASS).await,
        Some(Message::new("keys.bad_file"))
    );
    let missing = files.path().join("missing.txt");
    assert_eq!(
        import(&alice2, &missing, KEY_PASS).await.map(|m| m.id()),
        Some("keys.unreadable")
    );

    assert_eq!(import(&alice2, &file, KEY_PASS).await, None);
    let step = alice2.sink.lock().core.state().keys.step.clone();
    match step {
        gacast_core::KeyStep::Imported { imported, total } => {
            assert!(imported >= 1 && total >= imported, "{imported} of {total}");
        }
        other => panic!("no count after the import: {other:?}"),
    }
    alice2
        .wait_for_within("old message decrypted", 60, |l| {
            text_item(l, "before the export").is_some()
        })
        .await;
    // Importing the same file again finds nothing new.
    assert_eq!(import(&alice2, &file, KEY_PASS).await, None);
    assert!(matches!(
        alice2.sink.lock().core.state().keys.step,
        gacast_core::KeyStep::Imported { imported: 0, .. }
    ));
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_fresh_session_imports_the_exported_keys_and_reads_old_messages);
