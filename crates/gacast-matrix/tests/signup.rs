//! Creating an account through the homeserver's own registration: discovery of its flows,
//! an invite code, the terms, a confirmed email address, a stage on the fallback page in
//! the browser, and a server that takes no new accounts.
//!
//! Exclusions (Synapse only, Conduit's registration has the dummy and token stages only):
//!
//! - `the_terms_on_the_fallback_page_finish_the_registration`: SignupTerms
//! - `a_confirmed_email_finishes_the_registration`: SignupEmail
//! - `cancel_stops_a_registration_that_waits`: SignupEmail

use gacast_core::{
    AuthState, Command, Event, LoginMethod, PendingOp, Signup, SignupStage, SignupStep,
};
use gacast_matrix::MatrixConfig;
use gacast_testbed::{ServerKind, Stack, Testbed};
use tempfile::tempdir;
use url::Url;

mod common;
use common::*;

const PW: &str = "Sup3r-secret-pw";

async fn start(stack: Stack) -> Testbed {
    Testbed::start(stack)
        .await
        .unwrap_or_else(|e| panic!("start {stack:?}: {e}"))
}

/// Discovers `tb` and opens its registration form. Returns what the server asks for.
async fn open_form(app: &App, tb: &Testbed) -> Signup {
    app.dispatch(Command::DiscoverServer {
        server: tb.homeserver_url().to_string(),
    });
    app.wait_for("the sign-in methods", |l| {
        matches!(l.core.state().auth, AuthState::Choose { .. })
    })
    .await;
    app.dispatch(Command::OpenSignup);
    match &app.sink.lock().core.state().auth {
        AuthState::Register { signup, .. } => signup.clone(),
        other => panic!("no registration form: {other:?}"),
    }
}

fn register(
    tb: &Testbed,
    user: &str,
    token: Option<&str>,
    email: Option<&str>,
    accept_terms: bool,
) -> Command {
    Command::Register {
        homeserver: tb.homeserver_url().to_string(),
        username: user.to_owned(),
        password: PW.to_owned(),
        token: token.map(str::to_owned),
        email: email.map(str::to_owned),
        accept_terms,
        flow: 0,
    }
}

/// The id of the error the registration form shows once the running registration failed.
async fn form_error(app: &App) -> &'static str {
    app.wait_for("the form with an error", |l| {
        matches!(
            &l.core.state().auth,
            AuthState::Register {
                step: SignupStep::Form,
                error: Some(_),
                ..
            }
        ) && !l.core.state().pending.contains(&PendingOp::Register)
    })
    .await;
    match &app.sink.lock().core.state().auth {
        AuthState::Register { error: Some(e), .. } => e.id(),
        _ => unreachable!(),
    }
}

