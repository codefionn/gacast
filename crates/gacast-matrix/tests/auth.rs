use gacast_core::{AuthState, Command, Event, NewRoom, PendingOp, SyncState};
use tempfile::tempdir;

use gacast_testbed::ServerKind;

mod common;
use common::*;

async fn register_then_log_in(server: ServerKind) {
    let tb = testbed(server).await;
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.dispatch(Command::register(
        tb.homeserver_url().to_string(),
        "carol",
        "pw-carol-1",
    ));
    // Pending shows in the same call, before the adapter answers.
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::Register)
    );
    app.wait_for("signed in", |l| l.core.state().auth == AuthState::Ready)
        .await;
    app.wait_for("op finished", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::Register,
                    error: None
                }
            )
        })
    })
    .await;
    {
        let g = app.sink.lock();
        let acc = &g.core.state().accounts[0];
        assert_eq!(acc.id.as_str(), format!("@carol:{}", tb.server_name()));
        assert!(g.core.state().pending.is_empty());
        assert_eq!(g.blobs.len(), 1, "one session handed to the app");
    }
    app.wait_for("syncing", |l| l.core.state().sync == SyncState::Syncing)
        .await;

    // A different app instance logs in with the same credentials.
    let dir2 = tempdir().unwrap();
    let app2 = App::start(dir2.path());
    app2.login(&tb, "carol", "pw-carol-1").await;
    assert_eq!(
        app2.sink.lock().core.state().accounts[0].id.as_str(),
        format!("@carol:{}", tb.server_name())
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(register_then_log_in);

async fn wrong_password_and_unreachable_server_fail_cleanly(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("dave", "right-password-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.dispatch(Command::Login {
        homeserver: tb.homeserver_url().to_string(),
        username: "dave".into(),
        password: "wrong-password".into(),
    });
    app.wait_for("auth failed", |l| {
        matches!(
            l.core.state().auth,
            AuthState::SignedOut { error: Some(_), .. }
        )
    })
    .await;
    {
        let g = app.sink.lock();
        let AuthState::SignedOut { pending, error } = &g.core.state().auth else {
            panic!("expected signed out");
        };
        assert!(!pending);
        assert_eq!(
            error.as_ref(),
            Some(&gacast_core::Message::new("err.bad_credentials"))
        );
        assert!(g.core.state().pending.is_empty());
        assert!(g.blobs.is_empty());
    }
    // No store directory is left behind by the failed attempt.
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

    // The server is gone: an error, not a panic.
    app.dispatch(Command::Login {
        homeserver: "http://127.0.0.1:1".into(),
        username: "dave".into(),
        password: "right-password-1".into(),
    });
    app.wait_for("second failure", |l| {
        l.events
            .iter()
            .filter(|e| matches!(e, Event::AuthFailed(_)))
            .count()
            == 2
    })
    .await;

    // The right password still works afterwards.
    app.login(&tb, "dave", "right-password-1").await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(wrong_password_and_unreachable_server_fail_cleanly);

async fn commands_without_account_report_errors(_server: ServerKind) {
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.dispatch(Command::CreateRoom(NewRoom::space("x")));
    app.wait_for("create space finished", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::CreateRoom,
                    error: Some(_)
                }
            )
        })
    })
    .await;
    app.dispatch(Command::Join {
        address: "#a:b.test".into(),
    });
    app.wait_for("join finished", |l| {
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
    assert!(app.sink.lock().core.state().pending.is_empty());
}

gacast_testbed::server_matrix!(commands_without_account_report_errors);

async fn sign_out_reports_signed_out(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("erin", "pw-erin-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "erin", "pw-erin-1").await;
    let asked = std::time::Instant::now();
    app.dispatch(Command::SignOut);
    app.wait_for("signed out", |l| {
        l.events.iter().any(|e| matches!(e, Event::SignedOut(_)))
    })
    .await;
    // The SDK keeps the client of a synced account for good, so sign-out waits its second for
    // the client and removes the store anyway. It never waits longer, and the store is gone.
    assert!(
        asked.elapsed() < std::time::Duration::from_secs(3),
        "sign-out took {:?}",
        asked.elapsed()
    );
    // Where open files cannot be removed (Windows), a store the SDK still holds goes on the
    // removal list instead, and the next start removes it. Nothing else may stay.
    let listed =
        std::fs::read_to_string(dir.path().join("remove-at-start.txt")).unwrap_or_default();
    let left: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("erin") && !listed.lines().any(|l| l == n))
        .collect();
    assert!(left.is_empty(), "a store directory is left: {left:?}");
    {
        let g = app.sink.lock();
        assert!(g.core.state().accounts.is_empty());
        assert!(matches!(g.core.state().auth, AuthState::SignedOut { .. }));
    }
    // The access token is dead on the server.
    app.login(&tb, "erin", "pw-erin-1").await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(sign_out_reports_signed_out);

/// The app's shutdown stops the sync before it returns, so the runtime that goes next has no
/// sync left to stop. Without this the stop ran while the runtime shut down, and the SDK's
/// state store panicked on a write that could not run.
async fn shutdown_ends_the_account_before_it_returns(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("fay", "pw-fay-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "fay", "pw-fay-1").await;
    assert!(app.handle.rtc().await.is_ok(), "the account is active");
    let handle = app.handle.clone();
    let stopped =
        tokio::task::spawn_blocking(move || handle.shutdown(std::time::Duration::from_secs(60)))
            .await
            .unwrap();
    assert!(stopped, "the adapter answered");
    assert!(
        app.handle.rtc().await.is_err(),
        "no account is active after the shutdown"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(shutdown_ends_the_account_before_it_returns);
