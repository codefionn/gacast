#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! The emails and phone numbers of the account against real servers.
//!
//! Every server lists an account without any (`GET /account/3pid`) and answers a request for
//! an email link. The testbed runs no mail sink, so the test goes up to the server's answer to
//! `requestToken` and checks that it reaches core: a refusal keeps the address step, a link
//! that went out moves to it. The answers seen so far:
//!
//! - Synapse: 400 `M_THREEPID_MEDIUM_NOT_SUPPORTED`, "Adding an email to your account is
//!   disabled on this server" (no email sending configured).
//! - Conduit v0.10.15: 403 `M_THREEPID_DENIED`, third-party identifiers are unsupported.
//!
//! The link step (`/account/3pid/add` with password UIA) cannot be reached without a mail;
//! core and UI tests cover it.
//!
//! Exclusions:
//!
//! - `a_listed_address_can_be_removed`: Synapse only. It links the address through Synapse's
//!   admin API (`PUT /_synapse/admin/v2/users`); Conduit has no way to link one.

use gacast_core::{Command, EmailStep, Medium, PendingOp, ThreePid};
use gacast_testbed::ServerKind;
use matrix_sdk::reqwest;
use serde_json::json;
use tempfile::tempdir;

mod common;
use common::*;

const PW: &str = "Threepid-pw-1";

async fn an_account_without_addresses_lists_none_and_asks_for_a_link(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("fay", PW)
        .await
        .expect("register");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "fay", PW).await;

    app.dispatch(Command::LoadThreePids);
    app.wait_for("the list", |l| {
        l.core.state().threepids.list.is_some()
            && !l.core.state().pending.contains(&PendingOp::LoadThreePids)
    })
    .await;
    assert_eq!(
        app.sink.lock().core.state().threepids.list,
        Some(Vec::new())
    );
    assert_eq!(
        app.sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::LoadThreePids),
        None
    );

    // No mail sink: the server's answer is recorded as it comes.
    app.dispatch(Command::RequestEmailToken {
        email: "fay@example.org".into(),
    });
    app.wait_for("the server's answer", |l| {
        !l.core.state().pending.contains(&PendingOp::AddEmail)
    })
    .await;
    let (step, error) = {
        let g = app.sink.lock();
        let s = g.core.state();
        (
            s.threepids.email.clone(),
            s.error_of(PendingOp::AddEmail).cloned(),
        )
    };
    eprintln!("requestToken on {server:?}: step {step:?}, error {error:?}");
    // The testbed sends no mail, so each server refuses in its own way, and the refusal keeps
    // the address step.
    let expected = match server {
        ServerKind::Synapse => "M_THREEPID_MEDIUM_NOT_SUPPORTED",
        ServerKind::Conduit => "M_THREEPID_DENIED",
    };
    let error = error.unwrap_or_else(|| panic!("{server:?} took the request for a link"));
    assert_eq!(error.id(), "err.external", "{error:?}");
    assert!(
        format!("{error:?}").contains(expected),
        "{server:?} answered {error:?}, not {expected}"
    );
    assert_eq!(step, EmailStep::Idle);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(an_account_without_addresses_lists_none_and_asks_for_a_link);

async fn a_listed_address_can_be_removed(server: ServerKind) {
    let tb = testbed(server).await;
    let hs = tb.homeserver(server).unwrap();
    let admin = hs.register_admin("root", PW).await.expect("admin");
    let user = hs.register_user("gus", PW).await.expect("register");
    // Link an email and a phone number the way an operator would.
    let url = tb
        .homeserver_url()
        .join(&format!("_synapse/admin/v2/users/{}", user.user_id))
        .unwrap();
    let r = reqwest::Client::new()
        .put(url)
        .bearer_auth(&admin.access_token)
        .header("content-type", "application/json")
        .body(
            json!({
                "threepids": [
                    {"medium": "email", "address": "gus@example.org"},
                    {"medium": "msisdn", "address": "4915112345678"},
                ]
            })
            .to_string(),
        )
        .send()
        .await
        .expect("admin call");
    assert!(
        r.status().is_success(),
        "{}",
        r.text().await.unwrap_or_default()
    );

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "gus", PW).await;
    app.dispatch(Command::LoadThreePids);
    app.wait_for("the list", |l| {
        l.core
            .state()
            .threepids
            .list
            .as_ref()
            .is_some_and(|v| v.len() == 2)
    })
    .await;
    let email = ThreePid {
        medium: Medium::Email,
        address: "gus@example.org".into(),
    };
    let phone = ThreePid {
        medium: Medium::Phone,
        address: "4915112345678".into(),
    };
    assert_eq!(
        app.sink.lock().core.state().threepids.list,
        Some(vec![email.clone(), phone.clone()])
    );

    app.dispatch(Command::RemoveThreePid(email));
    app.wait_for("the removal", |l| {
        l.core
            .state()
            .threepids
            .list
            .as_ref()
            .is_some_and(|v| v.len() == 1)
            && !l.core.state().pending.contains(&PendingOp::RemoveThreePid)
    })
    .await;
    assert_eq!(
        app.sink.lock().core.state().threepids.list,
        Some(vec![phone])
    );
    assert_eq!(
        app.sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::RemoveThreePid),
        None
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    a_listed_address_can_be_removed,
    needs = [Capability::LinkThreePid]
);
