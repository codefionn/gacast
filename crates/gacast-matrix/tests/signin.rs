//! Sign-in methods against real servers: OAuth through MAS, SSO through
//! Synapse and through MAS, the device grant, token refresh, restore and
//! OAuth sign-out. Browsers are the testbed's `FormBrowser`.
//!
//! Exclusions (Synapse only, Conduit has no OAuth and no OIDC provider):
//!
//! - `oauth_login_cached_client_and_sign_out_revokes_the_session`: OAuth
//! - `registration_with_prompt_create_then_token_refresh_is_persisted_and_restorable`: OAuth
//! - `sso_through_mas_upstream_dex`: OAuth
//! - `device_grant_signs_in_and_can_be_cancelled`: OAuth
//! - `sso_through_synapse_and_dex_and_cancel_closes_the_listener`: SynapseSso
//! - `device_grant_forgets_a_client_id_the_server_rejects_and_registers_again`: OAuth
//! - `a_session_the_server_ended_returns_to_sign_in_and_keeps_the_store`: OAuth

use std::time::Duration;

use gacast_core::{AuthState, Command, Event, LoginMethod, Signup, SignupStage};
use gacast_matrix::SessionBlob;
use gacast_testbed::{
    FormBrowser, ServerKind, Stack, Testbed,
    browser::Outcome,
    stacks::{DEX_EMAIL, DEX_PASSWORD},
};
use tempfile::tempdir;
use url::Url;

mod common;
use common::*;

const PW: &str = "Sup3r-secret-pw";

fn server(tb: &Testbed) -> String {
    tb.homeserver_url().to_string()
}

async fn discover(app: &App, tb: &Testbed) -> Vec<LoginMethod> {
    app.dispatch(Command::DiscoverServer { server: server(tb) });
    app.wait_for("the sign-in methods", |l| {
        matches!(l.core.state().auth, AuthState::Choose { .. })
    })
    .await;
    match &app.sink.lock().core.state().auth {
        AuthState::Choose { methods, .. } => methods.clone(),
        other => panic!("{other:?}"),
    }
}

/// Waits for the page the app wants opened and drives it like a user.
async fn browse(app: &App, browser: FormBrowser, user: &str, pw: &str) -> (Url, Outcome) {
    app.wait_for("the browser url", |l| {
        matches!(l.core.state().auth, AuthState::WaitingForBrowser { .. })
    })
    .await;
    let url = match &app.sink.lock().core.state().auth {
        AuthState::WaitingForBrowser { url, .. } => Url::parse(url).unwrap(),
        other => panic!("{other:?}"),
    };
    let outcome = browser
        .complete(url.clone(), user, pw)
        .await
        .expect("browser flow");
    assert!(outcome.delivered, "{outcome:?}");
    (url, outcome)
}

async fn ready(app: &App) {
    app.wait_for("ready", |l| l.core.state().auth == AuthState::Ready)
        .await;
}

fn tokens(blob: &SessionBlob) -> (String, Option<String>) {
    let v: serde_json::Value = serde_json::from_str(blob.as_str()).unwrap();
    let o = &v["oauth"];
    (
        o["access_token"]
            .as_str()
            .expect("an oauth blob")
            .to_owned(),
        o["refresh_token"].as_str().map(str::to_owned),
    )
}

