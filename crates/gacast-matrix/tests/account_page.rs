#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! The Account page against real servers: the password change of each kind of sign-in and the
//! download of the account's data.
//!
//! Exclusions (Synapse only, Conduit has no OAuth and no OIDC provider):
//!
//! - `an_sso_account_confirms_in_the_browser_and_cancel_stops_the_change`: SynapseSso
//! - `an_oauth_account_is_sent_to_its_authorization_server`: OAuth

use std::time::Duration;

use gacast_core::{
    AuthState, Command, DataExport, Event, LoginMethod, PasswordStep, PendingOp, SignIn,
};
use gacast_testbed::{
    ServerKind, Stack, Testbed,
    stacks::{DEX_EMAIL, DEX_PASSWORD, DEX_USERNAME},
};
use matrix_sdk::Client;
use serde_json::Value;
use tempfile::tempdir;
use url::Url;
use zeroize::Zeroizing;

mod common;
use common::*;

const OLD: &str = "Old-pw-for-tests-1";
const NEW: &str = "New-pw-for-tests-2";

fn change(current: Option<&str>, new: &str) -> Command {
    Command::ChangePassword {
        current: current.map(|c| Zeroizing::new(c.to_owned())),
        new: Zeroizing::new(new.to_owned()),
    }
}

/// Whether the server takes `pw` for `user`, asked by a client of its own.
async fn can_log_in(tb: &Testbed, user: &str, pw: &str) -> bool {
    let c = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .expect("client");
    c.matrix_auth()
        .login_username(user, pw)
        .send()
        .await
        .is_ok()
}

fn sign_in_of(app: &App) -> SignIn {
    app.sink.lock().core.state().accounts[0].sign_in
}

async fn password_step(app: &App, what: &str, want: impl Fn(&PasswordStep) -> bool) {
    app.wait_for(what, |l| want(&l.core.state().password)).await;
}

async fn a_password_account_changes_its_password_with_the_old_one(server: ServerKind) {
    let tb = testbed(server).await;
    // A second session, to see that the change leaves it signed in.
    let other = other_client(&tb, "alice", OLD).await;
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", OLD).await;
    assert_eq!(sign_in_of(&app), SignIn::Password);

    // The wrong old password changes nothing and says so.
    app.dispatch(change(Some("not-the-password"), NEW));
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::ChangePassword),
        "pending shows before the server answers"
    );
    app.wait_for("the refusal", |l| {
        l.core.state().error_of(PendingOp::ChangePassword).is_some()
    })
    .await;
    {
        let g = app.sink.lock();
        let s = g.core.state();
        assert_eq!(
            s.error_of(PendingOp::ChangePassword),
            Some(&gacast_core::Message::new("err.wrong_password"))
        );
        assert_eq!(s.password, PasswordStep::Idle);
        assert!(s.pending.is_empty());
    }
    assert!(!can_log_in(&tb, "alice", NEW).await);

    app.dispatch(change(Some(OLD), NEW));
    password_step(&app, "the change", |p| *p == PasswordStep::Changed).await;
    assert_eq!(
        app.sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::ChangePassword),
        None
    );
    assert!(can_log_in(&tb, "alice", NEW).await);
    assert!(!can_log_in(&tb, "alice", OLD).await);
    // Neither this session nor the other one was signed out.
    other.whoami().await.expect("the other session stays");
    assert_eq!(app.sink.lock().core.state().auth, AuthState::Ready);
    assert!(
        !app.sink.lock().events.iter().any(|e| matches!(
            e,
            Event::SessionEnded { .. } | Event::PasswordBrowserUrl { .. }
        )),
        "no session ended and no browser was needed"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_password_account_changes_its_password_with_the_old_one);

/// The page the adapter wants opened for the password change.
async fn password_page(app: &App) -> Url {
    password_step(app, "the browser page", |p| {
        matches!(p, PasswordStep::Browser { .. })
    })
    .await;
    match &app.sink.lock().core.state().password {
        PasswordStep::Browser { url } => Url::parse(url).unwrap(),
        other => panic!("{other:?}"),
    }
}

