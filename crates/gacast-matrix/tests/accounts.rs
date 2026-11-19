#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
use gacast_core::{AuthState, Command, Event, NewRoom, PendingOp};
use tempfile::tempdir;

use gacast_testbed::ServerKind;

mod common;
use common::*;

async fn command_right_after_signed_in_finds_the_client(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("ivy", "pw-ivy-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    // Dispatch in the same step that sees `SignedIn`.
    app.dispatch(Command::Login {
        homeserver: tb.homeserver_url().to_string(),
        username: "ivy".into(),
        password: "pw-ivy-1".into(),
    });
    loop {
        if app.sink.lock().core.state().auth == AuthState::Ready {
            break;
        }
        tokio::task::yield_now().await;
    }
    app.dispatch(Command::CreateRoom(NewRoom::space("Instant")));
    app.wait_for("created", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::CreateRoom,
                    ..
                }
            )
        })
    })
    .await;
    let g = app.sink.lock();
    assert!(
        g.events.iter().any(|e| matches!(
            e,
            Event::OpFinished {
                op: PendingOp::CreateRoom,
                error: None
            }
        )),
        "{:#?}",
        g.events
    );
    let signed_in = g
        .events
        .iter()
        .filter(|e| matches!(e, Event::SignedIn(_)))
        .count();
    assert_eq!(signed_in, 1, "one SignedIn per sign-in");
    drop(g);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(command_right_after_signed_in_finds_the_client);

async fn logging_in_twice_into_one_data_dir_works(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("jack", "pw-jack-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    {
        let app = App::start(dir.path());
        app.login(&tb, "jack", "pw-jack-1").await;
        // Dropped without SignOut: the old store stays on disk.
    }
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let app = App::start(dir.path());
    app.login(&tb, "jack", "pw-jack-1").await;
    assert!(
        !app.sink
            .lock()
            .events
            .iter()
            .any(|e| matches!(e, Event::AuthFailed(_)))
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(logging_in_twice_into_one_data_dir_works);

async fn accounts_with_different_passphrases_both_restore(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("kim", "pw-kim-1")
        .await
        .unwrap();
    tb.homeserver(server)
        .unwrap()
        .register_user("leo", "pw-leo-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let blobs = {
        let app = App::start(dir.path());
        for (user, pw, pass) in [
            ("kim", "pw-kim-1", "pass-kim"),
            ("leo", "pw-leo-1", "pass-leo"),
        ] {
            let before = app.sink.lock().blobs.len();
            app.handle.sign_in(
                Command::Login {
                    homeserver: tb.homeserver_url().to_string(),
                    username: user.into(),
                    password: pw.into(),
                },
                secrets(pass),
            );
            app.wait_for(user, |l| {
                l.blobs.len() > before && l.core.state().accounts.len() > before
            })
            .await;
        }
        let g = app.sink.lock();
        g.blobs.clone()
    };
    assert_eq!(blobs.len(), 2);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let app = App::start(dir.path());
    for (i, pass) in ["pass-kim", "pass-leo"].into_iter().enumerate() {
        app.handle.restore(blobs[i].1.clone(), secrets(pass));
        app.wait_for("restored", |l| l.core.state().accounts.len() == i + 1)
            .await;
    }
    assert!(
        !app.sink
            .lock()
            .events
            .iter()
            .any(|e| matches!(e, Event::AuthFailed(_)))
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(accounts_with_different_passphrases_both_restore);

fn sdk_dirs(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("sdk-"))
        .collect()
}

/// The SDK stores in `dir` that are not on the removal list. Where open files cannot be
/// removed (Windows), a store the SDK still holds stays until the next start, which removes
/// what the list names.
fn unlisted_sdk_dirs(dir: &std::path::Path) -> Vec<String> {
    let listed = std::fs::read_to_string(dir.join("remove-at-start.txt")).unwrap_or_default();
    sdk_dirs(dir)
        .into_iter()
        .filter(|n| !listed.lines().any(|l| l == n))
        .collect()
}

async fn logging_in_again_removes_the_previous_sdk_store(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("mona", "pw-mona-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    for n in 1..=2 {
        app.handle.sign_in(
            Command::Login {
                homeserver: tb.homeserver_url().to_string(),
                username: "mona".into(),
                password: "pw-mona-1".into(),
            },
            secrets(PASSPHRASE),
        );
        app.wait_for("login", |l| l.blobs.len() >= n).await;
        // The first SignedIn may come before the second login finishes.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    let start = std::time::Instant::now();
    while unlisted_sdk_dirs(dir.path()).len() > 1
        && start.elapsed() < std::time::Duration::from_secs(20)
    {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let dirs = unlisted_sdk_dirs(dir.path());
    assert_eq!(dirs.len(), 1, "only the new store stays: {dirs:?}");
    let blob = app.sink.lock().blobs[1].1.clone();
    assert!(
        blob.as_str().contains(&dirs[0]),
        "the kept store is the new session's"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(logging_in_again_removes_the_previous_sdk_store);
