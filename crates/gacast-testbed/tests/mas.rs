//! Postgres + MAS + Synapse (delegating to MAS) + Dex, driven through the
//! form browser.

mod common;

use common::*;
use gacast_testbed::engine::leftovers;
use gacast_testbed::stacks::{DEX_EMAIL, DEX_PASSWORD};
use gacast_testbed::{Stack, Testbed};
use serde_json::Value;

const PW: &str = "Sup3r-secret-pw";

async fn finish_code_flow(
    tb: &Testbed,
    meta: &Value,
    browser: gacast_testbed::FormBrowser,
    create: bool,
    user: &str,
    pw: &str,
) -> Value {
    let app = Loopback::bind().await;
    let ru = app.redirect_uri();
    let client = register_client(meta, &ru).await;
    let pkce = pkce();
    let url = authorize_url(meta, &client.client_id, &ru, &pkce, create);
    let outcome = browser.complete(url, user, pw).await.expect("browser flow");
    assert!(outcome.delivered, "{outcome:?}");
    let got = app.received().await;
    let _ = tb;
    exchange_code(meta, &client.client_id, &ru, &got, &pkce).await
}

#[tokio::test]
async fn mas_discovery_oauth_device_and_password_login() {
    let tb = Testbed::start(Stack::Mas).await.expect("start");
    let hs = tb.homeserver_url();
    let mas = tb.mas_url().expect("mas url");
    assert_eq!(hs.host_str(), Some("127.0.0.1"));
    assert_eq!(mas.host_str(), Some("127.0.0.1"));
    assert!(tb.dex_url().is_some());

    // Synapse points clients at MAS, with URLs the host can open.
    let meta = auth_metadata(&hs).await;
    assert_eq!(meta["issuer"], mas.as_str(), "{meta}");
    for key in [
        "authorization_endpoint",
        "token_endpoint",
        "registration_endpoint",
        "device_authorization_endpoint",
        "revocation_endpoint",
    ] {
        assert!(
            meta[key]
                .as_str()
                .is_some_and(|u| u.starts_with(mas.as_str())),
            "{key} in {meta}"
        );
    }
    // The shared-secret API is off when MAS owns accounts.
    assert!(tb.register_user("x", "y", false).await.is_err());

    // Registration through MAS (prompt=create): new user, display name,
    // consent.
    let tokens = finish_code_flow(
        &tb,
        &meta,
        tb.browser().unwrap().with_registration(),
        true,
        "alice",
        PW,
    )
    .await;
    assert_eq!(tokens["expires_in"], 60, "short token lifetime: {tokens}");
    let access = tokens["access_token"].as_str().unwrap();
    let who: Value = whoami(&hs, access).await.json().await.unwrap();
    assert_eq!(who["user_id"], "@alice:synapse.test");

    // Password login of an existing user created out of band.
    tb.mas_register_user("bob", PW)
        .await
        .expect("mas-cli register");
    let tokens = finish_code_flow(&tb, &meta, tb.browser().unwrap(), false, "bob", PW).await;
    let who: Value = whoami(&hs, tokens["access_token"].as_str().unwrap())
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(who["user_id"], "@bob:synapse.test");

    // A wrong password does not get through.
    let app = Loopback::bind().await;
    let ru = app.redirect_uri();
    let client = register_client(&meta, &ru).await;
    let p = pkce();
    let url = authorize_url(&meta, &client.client_id, &ru, &p, false);
    let err = tb
        .browser()
        .unwrap()
        .complete(url, "bob", "not-the-password")
        .await
        .expect_err("wrong password must fail");
    assert!(err.to_string().contains("stuck"), "{err}");

    // Device authorization grant: the browser confirms the user code.
    let ru = Loopback::bind().await.redirect_uri();
    let client = register_client(&meta, &ru).await;
    let dev: Value = http()
        .post(meta["device_authorization_endpoint"].as_str().unwrap())
        .form(&[
            ("client_id", client.client_id.as_str()),
            (
                "scope",
                "openid urn:matrix:client:api:* urn:matrix:client:device:gacastdevice1",
            ),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // Through a link that already carries the code.
    let mut complete: url::Url = dev["verification_uri"].as_str().unwrap().parse().unwrap();
    complete
        .query_pairs_mut()
        .append_pair("code", dev["user_code"].as_str().unwrap());
    let outcome = tb
        .browser()
        .unwrap()
        .complete_device(complete, "bob", PW)
        .await
        .expect("device flow");
    assert!(
        outcome.final_url.path().starts_with("/device/"),
        "{outcome:?}"
    );
    let token: Value = poll_device(
        &meta,
        &client.client_id,
        dev["device_code"].as_str().unwrap(),
    )
    .await;
    let who: Value = whoami(&hs, token["access_token"].as_str().unwrap())
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(who["user_id"], "@bob:synapse.test");
    assert_eq!(who["device_id"], "gacastdevice1");

    let dev2: Value = http()
        .post(meta["device_authorization_endpoint"].as_str().unwrap())
        .form(&[
            ("client_id", client.client_id.as_str()),
            (
                "scope",
                "openid urn:matrix:client:api:* urn:matrix:client:device:gacastdevice2",
            ),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // Through the plain URI, typing the code into the page.
    tb.browser()
        .unwrap()
        .with_device_code(dev2["user_code"].as_str().unwrap())
        .complete_device(
            dev2["verification_uri"].as_str().unwrap().parse().unwrap(),
            "bob",
            PW,
        )
        .await
        .expect("device flow with typed code");
    let token = poll_device(
        &meta,
        &client.client_id,
        dev2["device_code"].as_str().unwrap(),
    )
    .await;
    assert!(token["access_token"].is_string(), "{token}");

    let run = tb.run_id().to_string();
    tb.shutdown().await.unwrap();
    assert_eq!(
        leftovers(&docker().await, &run).await.unwrap(),
        Vec::<String>::new()
    );
}

async fn poll_device(meta: &Value, client_id: &str, device_code: &str) -> Value {
    for _ in 0..30 {
        let resp = http()
            .post(meta["token_endpoint"].as_str().unwrap())
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", device_code),
                ("client_id", client_id),
            ])
            .send()
            .await
            .unwrap();
        let ok = resp.status().is_success();
        let body: Value = resp.json().await.unwrap();
        if ok {
            return body;
        }
        assert_eq!(body["error"], "authorization_pending", "{body}");
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    panic!("device grant never completed");
}

#[tokio::test]
async fn mas_sso_through_upstream_dex() {
    let tb = Testbed::start(Stack::Mas).await.expect("start");
    let hs = tb.homeserver_url();
    let meta = auth_metadata(&hs).await;
    let tokens = finish_code_flow(
        &tb,
        &meta,
        tb.browser().unwrap().with_provider("Dex"),
        false,
        DEX_EMAIL,
        DEX_PASSWORD,
    )
    .await;
    let who: Value = whoami(&hs, tokens["access_token"].as_str().unwrap())
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(who["user_id"], "@dexuser:synapse.test", "{who}");
}

#[tokio::test]
async fn mas_drop_without_shutdown_cleans_up() {
    let tb = Testbed::start(Stack::Mas).await.expect("start");
    let run = tb.run_id().to_string();
    let d = docker().await;
    // Postgres, MAS, Synapse, Dex and the network.
    assert!(leftovers(&d, &run).await.unwrap().len() >= 5);
    drop(tb);
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
}