async fn an_sso_account_confirms_in_the_browser_and_cancel_stops_the_change(_kind: ServerKind) {
    let tb = Testbed::start(Stack::SynapseSso).await.expect("start sso");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    let server = tb.homeserver_url().to_string();
    app.dispatch(Command::DiscoverServer {
        server: server.clone(),
    });
    app.wait_for("the sign-in methods", |l| {
        matches!(l.core.state().auth, AuthState::Choose { .. })
    })
    .await;
    let provider = match &app.sink.lock().core.state().auth {
        AuthState::Choose { methods, .. } => methods
            .iter()
            .find_map(|m| match m {
                LoginMethod::Sso { providers } => Some(providers[0].id.clone()),
                _ => None,
            })
            .expect("an sso method"),
        other => panic!("{other:?}"),
    };
    app.dispatch(Command::LoginSso {
        flow: 0,
        server,
        provider: Some(provider),
    });
    app.wait_for("the sign-in page", |l| {
        matches!(l.core.state().auth, AuthState::WaitingForBrowser { .. })
    })
    .await;
    let url = match &app.sink.lock().core.state().auth {
        AuthState::WaitingForBrowser { url, .. } => Url::parse(url).unwrap(),
        other => panic!("{other:?}"),
    };
    let dex = || tb.browser().unwrap().with_provider("Dex");
    dex()
        .complete(url, DEX_EMAIL, DEX_PASSWORD)
        .await
        .expect("sso sign-in");
    app.wait_for("ready", |l| l.core.state().auth == AuthState::Ready)
        .await;
    assert_eq!(sign_in_of(&app), SignIn::Sso);
    assert!(
        app.sink.lock().blobs[0].1.as_str().contains("\"sso\":true"),
        "the stored session remembers the sign-in"
    );
    // The account has no password yet.
    assert!(!can_log_in(&tb, DEX_USERNAME, NEW).await);

    // Stop waiting: the confirmation alone sets no password, because nobody repeats the
    // request.
    app.dispatch(change(None, NEW));
    let page = password_page(&app).await;
    assert!(
        page.path().ends_with("/auth/m.login.sso/fallback/web"),
        "{page}"
    );
    assert!(page.query_pairs().any(|(k, _)| k == "session"), "{page}");
    app.dispatch(Command::CancelPasswordChange);
    assert_eq!(app.sink.lock().core.state().password, PasswordStep::Idle);
    dex()
        .complete_page(page, DEX_EMAIL, DEX_PASSWORD)
        .await
        .expect("confirm after the cancel");
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(!can_log_in(&tb, DEX_USERNAME, NEW).await);
    assert_eq!(app.sink.lock().core.state().password, PasswordStep::Idle);

    // The change goes through once the user confirmed with the provider.
    app.dispatch(change(None, NEW));
    let page = password_page(&app).await;
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::ChangePassword),
        "still pending while the browser is open"
    );
    let outcome = dex()
        .complete_page(page, DEX_EMAIL, DEX_PASSWORD)
        .await
        .expect("confirm");
    assert!(!outcome.delivered, "the flow ends on the homeserver's page");
    password_step(&app, "the change", |p| *p == PasswordStep::Changed).await;
    assert!(can_log_in(&tb, DEX_USERNAME, NEW).await);
    assert_eq!(app.sink.lock().core.state().auth, AuthState::Ready);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    an_sso_account_confirms_in_the_browser_and_cancel_stops_the_change,
    needs = [Capability::SynapseSso]
);

