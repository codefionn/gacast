#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Deactivating the account against real servers: a wrong password changes nothing, the right
//! one ends the account (login fails afterwards) and signs the app out. An OAuth account is
//! sent to its authorization server's deactivation page.
//!
//! Exclusions (Synapse only, Conduit has no OAuth):
//!
//! - `an_oauth_account_is_sent_to_the_deactivation_page`: OAuth

use gacast_core::{AuthState, Command, DeactivateStep, Event, Message, PendingOp, SignIn};
use gacast_testbed::{ServerKind, Stack, Testbed};
use matrix_sdk::Client;
use tempfile::tempdir;
use url::Url;
use zeroize::Zeroizing;

mod common;
use common::*;

const PW: &str = "Deactivate-pw-1";

fn deactivate(password: &str, erase: bool) -> Command {
    Command::DeactivateAccount {
        password: Zeroizing::new(password.to_owned()),
        erase,
    }
}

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

async fn a_password_account_deactivates_and_signs_out(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("dora", PW)
        .await
        .expect("register");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "dora", PW).await;
    assert_eq!(
        app.sink.lock().core.state().accounts[0].sign_in,
        SignIn::Password
    );

    // The wrong password leaves the account alone.
    app.dispatch(Command::AskDeactivate);
    app.dispatch(deactivate("not-the-password", true));
    app.wait_for("the refusal", |l| {
        l.core
            .state()
            .error_of(PendingOp::DeactivateAccount)
            .is_some()
    })
    .await;
    assert_eq!(
        app.sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::DeactivateAccount),
        Some(&Message::new("err.wrong_password"))
    );
    assert_eq!(
        app.sink.lock().core.state().deactivate,
        DeactivateStep::Asking
    );
    assert!(can_log_in(&tb, "dora", PW).await);

    // The right one ends it, erasing its messages, and the app signs out.
    app.dispatch(deactivate(PW, true));
    app.wait_for("the sign-out", |l| {
        l.events.iter().any(|e| matches!(e, Event::SignedOut(_)))
    })
    .await;
    {
        let g = app.sink.lock();
        let s = g.core.state();
        assert!(s.accounts.is_empty());
        assert_eq!(s.deactivate, DeactivateStep::Idle);
        assert_eq!(s.error_of(PendingOp::DeactivateAccount), None);
    }
    assert!(!can_log_in(&tb, "dora", PW).await, "the account is gone");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_password_account_deactivates_and_signs_out);

async fn an_oauth_account_is_sent_to_the_deactivation_page(_kind: ServerKind) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    tb.mas_register_user("erin", PW).await.expect("mas user");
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
        .complete(url, "erin", PW)
        .await
        .expect("oauth sign-in");
    app.wait_for("ready", |l| l.core.state().auth == AuthState::Ready)
        .await;

    // The homeserver does not own the account, so core sends no password deactivation.
    assert_eq!(app.sink.lock().core.dispatch(deactivate(PW, false)), None);
    app.dispatch(Command::AskDeactivate);
    app.dispatch(Command::ManageDeactivate);
    app.wait_for("the page", |l| {
        matches!(l.core.state().deactivate, DeactivateStep::Managed { .. })
            && !l
                .core
                .state()
                .pending
                .contains(&PendingOp::DeactivateAccount)
    })
    .await;
    let DeactivateStep::Managed { url } = app.sink.lock().core.state().deactivate.clone() else {
        unreachable!()
    };
    let url = Url::parse(&url).unwrap();
    assert!(
        url.query_pairs()
            .any(|(k, v)| k == "action" && v == "org.matrix.account_deactivate"),
        "{url}"
    );
    // Nothing was deactivated: the session still works.
    assert_eq!(app.sink.lock().core.state().auth, AuthState::Ready);
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .error_of(PendingOp::DeactivateAccount)
            .is_none()
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    an_oauth_account_is_sent_to_the_deactivation_page,
    needs = [Capability::OAuth]
);
