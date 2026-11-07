//! Synapse with Dex as OIDC provider, driven through the form browser.

mod common;

use common::{Loopback, docker, http};
use gacast_testbed::engine::leftovers;
use gacast_testbed::stacks::{DEX_EMAIL, DEX_PASSWORD};
use gacast_testbed::{Stack, Testbed};
use serde_json::{Value, json};

#[tokio::test]
async fn sso_login_through_dex() {
    let tb = Testbed::start(Stack::SynapseSso).await.expect("start");
    let base = tb.homeserver_url();
    let http = http();
    assert_eq!(base.host_str(), Some("127.0.0.1"));
    let dex = tb.dex_url().expect("dex url");
    assert_eq!(dex.host_str(), Some("127.0.0.1"));
    assert!(tb.mas_url().is_none());

    let login: Value = http
        .get(base.join("_matrix/client/v3/login").unwrap())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let flows = login["flows"].as_array().unwrap();
    let sso = flows
        .iter()
        .find(|f| f["type"] == "m.login.sso")
        .unwrap_or_else(|| panic!("no m.login.sso in {login}"));
    let providers = sso["identity_providers"].as_array().unwrap();
    assert_eq!(providers.len(), 1, "{sso}");
    assert_eq!(providers[0]["name"], "Dex");
    let idp = providers[0]["id"].as_str().unwrap().to_string();
    assert!(idp.ends_with("dex"), "{idp}");

    // The Dex issuer is the URL a host browser can open.
    let disco: Value = http
        .get(format!("{dex}/.well-known/openid-configuration"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(disco["issuer"], dex.as_str());

    let app = Loopback::bind().await;
    let mut start = base
        .join(&format!("_matrix/client/v3/login/sso/redirect/{idp}"))
        .unwrap();
    start
        .query_pairs_mut()
        .append_pair("redirectUrl", app.redirect_uri().as_str());
    let outcome = tb
        .browser()
        .unwrap()
        .complete(start, DEX_EMAIL, DEX_PASSWORD)
        .await
        .expect("browser flow");
    assert!(outcome.delivered, "{outcome:?}");
    let got = app.received().await;
    assert_eq!(got.path(), "/callback");
    let token = got
        .query_pairs()
        .find(|(k, _)| k == "loginToken")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| panic!("no loginToken in {got}"));

    let resp: Value = http
        .post(base.join("_matrix/client/v3/login").unwrap())
        .json(&json!({"type": "m.login.token", "token": token}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resp["user_id"], "@dexuser:synapse.test", "{resp}");
    assert!(resp["access_token"].is_string());

    let run = tb.run_id().to_string();
    tb.shutdown().await.unwrap();
    assert_eq!(
        leftovers(&docker().await, &run).await.unwrap(),
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn sso_drop_without_shutdown_cleans_up() {
    let tb = Testbed::start(Stack::SynapseSso).await.expect("start");
    let run = tb.run_id().to_string();
    let d = docker().await;
    assert!(leftovers(&d, &run).await.unwrap().len() >= 3);
    drop(tb);
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
}