async fn an_oauth_account_is_sent_to_its_authorization_server(_kind: ServerKind) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    tb.mas_register_user("bob", OLD).await.expect("mas user");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.dispatch(Command::DiscoverServer {
        server: tb.homeserver_url().to_string(),
    });
    app.wait_for("the sign-in methods", |l| {
        matches!(l.core.state().auth, AuthState::Choose { .. })
    })
    .await;
    app.dispatch(Command::LoginOAuth {
        flow: 0,
        server: tb.homeserver_url().to_string(),
        register: false,
    });
    app.wait_for("the sign-in page", |l| {
        matches!(l.core.state().auth, AuthState::WaitingForBrowser { .. })
    })
    .await;
    let url = match &app.sink.lock().core.state().auth {
        AuthState::WaitingForBrowser { url, .. } => Url::parse(url).unwrap(),
        other => panic!("{other:?}"),
    };
    tb.browser()
        .unwrap()
        .complete(url, "bob", OLD)
        .await
        .expect("oauth sign-in");
    app.wait_for("ready", |l| l.core.state().auth == AuthState::Ready)
        .await;
    assert_eq!(sign_in_of(&app), SignIn::OAuth);

    // The homeserver does not own the password, so core sends it nothing.
    assert_eq!(app.sink.lock().core.dispatch(change(Some(OLD), NEW)), None);
    assert_eq!(app.sink.lock().core.dispatch(change(None, NEW)), None);

    app.dispatch(Command::ManagePassword);
    password_step(&app, "the account page", |p| {
        matches!(p, PasswordStep::Managed { .. })
    })
    .await;
    app.wait_for("the op ends", |l| l.core.state().pending.is_empty())
        .await;
    let page = match &app.sink.lock().core.state().password {
        PasswordStep::Managed { url } => Url::parse(url).unwrap(),
        other => panic!("{other:?}"),
    };
    let mas = tb.mas_url().unwrap();
    assert_eq!(page.origin(), mas.origin(), "{page}");
    assert!(
        page.query_pairs()
            .any(|(k, v)| k == "action" && v == "org.matrix.profile"),
        "{page}"
    );
    assert_eq!(
        app.sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::ChangePassword),
        None
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    an_oauth_account_is_sent_to_its_authorization_server,
    needs = [Capability::OAuth]
);

fn has_text(log: &Log, text: &str) -> bool {
    log.core
        .state()
        .timeline
        .as_ref()
        .is_some_and(|(_, items)| {
            items
                .iter()
                .any(|i| i.body.text().is_some_and(|t| t == text))
        })
}

/// Starts a download the way the app does: core first, then the file, then the adapter.
fn start_download(app: &App, path: &std::path::Path) {
    assert_eq!(
        app.sink.lock().core.dispatch(Command::ExportData),
        Some(Command::ExportData)
    );
    std::fs::File::create(path).unwrap();
    app.handle.export_data(path);
}