async fn whoami_status(tb: &Testbed, token: &str) -> u16 {
    let url = tb
        .homeserver_url()
        .join("_matrix/client/v3/account/whoami")
        .unwrap();
    matrix_sdk::reqwest::Client::new()
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

/// Tries to use a refresh token at the authorization server and returns the
/// HTTP status.
async fn refresh_status(tb: &Testbed, blob: &SessionBlob, refresh: &str) -> u16 {
    let http = matrix_sdk::reqwest::Client::new();
    let meta: serde_json::Value = serde_json::from_slice(
        &http
            .get(
                tb.homeserver_url()
                    .join("_matrix/client/v1/auth_metadata")
                    .unwrap(),
            )
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap(),
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(blob.as_str()).unwrap();
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "refresh_token")
        .append_pair("refresh_token", refresh)
        .append_pair("client_id", v["oauth"]["client_id"].as_str().unwrap())
        .finish();
    http.post(meta["token_endpoint"].as_str().unwrap())
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

async fn plain_synapse_offers_password_and_signs_in_with_it(kind: ServerKind) {
    let tb = testbed(kind).await;
    tb.homeserver(kind)
        .unwrap()
        .register_user("pam", PW)
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    // Open registration: the dummy stage only.
    assert_eq!(
        discover(&app, &tb).await,
        vec![
            LoginMethod::Password,
            LoginMethod::Register(Signup {
                flows: vec![vec![SignupStage::Dummy]],
                policies: vec![],
            })
        ]
    );
    app.dispatch(Command::Login {
        homeserver: server(&tb),
        username: "pam".into(),
        password: PW.into(),
    });
    ready(&app).await;
    // A password session is a Matrix session, not an OAuth one.
    {
        let g = app.sink.lock();
        assert!(g.blobs[0].1.as_str().contains("\"session\""));
        assert!(!g.blobs[0].1.as_str().contains("\"oauth\""));
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(plain_synapse_offers_password_and_signs_in_with_it);

async fn oauth_login_cached_client_and_sign_out_revokes_the_session(_kind: ServerKind) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    tb.mas_register_user("bob", PW).await.expect("mas user");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());

    let methods = discover(&app, &tb).await;
    let issuer = tb.mas_url().unwrap().to_string();
    assert_eq!(
        methods,
        vec![
            LoginMethod::OAuth {
                issuer: issuer.clone(),
                can_register: true
            },
            LoginMethod::DeviceGrant,
            LoginMethod::Qr
        ]
    );
    // MAS owns passwords and registration: core refuses both.
    for cmd in [
        Command::Login {
            homeserver: server(&tb),
            username: "bob".into(),
            password: PW.into(),
        },
        Command::register(server(&tb), "bob", PW),
    ] {
        assert_eq!(app.sink.lock().core.dispatch(cmd), None);
    }

    app.dispatch(Command::LoginOAuth {
        flow: 0,
        server: server(&tb),
        register: false,
    });
    let (url, _) = browse(&app, tb.browser().unwrap(), "bob", PW).await;
    assert!(!url.query().unwrap_or_default().contains("prompt=create"));
    ready(&app).await;
    let (id, blob) = {
        let g = app.sink.lock();
        assert_eq!(g.blobs.len(), 1);
        assert_eq!(g.core.state().accounts[0].id.as_str(), "@bob:synapse.test");
        g.blobs[0].clone()
    };
    assert_eq!(id.as_str(), "@bob:synapse.test");
    // The app finds the homeserver and store of an OAuth blob like any other.
    assert!(blob.homeserver().is_some());
    assert!(blob.store_name().is_some());
    assert_eq!(
        app.sink
            .registrations
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert_eq!(
        app.sink.clients.lock().unwrap().keys().collect::<Vec<_>>(),
        vec![&issuer]
    );
    // Nothing secret in Debug output.
    assert_eq!(format!("{blob:?}"), "SessionBlob(..)");

    let (access, _) = tokens(&blob);
    assert_eq!(whoami_status(&tb, &access).await, 200);

    app.dispatch(Command::SignOut);
    app.wait_for("signed out", |l| {
        l.core.state().auth != AuthState::Ready
            && l.events.iter().any(|e| matches!(e, Event::SignedOut(_)))
    })
    .await;
    // The token was revoked at the authorization server: its refresh token
    // is dead at once. Synapse keeps answers from the authorization server
    // for a while, so the homeserver stops accepting the access token a
    // little later.
    let (_, refresh) = tokens(&blob);
    assert_eq!(
        refresh_status(&tb, &blob, &refresh.expect("a refresh token")).await,
        400,
        "the revoked session cannot refresh"
    );
    let start = std::time::Instant::now();
    loop {
        let status = whoami_status(&tb, &access).await;
        if status == 401 {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(240),
            "whoami still answers {status} after sign-out"
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
    }

    // Signing in again reuses the registered client.
    discover(&app, &tb).await;
    app.dispatch(Command::LoginOAuth {
        flow: 0,
        server: server(&tb),
        register: false,
    });
    browse(&app, tb.browser().unwrap(), "bob", PW).await;
    ready(&app).await;
    assert_eq!(
        app.sink
            .registrations
            .load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the client id was cached"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    oauth_login_cached_client_and_sign_out_revokes_the_session,
    needs = [Capability::OAuth]
);

async fn registration_with_prompt_create_then_token_refresh_is_persisted_and_restorable(
    _kind: ServerKind,
) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    let dir = tempdir().unwrap();
    let blobs = {
        let app = App::start(dir.path());
        discover(&app, &tb).await;
        app.dispatch(Command::LoginOAuth {
            flow: 0,
            server: server(&tb),
            register: true,
        });
        let (url, _) = browse(&app, tb.browser().unwrap().with_registration(), "alice", PW).await;
        assert!(
            url.query_pairs()
                .any(|(k, v)| k == "prompt" && v == "create"),
            "{url}"
        );
        ready(&app).await;
        assert_eq!(
            app.sink.lock().core.state().accounts[0].id.as_str(),
            "@alice:synapse.test"
        );
        // The access token lives about 60 s. The client refreshes it by
        // itself and the new tokens reach the sink.
        app.wait_for_within("a refreshed session", 180, |l| l.blobs.len() >= 2)
            .await;
        app.sink
            .lock()
            .blobs
            .iter()
            .map(|(_, b)| b.clone())
            .collect::<Vec<_>>()
    };
    let (first_access, first_refresh) = tokens(&blobs[0]);
    let latest = blobs.last().unwrap().clone();
    let (access, refresh) = tokens(&latest);
    assert_ne!(access, first_access, "the access token rotated");
    assert_ne!(refresh, first_refresh, "the refresh token rotated");
    assert_eq!(blobs[0].store_name(), latest.store_name());
    // Let the old service wind down so the store is free.
    tokio::time::sleep(Duration::from_millis(500)).await;

    // A new start from the latest blob signs in without a browser.
    let app = App::start(dir.path());
    app.handle.restore(latest, secrets(PASSPHRASE));
    app.wait_for("restored", |l| l.core.state().auth == AuthState::Ready)
        .await;
    app.wait_for("syncing", |l| {
        l.core.state().sync == gacast_core::SyncState::Syncing
    })
    .await;
    assert!(
        !app.sink
            .lock()
            .events
            .iter()
            .any(|e| matches!(e, Event::LoginBrowserUrl { .. })),
        "no browser on restore"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    registration_with_prompt_create_then_token_refresh_is_persisted_and_restorable,
    needs = [Capability::OAuth]
);

async fn sso_through_mas_upstream_dex(_kind: ServerKind) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    discover(&app, &tb).await;
    app.dispatch(Command::LoginOAuth {
        flow: 0,
        server: server(&tb),
        register: false,
    });
    browse(
        &app,
        tb.browser().unwrap().with_provider("Dex"),
        DEX_EMAIL,
        DEX_PASSWORD,
    )
    .await;
    ready(&app).await;
    assert_eq!(
        app.sink.lock().core.state().accounts[0].id.as_str(),
        "@dexuser:synapse.test"
    );
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(sso_through_mas_upstream_dex, needs = [Capability::OAuth]);

async fn device_grant_signs_in_and_can_be_cancelled(_kind: ServerKind) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    tb.mas_register_user("dora", PW).await.expect("mas user");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    let methods = discover(&app, &tb).await;
    assert!(methods.contains(&LoginMethod::DeviceGrant));

    // Cancel while the code is shown.
    app.dispatch(Command::LoginDeviceGrant {
        flow: 0,
        server: server(&tb),
    });
    app.wait_for("a device code", |l| {
        matches!(l.core.state().auth, AuthState::DeviceGrant { .. })
    })
    .await;
    app.dispatch(Command::CancelLogin);
    assert!(matches!(
        app.sink.lock().core.state().auth,
        AuthState::Choose { .. }
    ));
    tokio::time::sleep(Duration::from_secs(1)).await;
    {
        let g = app.sink.lock();
        assert!(
            matches!(&g.core.state().auth, AuthState::Choose { error: None, .. }),
            "{:?}",
            g.core.state().auth
        );
        assert!(g.core.state().pending.is_empty());
    }

    // Now sign in with the code.
    app.dispatch(Command::LoginDeviceGrant {
        flow: 0,
        server: server(&tb),
    });
    app.wait_for("a device code", |l| {
        matches!(l.core.state().auth, AuthState::DeviceGrant { .. })
    })
    .await;
    let (code, uri, expires_at) = match &app.sink.lock().core.state().auth {
        AuthState::DeviceGrant {
            user_code,
            verification_uri,
            expires_at,
            ..
        } => (user_code.clone(), verification_uri.clone(), *expires_at),
        other => panic!("{other:?}"),
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    assert!(expires_at > now_ms, "the code has not expired yet");
    tb.browser()
        .unwrap()
        .with_device_code(&code)
        .complete_device(uri.parse().unwrap(), "dora", PW)
        .await
        .expect("device page");
    ready(&app).await;
    let access = {
        let g = app.sink.lock();
        assert_eq!(g.core.state().accounts[0].id.as_str(), "@dora:synapse.test");
        tokens(&g.blobs[0].1).0
    };
    assert_eq!(whoami_status(&tb, &access).await, 200);
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    device_grant_signs_in_and_can_be_cancelled,
    needs = [Capability::OAuth]
);

async fn sso_through_synapse_and_dex_and_cancel_closes_the_listener(_kind: ServerKind) {
    let tb = Testbed::start(Stack::SynapseSso).await.expect("start sso");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    let methods = discover(&app, &tb).await;
    let provider = methods
        .iter()
        .find_map(|m| match m {
            LoginMethod::Sso { providers } => Some(providers.clone()),
            _ => None,
        })
        .expect("an sso method");
    assert_eq!(provider.len(), 1);
    assert_eq!(provider[0].name, "Dex");
    let id = provider[0].id.clone();

    // Cancel: the loopback port stops listening.
    app.dispatch(Command::LoginSso {
        flow: 0,
        server: server(&tb),
        provider: Some(id.clone()),
    });
    app.wait_for("the browser url", |l| {
        matches!(l.core.state().auth, AuthState::WaitingForBrowser { .. })
    })
    .await;
    let url = match &app.sink.lock().core.state().auth {
        AuthState::WaitingForBrowser { url, .. } => Url::parse(url).unwrap(),
        other => panic!("{other:?}"),
    };
    let redirect = url
        .query_pairs()
        .find(|(k, _)| k == "redirectUrl")
        .map(|(_, v)| Url::parse(&v).unwrap())
        .expect("a redirectUrl");
    let addr = format!("127.0.0.1:{}", redirect.port().unwrap());
    assert!(tokio::net::TcpStream::connect(&addr).await.is_ok());
    app.dispatch(Command::CancelLogin);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        tokio::net::TcpStream::connect(&addr).await.is_err(),
        "the listener is closed after cancel"
    );
    assert!(matches!(
        &app.sink.lock().core.state().auth,
        AuthState::Choose { error: None, .. }
    ));

    // Sign in.
    app.dispatch(Command::LoginSso {
        flow: 0,
        server: server(&tb),
        provider: Some(id),
    });
    browse(
        &app,
        tb.browser().unwrap().with_provider("Dex"),
        DEX_EMAIL,
        DEX_PASSWORD,
    )
    .await;
    ready(&app).await;
    {
        let g = app.sink.lock();
        assert_eq!(
            g.core.state().accounts[0].id.as_str(),
            "@dexuser:synapse.test"
        );
        assert!(g.blobs[0].1.as_str().contains("\"session\""));
    }
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    sso_through_synapse_and_dex_and_cancel_closes_the_listener,
    needs = [Capability::SynapseSso]
);

async fn device_grant_forgets_a_client_id_the_server_rejects_and_registers_again(
    _kind: ServerKind,
) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    tb.mas_register_user("erin", PW).await.expect("mas user");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    discover(&app, &tb).await;
    let issuer = tb.mas_url().unwrap().to_string();
    // A cached id the server never issued, as after a database reset.
    app.sink
        .clients
        .lock()
        .unwrap()
        .insert(issuer.clone(), "01HNOSUCHCLIENT0000000000".to_owned());

    app.dispatch(Command::LoginDeviceGrant {
        flow: 0,
        server: server(&tb),
    });
    app.wait_for("a device code", |l| {
        matches!(l.core.state().auth, AuthState::DeviceGrant { .. })
    })
    .await;
    let (code, uri) = match &app.sink.lock().core.state().auth {
        AuthState::DeviceGrant {
            user_code,
            verification_uri,
            ..
        } => (user_code.clone(), verification_uri.clone()),
        other => panic!("{other:?}"),
    };
    tb.browser()
        .unwrap()
        .with_device_code(&code)
        .complete_device(uri.parse().unwrap(), "erin", PW)
        .await
        .expect("device page");
    ready(&app).await;
    assert_eq!(
        app.sink
            .registrations
            .load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the client registered again"
    );
    let kept = app.sink.clients.lock().unwrap().get(&issuer).cloned();
    assert!(kept.is_some_and(|id| id != "01HNOSUCHCLIENT0000000000"));
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    device_grant_forgets_a_client_id_the_server_rejects_and_registers_again,
    needs = [Capability::OAuth]
);

async fn a_session_the_server_ended_returns_to_sign_in_and_keeps_the_store(_kind: ServerKind) {
    let tb = Testbed::start(Stack::Mas).await.expect("start mas");
    tb.mas_register_user("fay", PW).await.expect("mas user");
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    discover(&app, &tb).await;
    app.dispatch(Command::LoginOAuth {
        flow: 0,
        server: server(&tb),
        register: false,
    });
    browse(&app, tb.browser().unwrap(), "fay", PW).await;
    ready(&app).await;
    let blob = app.sink.lock().blobs[0].1.clone();
    let store = dir.path().join(blob.store_name().unwrap());
    assert!(store.exists());

    // End the session at the authorization server: the refresh token dies
    // with it. Once the 60 s access token runs out, the SDK cannot refresh
    // and reports an unknown token.
    let (access, _) = tokens(&blob);
    let http = matrix_sdk::reqwest::Client::new();
    let meta: serde_json::Value = serde_json::from_slice(
        &http
            .get(
                tb.homeserver_url()
                    .join("_matrix/client/v1/auth_metadata")
                    .unwrap(),
            )
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap(),
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(blob.as_str()).unwrap();
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("token", &access)
        .append_pair("token_type_hint", "access_token")
        .append_pair("client_id", v["oauth"]["client_id"].as_str().unwrap())
        .finish();
    let resp = http
        .post(meta["revocation_endpoint"].as_str().unwrap())
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success(), "{}", resp.status());

    let start = std::time::Instant::now();
    loop {
        if app
            .sink
            .lock()
            .events
            .iter()
            .any(|e| matches!(e, Event::SessionEnded { .. }))
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(300),
            "the session never ended"
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    {
        let g = app.sink.lock();
        assert!(g.core.state().accounts.is_empty());
        assert_eq!(
            g.core.state().auth,
            AuthState::SignedOut {
                pending: false,
                error: Some(gacast_core::Message::new("err.session_ended"))
            }
        );
    }
    assert!(store.exists(), "the SDK store stays");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    a_session_the_server_ended_returns_to_sign_in_and_keeps_the_store,
    needs = [Capability::OAuth]
);
