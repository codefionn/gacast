//! The sign-up stacks: registration with a token and terms, with an email address, with
//! Conduit's token, and with registration off. Every request is plain HTTP, the way a
//! client walks user-interactive auth. Runs against a real engine; a missing engine is a
//! test failure, never a skip.

mod common;

use gacast_testbed::engine::leftovers;
use gacast_testbed::{ServerKind, Stack, Testbed};
use reqwest::StatusCode;
use serde_json::{Value, json};
use url::Url;

async fn post(url: &Url, path: &str, body: &Value) -> (StatusCode, Value) {
    let resp = common::http()
        .post(url.join(path).unwrap())
        .json(body)
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let text = resp.text().await.unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, body)
}

async fn register(base: &Url, body: Value) -> (StatusCode, Value) {
    post(base, "_matrix/client/v3/register", &body).await
}

fn flows(uia: &Value) -> Vec<Vec<String>> {
    uia["flows"]
        .as_array()
        .unwrap_or_else(|| panic!("no flows in {uia}"))
        .iter()
        .map(|f| {
            f["stages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect()
        })
        .collect()
}

fn session(uia: &Value) -> String {
    uia["session"]
        .as_str()
        .unwrap_or_else(|| panic!("no session in {uia}"))
        .to_string()
}

fn completed(uia: &Value) -> Vec<String> {
    uia["completed"]
        .as_array()
        .map(|a| a.iter().map(|s| s.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

async fn shutdown(tb: Testbed) {
    let d = common::docker().await;
    let run = tb.run_id().to_string();
    tb.shutdown().await.unwrap();
    assert_eq!(leftovers(&d, &run).await.unwrap(), Vec::<String>::new());
}

#[tokio::test]
async fn synapse_invite_asks_for_a_token_and_the_terms() {
    let tb = Testbed::start(Testbed::invite_server(ServerKind::Synapse))
        .await
        .expect("start");
    assert_eq!(tb.stack(), Stack::SynapseInvite);
    let base = tb.homeserver_url();

    let (status, uia) = register(&base, json!({})).await;
    eprintln!("SynapseInvite POST /register {{}}: {status} {uia}");
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    let all = flows(&uia);
    assert!(!all.is_empty());
    for flow in &all {
        assert!(
            flow.contains(&"m.login.registration_token".to_string()),
            "{uia}"
        );
        assert!(flow.contains(&"m.login.terms".to_string()), "{uia}");
    }
    // Synapse keeps its dummy stage at the end of the flow.
    assert_eq!(
        all,
        [[
            "m.login.registration_token",
            "m.login.terms",
            "m.login.dummy"
        ]],
        "{uia}"
    );
    let policies = uia["params"]["m.login.terms"]["policies"]
        .as_object()
        .unwrap_or_else(|| panic!("no terms policies in {uia}"));
    let policy = policies
        .values()
        .find(|p| p["en"]["name"].is_string() && p["en"]["url"].is_string())
        .unwrap_or_else(|| panic!("no policy with an en name and url in {uia}"));
    assert_eq!(policy["en"]["name"], json!("Terms of Service"));
    assert_eq!(policy["version"], json!("1.0"));
    // The policy link opens on the host.
    let policy_url = Url::parse(policy["en"]["url"].as_str().unwrap()).unwrap();
    assert_eq!(policy_url.origin(), base.origin(), "{policy_url}");
    let page = common::http().get(policy_url.clone()).send().await.unwrap();
    assert!(
        page.status().is_success(),
        "{policy_url}: {}",
        page.status()
    );
    assert!(page.text().await.unwrap().contains("Terms of Service 1.0"));

    // Shared-secret registration does not go through the client API.
    let admin = tb.register_user("root", "pw-root-1", true).await.unwrap();
    assert!(!admin.access_token.is_empty());
    let hs = tb.homeserver(ServerKind::Synapse).unwrap();
    hs.register_user("carol", "pw-carol-1").await.unwrap();
    hs.register_admin("root2", "pw-root-2").await.unwrap();

    let token = tb.registration_token().await.unwrap();
    assert_ne!(
        token,
        tb.registration_token().await.unwrap(),
        "tokens are fresh"
    );
    let validity: Value = common::http()
        .get(
            base.join(&format!(
                "_matrix/client/v1/register/m.login.registration_token/validity?token={token}"
            ))
            .unwrap(),
        )
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(validity, json!({"valid": true}));

    // alice: token, then the terms through the fallback page, then the bare session.
    let account = json!({"username": "alice", "password": "pw-alice-1"});
    let (status, uia) = register(&base, account.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    let s = session(&uia);

    let mut wrong = account.clone();
    wrong["auth"] = json!({"type": "m.login.registration_token", "token": "nope", "session": s});
    let (status, uia) = register(&base, wrong).await;
    eprintln!("SynapseInvite wrong token: {status} {uia}");
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    assert!(uia["errcode"].is_string(), "{uia}");
    assert!(completed(&uia).is_empty(), "{uia}");

    let mut with_token = account.clone();
    with_token["auth"] =
        json!({"type": "m.login.registration_token", "token": token, "session": s});
    let (status, uia) = register(&base, with_token).await;
    eprintln!("SynapseInvite after the token: {status} {uia}");
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    assert_eq!(completed(&uia), ["m.login.registration_token"], "{uia}");

    // Before the fallback, the bare session is still short of the terms.
    let mut bare = account.clone();
    bare["auth"] = json!({"session": s});
    let (status, uia) = register(&base, bare.clone()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    assert!(!completed(&uia).contains(&"m.login.terms".to_string()));

    let fallback = base
        .join(&format!(
            "_matrix/client/v3/auth/m.login.terms/fallback/web?session={s}"
        ))
        .unwrap();
    let unknown = base
        .join("_matrix/client/v3/auth/m.login.terms/fallback/web?session=nope")
        .unwrap();
    let refused = tb.complete_fallback(&unknown).await;
    eprintln!("SynapseInvite fallback with an unknown session: {refused:?}");
    assert!(refused.is_err());
    tb.complete_fallback(&fallback).await.unwrap();
    let (status, uia) = register(&base, bare).await;
    eprintln!("SynapseInvite after the fallback: {status} {uia}");
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    assert_eq!(
        completed(&uia),
        ["m.login.registration_token", "m.login.terms"],
        "{uia}"
    );
    let mut dummy = account.clone();
    dummy["auth"] = json!({"type": "m.login.dummy", "session": s});
    let (status, reply) = register(&base, dummy).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["user_id"], json!("@alice:synapse.test"));
    assert!(reply["access_token"].is_string());

    // bob: token and terms as stages of their own, with one unlimited token.
    let account = json!({"username": "bob", "password": "pw-bob-1"});
    let (_, uia) = register(&base, account.clone()).await;
    let s = session(&uia);
    let mut step = account.clone();
    step["auth"] = json!({"type": "m.login.registration_token", "token": token, "session": s});
    let (status, uia) = register(&base, step).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    let mut step = account.clone();
    step["auth"] = json!({"type": "m.login.terms", "session": s});
    let (status, uia) = register(&base, step).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    let mut step = account.clone();
    step["auth"] = json!({"type": "m.login.dummy", "session": s});
    let (status, reply) = register(&base, step).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["user_id"], json!("@bob:synapse.test"));

    // Neither email nor Conduit helpers apply here.
    assert!(tb.mail_count("a@example.test").await.is_err());
    shutdown(tb).await;
}

#[tokio::test]
async fn synapse_email_validates_the_address_from_the_mail() {
    let tb = Testbed::start(Stack::SynapseEmail).await.expect("start");
    let base = tb.homeserver_url();
    assert!(tb.mailpit_url().is_some());
    assert!(tb.registration_token().await.is_err());

    let (status, uia) = register(&base, json!({})).await;
    eprintln!("SynapseEmail POST /register {{}}: {status} {uia}");
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    for flow in flows(&uia) {
        assert!(
            flow.contains(&"m.login.email.identity".to_string()),
            "{uia}"
        );
    }

    let address = "dora@example.test";
    let secret = "s3cr3t-dora";
    assert_eq!(tb.mail_count(address).await.unwrap(), 0);
    let (status, sent) = post(
        &base,
        "_matrix/client/v3/register/email/requestToken",
        &json!({"client_secret": secret, "email": address, "send_attempt": 1}),
    )
    .await;
    eprintln!("SynapseEmail requestToken: {status} {sent}");
    assert_eq!(status, StatusCode::OK, "{sent}");
    let sid = sent["sid"].as_str().unwrap().to_string();

    let account = json!({"username": "dora", "password": "pw-dora-1"});
    let (_, uia) = register(&base, account.clone()).await;
    let s = session(&uia);
    let mut step = account.clone();
    step["auth"] = json!({
        "type": "m.login.email.identity",
        "threepid_creds": {"sid": sid, "client_secret": secret},
        "session": s,
    });
    let (status, early) = register(&base, step.clone()).await;
    eprintln!("SynapseEmail before the link: {status} {early}");
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{early}");
    assert!(completed(&early).is_empty(), "{early}");

    let mail = tb.newest_mail(address).await.unwrap();
    eprintln!("SynapseEmail mail {:?}: {}", mail.subject, mail.text);
    assert_eq!(tb.mail_count(address).await.unwrap(), 1);
    assert_eq!(tb.mail_count("other@example.test").await.unwrap(), 0);
    tb.confirm_email(address).await.unwrap();

    let (status, reply) = register(&base, step).await;
    eprintln!("SynapseEmail after the link: {status} {reply}");
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["user_id"], json!("@dora:synapse.test"));
    let threepids: Value = common::http()
        .get(base.join("_matrix/client/v3/account/3pid").unwrap())
        .bearer_auth(reply["access_token"].as_str().unwrap())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        threepids["threepids"][0]["address"],
        json!(address),
        "{threepids}"
    );

    // Shared-secret registration needs no email.
    tb.register_user("root", "pw-root-1", true).await.unwrap();
    shutdown(tb).await;
}

#[tokio::test]
async fn conduit_invite_asks_for_its_token() {
    let tb = Testbed::start(Testbed::invite_server(ServerKind::Conduit))
        .await
        .expect("start");
    assert_eq!(tb.stack(), Stack::ConduitInvite);
    assert_eq!(tb.server_name(), "conduit.test");
    assert!(tb.homeserver(ServerKind::Synapse).is_err());
    let base = tb.homeserver_url();
    let token = tb.registration_token().await.unwrap();
    assert_eq!(
        token,
        tb.registration_token().await.unwrap(),
        "one token per run"
    );

    let (status, uia) = register(&base, json!({})).await;
    eprintln!("ConduitInvite POST /register {{}}: {status} {uia}");
    let account = json!({"username": "alice", "password": "pw-alice-1"});
    let (status, uia) = register(&base, account.clone()).await;
    eprintln!("ConduitInvite POST /register with a username: {status} {uia}");
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    assert_eq!(flows(&uia), [["m.login.registration_token"]], "{uia}");
    let s = session(&uia);

    let mut wrong = account.clone();
    wrong["auth"] = json!({"type": "m.login.registration_token", "token": "nope", "session": s});
    let (status, uia) = register(&base, wrong).await;
    eprintln!("ConduitInvite wrong token: {status} {uia}");
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{uia}");
    assert!(completed(&uia).is_empty(), "{uia}");

    let mut right = account.clone();
    right["auth"] = json!({"type": "m.login.registration_token", "token": token, "session": s});
    let (status, reply) = register(&base, right).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["user_id"], json!("@alice:conduit.test"));

    // The handle registers with the token too.
    let hs = tb.homeserver(ServerKind::Conduit).unwrap();
    let bob = hs.register_user("bob", "pw-bob-1").await.unwrap();
    assert_eq!(bob.user_id, "@bob:conduit.test");
    assert!(tb.register_user("root", "pw", true).await.is_err());
    shutdown(tb).await;
}

#[tokio::test]
async fn synapse_closed_refuses_registration_but_not_the_shared_secret() {
    let tb = Testbed::start(Stack::SynapseClosed).await.expect("start");
    let base = tb.homeserver_url();

    let (status, reply) = register(&base, json!({})).await;
    eprintln!("SynapseClosed POST /register {{}}: {status} {reply}");
    assert_eq!(status, StatusCode::FORBIDDEN, "{reply}");
    assert_eq!(reply["errcode"], json!("M_FORBIDDEN"));
    let (status, reply) = register(
        &base,
        json!({"username": "alice", "password": "pw-alice-1"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{reply}");
    assert_eq!(reply["errcode"], json!("M_FORBIDDEN"));

    let alice = tb
        .register_user("alice", "pw-alice-1", false)
        .await
        .unwrap();
    assert_eq!(alice.user_id, "@alice:synapse.test");
    assert!(tb.registration_token().await.is_err());
    assert!(tb.confirm_email("a@example.test").await.is_err());
    shutdown(tb).await;
}