async fn signed_in_as(app: &App, user: &str, tb: &Testbed) {
    app.wait_for("signed in", |l| l.core.state().auth == AuthState::Ready)
        .await;
    app.wait_for("registration finished", |l| {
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
    let g = app.sink.lock();
    assert_eq!(
        g.core.state().accounts[0].id.as_str(),
        format!("@{user}:{}", tb.server_name())
    );
    assert_eq!(g.blobs.len(), 1, "one session handed to the app");
}

/// An open server lists the dummy stage, and a registration through the form signs in.
async fn an_open_server_registers_through_the_form(kind: ServerKind) {
    let tb = start(Testbed::server(kind)).await;
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    let signup = open_form(&app, &tb).await;
    assert_eq!(signup.flows, vec![vec![SignupStage::Dummy]]);
    // A name that is taken fails on the first request, before any stage.
    tb.homeserver(kind)
        .unwrap()
        .register_user("taken", PW)
        .await
        .unwrap();
    app.dispatch(register(&tb, "taken", None, None, false));
    assert_eq!(form_error(&app).await, "err.user_in_use");
    app.dispatch(register(&tb, "dora", None, None, false));
    signed_in_as(&app, "dora", &tb).await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(an_open_server_registers_through_the_form);

/// An invite-only server needs the code in every flow. A wrong code is refused with a
/// message of its own, and the form takes the right one next.
async fn an_invite_code_is_checked_and_then_registers(kind: ServerKind) {
    let tb = start(Testbed::invite_server(kind)).await;
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    let signup = open_form(&app, &tb).await;
    assert_eq!(
        signup.need(&SignupStage::Token),
        gacast_core::Need::Always,
        "{signup:?}"
    );
    // No code at all: the adapter says what is missing without guessing.
    app.dispatch(register(&tb, "erin", None, None, true));
    assert_eq!(form_error(&app).await, "signup.need_token");
    app.dispatch(register(&tb, "erin", Some("not-a-code"), None, true));
    assert_eq!(form_error(&app).await, "signup.bad_token");
    let code = tb.registration_token().await.unwrap();
    app.dispatch(register(&tb, "erin", Some(&code), None, true));
    signed_in_as(&app, "erin", &tb).await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(an_invite_code_is_checked_and_then_registers);

/// The server's terms show as policies, and the terms stage can also run on the fallback
/// page in the browser: the registration waits there until the page was submitted.
async fn the_terms_on_the_fallback_page_finish_the_registration(_kind: ServerKind) {
    let tb = start(Stack::SynapseInvite).await;
    let dir = tempdir().unwrap();
    let app = App::start_config(
        dir.path(),
        PASSPHRASE,
        MatrixConfig::default().signup_in_browser(&["m.login.terms"]),
    );
    let signup = open_form(&app, &tb).await;
    assert_eq!(signup.need(&SignupStage::Terms), gacast_core::Need::Always);
    assert_eq!(signup.policies.len(), 1, "{signup:?}");
    assert_eq!(signup.policies[0].name, "Terms of Service");
    assert!(signup.policies[0].url.contains("_matrix/consent"));

    let code = tb.registration_token().await.unwrap();
    app.dispatch(register(&tb, "fran", Some(&code), None, false));
    app.wait_for("the fallback page", |l| {
        matches!(
            l.core.state().auth,
            AuthState::Register {
                step: SignupStep::Browser { .. },
                ..
            }
        )
    })
    .await;
    let url = match &app.sink.lock().core.state().auth {
        AuthState::Register {
            step: SignupStep::Browser { url },
            ..
        } => Url::parse(url).unwrap(),
        _ => unreachable!(),
    };
    assert!(
        url.path().ends_with("/auth/m.login.terms/fallback/web"),
        "{url}"
    );
    // The registration waits for the page.
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    assert!(
        app.sink
            .lock()
            .core
            .state()
            .pending
            .contains(&PendingOp::Register)
    );
    tb.complete_fallback(&url).await.unwrap();
    signed_in_as(&app, "fran", &tb).await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    the_terms_on_the_fallback_page_finish_the_registration,
    needs = [Capability::SignupTerms]
);

/// A server that confirms email addresses mails a link. The registration waits until the
/// link was opened, then signs in.
async fn a_confirmed_email_finishes_the_registration(_kind: ServerKind) {
    let tb = start(Stack::SynapseEmail).await;
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    let signup = open_form(&app, &tb).await;
    assert_eq!(signup.need(&SignupStage::Email), gacast_core::Need::Always);
    let address = "gina@example.org";
    app.dispatch(register(&tb, "gina", None, Some(address), false));
    app.wait_for("the email step", |l| {
        matches!(
            &l.core.state().auth,
            AuthState::Register {
                step: SignupStep::CheckEmail { address: a },
                ..
            } if a == address
        )
    })
    .await;
    tb.confirm_email(address).await.unwrap();
    signed_in_as(&app, "gina", &tb).await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    a_confirmed_email_finishes_the_registration,
    needs = [Capability::SignupEmail]
);

/// Cancel while the registration waits for the email stops it. The form takes a new try.
async fn cancel_stops_a_registration_that_waits(_kind: ServerKind) {
    let tb = start(Stack::SynapseEmail).await;
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    open_form(&app, &tb).await;
    app.dispatch(register(&tb, "hank", None, Some("hank@example.org"), false));
    app.wait_for("the email step", |l| {
        matches!(
            l.core.state().auth,
            AuthState::Register {
                step: SignupStep::CheckEmail { .. },
                ..
            }
        )
    })
    .await;
    app.dispatch(Command::CancelLogin);
    {
        let g = app.sink.lock();
        assert!(g.core.state().pending.is_empty());
        assert!(matches!(
            g.core.state().auth,
            AuthState::Register {
                step: SignupStep::Form,
                error: None,
                ..
            }
        ));
    }
    // Opening the link now registers nobody here: the flow is gone.
    tb.confirm_email("hank@example.org").await.unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    {
        let g = app.sink.lock();
        assert!(g.core.state().accounts.is_empty());
        assert!(g.blobs.is_empty());
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    cancel_stops_a_registration_that_waits,
    needs = [Capability::SignupEmail]
);

/// A server with registration off offers the password only.
async fn a_closed_server_offers_no_registration(kind: ServerKind) {
    let tb = start(Testbed::closed_server(kind)).await;
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.dispatch(Command::DiscoverServer {
        server: tb.homeserver_url().to_string(),
    });
    app.wait_for("the sign-in methods", |l| {
        matches!(l.core.state().auth, AuthState::Choose { .. })
    })
    .await;
    match &app.sink.lock().core.state().auth {
        AuthState::Choose { methods, .. } => assert_eq!(methods, &vec![LoginMethod::Password]),
        _ => unreachable!(),
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_closed_server_offers_no_registration);