async fn the_download_holds_the_account_and_what_the_user_sent(server: ServerKind) {
    let tb = testbed(server).await;
    let hs = tb.homeserver(server).unwrap();
    hs.register_user("alice", OLD).await.unwrap();
    hs.register_user("bob", OLD).await.unwrap();
    let url = tb.homeserver_url().to_string();
    let (dir_a, dir_b) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(dir_a.path());
    let bob = App::start(dir_b.path());
    login_ready_at(&alice, &url, "alice", OLD).await;
    login_ready_at(&bob, &url, "bob", OLD).await;
    let alice_id = format!("@alice:{}", tb.server_name());
    let bob_id = format!("@bob:{}", tb.server_name());

    // An encrypted DM with a message from each side.
    let room = dm_between(&alice, &bob, &bob_id).await;
    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: "alice wrote this".into(),
    });
    bob.wait_for("alice's message", |l| has_text(l, "alice wrote this"))
        .await;
    bob.dispatch(Command::SendText {
        room: room.clone(),
        body: "bob wrote this".into(),
    });
    alice
        .wait_for("bob's message", |l| has_text(l, "bob wrote this"))
        .await;

    let out = tempdir().unwrap();
    let path = out.path().join("export.json");
    start_download(&alice, &path);
    alice
        .wait_for("the download", |l| {
            matches!(l.core.state().export, DataExport::Done { .. })
                && l.core.state().pending.is_empty()
        })
        .await;
    {
        let g = alice.sink.lock();
        assert_eq!(
            g.core.state().export,
            DataExport::Done {
                path: path.to_string_lossy().into_owned()
            }
        );
        assert_eq!(g.core.state().error_of(PendingOp::ExportData), None);
        let progress: Vec<(u32, u32)> = g
            .events
            .iter()
            .filter_map(|e| match e {
                Event::ExportProgress { done, total } => Some((*done, *total)),
                _ => None,
            })
            .collect();
        let total = progress[0].1;
        assert!(total >= 1, "{progress:?}");
        assert_eq!(progress.first(), Some(&(0, total)));
        assert_eq!(progress.last(), Some(&(total, total)));
    }

    let text = std::fs::read_to_string(&path).unwrap();
    let doc: Value = serde_json::from_str(&text).expect("the download is one JSON document");
    assert_eq!(doc["format"], "gacast-export");
    assert_eq!(doc["version"], 1);
    assert_eq!(doc["account"]["user_id"], alice_id.as_str());
    assert_eq!(doc["account"]["homeserver"], url.as_str());
    let device = doc["account"]["device_id"].as_str().expect("a device id");
    let sessions = doc["sessions"].as_array().expect("sessions");
    assert!(
        sessions.iter().any(|s| s["device_id"] == device),
        "this session is listed: {sessions:?}"
    );
    // The server keeps the DM list as account data.
    let direct = &doc["account_data"]["m.direct"];
    assert!(
        direct[bob_id.as_str()]
            .as_array()
            .is_some_and(|rooms| rooms.iter().any(|r| r == room.as_str())),
        "{}",
        doc["account_data"]
    );

    let rooms = doc["rooms"].as_array().expect("rooms");
    let dm = rooms
        .iter()
        .find(|r| r["room_id"] == room.as_str())
        .expect("the dm is in the download");
    assert_eq!(dm["encrypted"], true);
    assert_eq!(dm["direct"], true);
    let sent = dm["sent_events"].as_array().expect("events");
    let message = sent
        .iter()
        .find(|e| e["type"] == "m.room.message")
        .expect("alice's message, decrypted");
    assert_eq!(message["content"]["body"], "alice wrote this");
    assert_eq!(message["encrypted"], true);
    assert!(message.get("undecrypted").is_none());
    assert!(
        message["event_id"]
            .as_str()
            .is_some_and(|id| id.starts_with('$'))
    );
    // Oldest first: alice made the room before she wrote to it.
    assert_eq!(sent[0]["type"], "m.room.create");
    // Nothing of what bob sent is in alice's download.
    assert!(!text.contains("bob wrote this"));
    assert!(
        rooms
            .iter()
            .flat_map(|r| r["sent_events"].as_array().into_iter().flatten())
            .all(|e| e.get("sender").is_none()),
        "every event is alice's, so none names its sender"
    );
    // No token and no key leaves the session this way.
    {
        let g = alice.sink.lock();
        let blob = g.blobs.last().unwrap().1.as_str().to_owned();
        let stored: Value = serde_json::from_str(&blob).unwrap();
        let token = stored["session"]["access_token"].as_str().unwrap();
        assert!(!text.contains(token));
    }

    // A cancelled download leaves no file and no result.
    let second = out.path().join("second.json");
    start_download(&alice, &second);
    alice.dispatch(Command::CancelExport);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!second.exists(), "the cancelled download removed its file");
    {
        let g = alice.sink.lock();
        assert_eq!(g.core.state().export, DataExport::Idle);
        assert!(g.core.state().pending.is_empty());
    }
    // The first file is untouched.
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(the_download_holds_the_account_and_what_the_user_sent);

async fn a_download_without_an_account_fails_and_removes_its_file(_server: ServerKind) {
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    let path = dir.path().join("export.json");
    std::fs::File::create(&path).unwrap();
    app.handle.export_data(&path);
    app.wait_for("the failure", |l| {
        l.events.iter().any(|e| {
            matches!(
                e,
                Event::OpFinished {
                    op: PendingOp::ExportData,
                    error: Some(_)
                }
            )
        })
    })
    .await;
    assert!(!path.exists());
    // Sent as a plain command the download has no file, and says so.
    app.handle.send(Command::ExportData);
    app.wait_for("the second failure", |l| {
        l.events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::OpFinished {
                        op: PendingOp::ExportData,
                        error: Some(_)
                    }
                )
            })
            .count()
            == 2
    })
    .await;
}

gacast_testbed::server_matrix!(a_download_without_an_account_fails_and_removes_its_file);
