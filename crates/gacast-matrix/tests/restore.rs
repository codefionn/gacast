use gacast_core::{AuthState, Command, Event, NewRoom, SyncState};
use tempfile::tempdir;

use gacast_testbed::ServerKind;

mod common;
use common::*;

async fn session_blob_restores_without_new_login(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("frank", "pw-frank-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();

    let blob = {
        let app = App::start(dir.path());
        app.login(&tb, "frank", "pw-frank-1").await;
        app.dispatch(Command::CreateRoom(NewRoom::space("Persisted")));
        app.wait_for("space", |l| {
            l.core.state().spaces.iter().any(|s| s.name == "Persisted")
        })
        .await;
        let g = app.sink.lock();
        g.blobs[0].1.clone()
        // app is dropped here: the service and its client go away.
    };
    // Let the old service wind down so the store is free.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let app = App::start(dir.path());
    app.handle.restore(blob.clone(), secrets(PASSPHRASE));
    app.wait_for("restored", |l| l.core.state().auth == AuthState::Ready)
        .await;
    app.wait_for("syncing", |l| l.core.state().sync == SyncState::Syncing)
        .await;
    {
        let g = app.sink.lock();
        assert!(g.blobs.is_empty(), "restore must not create a new session");
        assert_eq!(
            g.core.state().accounts[0].id.as_str(),
            format!("@frank:{}", tb.server_name())
        );
    }
    // The cached space shows up, and the session still works on the server.
    app.wait_for("cached space", |l| {
        l.core.state().spaces.iter().any(|s| s.name == "Persisted")
    })
    .await;
    app.dispatch(Command::CreateRoom(NewRoom::space("After restore")));
    app.wait_for("new space", |l| {
        l.core
            .state()
            .spaces
            .iter()
            .any(|s| s.name == "After restore")
    })
    .await;

    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(session_blob_restores_without_new_login);

async fn restore_with_wrong_passphrase_or_garbage_fails_cleanly(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("gina", "pw-gina-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let blob = {
        let app = App::start(dir.path());
        app.login(&tb, "gina", "pw-gina-1").await;
        let g = app.sink.lock();
        g.blobs[0].1.clone()
    };
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let app = App::start_with(dir.path(), "another-passphrase");
    app.handle.restore(blob, secrets("another-passphrase"));
    app.wait_for("failure", |l| {
        l.events.iter().any(|e| matches!(e, Event::AuthFailed(_)))
    })
    .await;
    assert!(app.sink.lock().core.state().accounts.is_empty());

    app.handle.restore(
        gacast_matrix::SessionBlob::from_string("not json".into()),
        secrets(PASSPHRASE),
    );
    app.wait_for("second failure", |l| {
        l.events
            .iter()
            .filter(|e| matches!(e, Event::AuthFailed(_)))
            .count()
            == 2
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(restore_with_wrong_passphrase_or_garbage_fails_cleanly);

async fn restore_works_while_the_server_is_down(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("hank", "pw-hank-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let blob = {
        let app = App::start(dir.path());
        app.login(&tb, "hank", "pw-hank-1").await;
        app.dispatch(Command::CreateRoom(NewRoom::space("Offline")));
        app.wait_for("space", |l| {
            l.core.state().spaces.iter().any(|s| s.name == "Offline")
        })
        .await;
        let g = app.sink.lock();
        g.blobs[0].1.clone()
    };
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    tb.shutdown().await.unwrap();

    let app = App::start(dir.path());
    app.handle.restore(blob, secrets(PASSPHRASE));
    app.wait_for("restored offline", |l| {
        l.core.state().auth == AuthState::Ready
    })
    .await;
    app.wait_for("cached space", |l| {
        l.core.state().spaces.iter().any(|s| s.name == "Offline")
    })
    .await;
    let g = app.sink.lock();
    assert!(!g.events.iter().any(|e| matches!(e, Event::AuthFailed(_))));
}

gacast_testbed::server_matrix!(restore_works_while_the_server_is_down);

async fn blob_is_handed_over_before_signed_in_and_not_on_failure(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("nell", "pw-nell-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.dispatch(Command::Login {
        homeserver: tb.homeserver_url().to_string(),
        username: "nell".into(),
        password: "wrong".into(),
    });
    app.wait_for("failure", |l| {
        l.events.iter().any(|e| matches!(e, Event::AuthFailed(_)))
    })
    .await;
    assert!(
        app.sink.lock().blobs.is_empty(),
        "no blob after a failed sign-in"
    );

    app.login(&tb, "nell", "pw-nell-1").await;
    // The blob comes first, so it is there as soon as core is signed in.
    assert_eq!(app.sink.lock().blobs.len(), 1);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(blob_is_handed_over_before_signed_in_and_not_on_failure);
