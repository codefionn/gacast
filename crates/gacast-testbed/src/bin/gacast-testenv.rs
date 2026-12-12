//! Starts testbed stacks for people, not tests, and keeps them running until Ctrl-C.
//!
//! Each stack gets the users alice, bob and carol, a room named "Lobby" that alice made and
//! invited the others to, and a direct chat between alice and bob. When everything is up,
//! the tool prints the addresses and writes them to `<state dir>/testenv.env` for
//! `scripts/app.sh`. Ctrl-C removes the containers, the networks and that file.
//!
//! ```text
//! gacast-testenv [--state-dir DIR] [STACK...]
//! STACK: synapse (default), conduit, mas, sso, federation, federation_rtc, invite,
//!        email, closed, conduit_invite
//! ```

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    process::ExitCode,
};

use gacast_testbed::{
    Homeserver, ServerKind, Stack, Testbed, UserCredentials,
    stacks::{DEX_EMAIL, DEX_PASSWORD},
};
use serde_json::json;

/// Every user gets this password.
const PASSWORD: &str = "gacast-dev";
const USERS: [&str; 3] = ["alice", "bob", "carol"];

const HELP: &str = "\
gacast-testenv: run gacast's test servers on this machine until Ctrl-C.

Usage: gacast-testenv [--state-dir DIR] [STACK...]

Stacks (default: synapse conduit):
  synapse     Synapse with LiveKit and the MatrixRTC jwt service (calls work)
  conduit     Conduit with LiveKit and the jwt service (set the call server in Profile)
  mas         Synapse behind Matrix Authentication Service, Dex upstream (OAuth sign-in)
  sso         Synapse with Dex as its SSO provider
  federation  Synapse and Conduit federating over TLS
  federation_rtc  Like federation, plus one LiveKit and jwt service shared by both
              servers, so cross-server rooms and calls both work
  invite      Synapse whose sign-up asks for a registration token and the terms
  email       Synapse whose sign-up asks for an email address, Mailpit catches the mail
  closed      Synapse with sign-up off
  conduit_invite  Conduit whose sign-up asks for a registration token

Every stack runs on its own private network with its own ports on 127.0.0.1.
Users alice, bob and carol share the password \"gacast-dev\".";

/// One started stack and what we tell the user about it.
struct Env {
    name: &'static str,
    testbed: Testbed,
    lines: Vec<(String, String)>,
}

fn parse_stack(arg: &str) -> Option<(&'static str, Stack)> {
    Some(match arg {
        "synapse" => ("synapse", Stack::SynapseRtc),
        "conduit" => ("conduit", Stack::ConduitRtc),
        "mas" => ("mas", Stack::Mas),
        "sso" => ("sso", Stack::SynapseSso),
        "federation" => ("federation", Stack::Federation),
        "federation_rtc" => ("federation_rtc", Stack::FederationRtc),
        "invite" => ("invite", Stack::SynapseInvite),
        "email" => ("email", Stack::SynapseEmail),
        "closed" => ("closed", Stack::SynapseClosed),
        "conduit_invite" => ("conduit_invite", Stack::ConduitInvite),
        _ => return None,
    })
}

#[tokio::main]
async fn main() -> ExitCode {
    let mut state_dir = PathBuf::from("target/testenv");
    let mut wanted = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "--state-dir" => match args.next() {
                Some(dir) => state_dir = PathBuf::from(dir),
                None => {
                    eprintln!("--state-dir needs a directory");
                    return ExitCode::FAILURE;
                }
            },
            other => match parse_stack(other) {
                Some(stack) if !wanted.contains(&stack) => wanted.push(stack),
                Some(_) => {}
                None => {
                    eprintln!("unknown stack {other:?}\n\n{HELP}");
                    return ExitCode::FAILURE;
                }
            },
        }
    }
    if wanted.is_empty() {
        wanted = vec![
            ("synapse", Stack::SynapseRtc),
            ("conduit", Stack::ConduitRtc),
        ];
    }

    let env_file = state_dir.join("testenv.env");
    let _ = std::fs::remove_file(&env_file);
    let mut envs: Vec<Env> = Vec::new();
    // Ctrl-C during start-up drops the stack being started, which removes its containers.
    let started = tokio::select! {
        r = start_all(&wanted, &mut envs) => r,
        _ = tokio::signal::ctrl_c() => Err("interrupted while starting".to_owned()),
    };
    if let Err(e) = started {
        eprintln!("gacast-testenv: {e}");
        shutdown(envs).await;
        return ExitCode::FAILURE;
    }

    let run = envs
        .first()
        .map(|e| e.testbed.run_id().to_owned())
        .unwrap_or_default();
    if let Err(e) = write_env(&state_dir, &env_file, &run, &envs) {
        eprintln!("gacast-testenv: cannot write {}: {e}", env_file.display());
        shutdown(envs).await;
        return ExitCode::FAILURE;
    }
    print_summary(&envs, &env_file);

    if let Err(e) = tokio::signal::ctrl_c().await {
        eprintln!("gacast-testenv: cannot wait for Ctrl-C: {e}");
    }
    println!("\nStopping, removing containers and networks...");
    let _ = std::fs::remove_file(&env_file);
    shutdown(envs).await;
    println!("Done.");
    ExitCode::SUCCESS
}

async fn start_all(wanted: &[(&'static str, Stack)], envs: &mut Vec<Env>) -> Result<(), String> {
    // One at a time: image pulls and Synapse start-up are heavy enough already.
    for &(name, stack) in wanted {
        println!("Starting {name}...");
        let testbed = Testbed::start(stack)
            .await
            .map_err(|e| format!("{name} did not start: {e}"))?;
        let mut env = Env {
            name,
            testbed,
            lines: Vec::new(),
        };
        seed(&mut env)
            .await
            .map_err(|e| format!("{name} started, but seeding failed: {e}"))?;
        envs.push(env);
    }
    Ok(())
}

async fn seed(env: &mut Env) -> Result<(), String> {
    let tb = &env.testbed;
    let err = |e: gacast_testbed::Error| e.to_string();
    match tb.stack() {
        Stack::Mas => {
            let synapse = tb.homeserver(ServerKind::Synapse).map_err(err)?;
            for user in USERS {
                tb.mas_register_user(user, PASSWORD).await.map_err(err)?;
            }
            env.lines
                .push(("homeserver".into(), synapse.homeserver_url().to_string()));
            if let Some(mas) = tb.mas_url() {
                env.lines.push(("MAS".into(), mas.to_string()));
            }
            env.lines.push((
                "users".into(),
                format!(
                    "{} (password {PASSWORD}, sign in through the browser)",
                    users_on(ServerKind::Synapse)
                ),
            ));
            env.lines.push((
                "Dex upstream".into(),
                format!("{DEX_EMAIL} / {DEX_PASSWORD}"),
            ));
        }
        Stack::SynapseSso => {
            let synapse = tb.homeserver(ServerKind::Synapse).map_err(err)?;
            let creds = register_all(&synapse).await?;
            seed_rooms(&synapse, &creds).await?;
            env.lines
                .push(("homeserver".into(), synapse.homeserver_url().to_string()));
            env.lines
                .push(("users".into(), users_line(ServerKind::Synapse)));
            if let Some(dex) = tb.dex_url() {
                env.lines.push(("Dex".into(), dex.to_string()));
            }
            env.lines
                .push(("SSO login".into(), format!("{DEX_EMAIL} / {DEX_PASSWORD}")));
        }
        Stack::Federation => {
            let synapse = tb.homeserver(ServerKind::Synapse).map_err(err)?;
            let conduit = tb.homeserver(ServerKind::Conduit).map_err(err)?;
            let on_synapse = register_all(&synapse).await?;
            let on_conduit = register_all(&conduit).await?;
            // alice on Synapse invites bob and carol on Conduit.
            let alice = &on_synapse[0];
            let others: Vec<&UserCredentials> = on_conduit[1..].iter().collect();
            create_room(&synapse, alice, &others, "Federated lobby", false).await?;
            env.lines
                .push(("synapse".into(), synapse.homeserver_url().to_string()));
            env.lines
                .push(("conduit".into(), conduit.homeserver_url().to_string()));
            env.lines.push((
                "users".into(),
                format!(
                    "{} and {} (password {PASSWORD})",
                    users_on(ServerKind::Synapse),
                    users_on(ServerKind::Conduit)
                ),
            ));
        }
        Stack::FederationRtc | Stack::FederationSplitRtc => {
            let synapse = tb.homeserver(ServerKind::Synapse).map_err(err)?;
            let conduit = tb.homeserver(ServerKind::Conduit).map_err(err)?;
            let on_synapse = register_all(&synapse).await?;
            let on_conduit = register_all(&conduit).await?;
            // Local rooms on Synapse, and a room across the servers: alice on
            // Synapse invites bob and carol on Conduit.
            seed_rooms(&synapse, &on_synapse).await?;
            let alice = &on_synapse[0];
            let others: Vec<&UserCredentials> = on_conduit[1..].iter().collect();
            create_room(&synapse, alice, &others, "Federated lobby", false).await?;
            env.lines
                .push(("synapse".into(), synapse.homeserver_url().to_string()));
            env.lines
                .push(("conduit".into(), conduit.homeserver_url().to_string()));
            env.lines.push((
                "users".into(),
                format!(
                    "{} and {} (password {PASSWORD})",
                    users_on(ServerKind::Synapse),
                    users_on(ServerKind::Conduit)
                ),
            ));
            if let Some(rtc) = tb
                .rtc_of(ServerKind::Conduit)
                .filter(|_| tb.stack() == Stack::FederationSplitRtc)
            {
                env.lines
                    .push(("conduit's call server".into(), rtc.jwt_url.to_string()));
            }
            if let Some(rtc) = tb.rtc() {
                let whose = if tb.stack() == Stack::FederationSplitRtc {
                    "Synapse's"
                } else {
                    "works for users of both servers"
                };
                env.lines
                    .push(("call server".into(), format!("{} ({whose})", rtc.jwt_url)));
                env.lines
                    .push(("LiveKit".into(), rtc.livekit_url.to_string()));
            }
        }
        // Registration is off and Conduit has no other way to make a user.
        Stack::ConduitClosed => {}
        Stack::SynapseRtc
        | Stack::ConduitRtc
        | Stack::Synapse
        | Stack::Conduit
        | Stack::SynapseInvite
        | Stack::SynapseEmail
        | Stack::SynapseClosed
        | Stack::ConduitInvite => {
            let kind = if matches!(
                tb.stack(),
                Stack::ConduitRtc | Stack::Conduit | Stack::ConduitInvite
            ) {
                ServerKind::Conduit
            } else {
                ServerKind::Synapse
            };
            let server = tb.homeserver(kind).map_err(err)?;
            let creds = register_all(&server).await?;
            seed_rooms(&server, &creds).await?;
            env.lines
                .push(("homeserver".into(), server.homeserver_url().to_string()));
            env.lines.push(("users".into(), users_line(kind)));
            if let Some(rtc) = tb.rtc() {
                let note = if kind == ServerKind::Conduit {
                    " (enter it in Profile, Audio and calls)"
                } else {
                    " (advertised by the server)"
                };
                env.lines
                    .push(("call server".into(), format!("{}{note}", rtc.jwt_url)));
                env.lines
                    .push(("LiveKit".into(), rtc.livekit_url.to_string()));
            }
            if matches!(tb.stack(), Stack::SynapseInvite | Stack::ConduitInvite) {
                let token = tb.registration_token().await.map_err(err)?;
                env.lines.push(("invite code".into(), token));
            }
            if let Some(mailpit) = tb.mailpit_url() {
                env.lines.push((
                    "Mailpit".into(),
                    format!("{mailpit} (sign-up mail lands here)"),
                ));
            }
        }
    }
    Ok(())
}

fn users_on(kind: ServerKind) -> String {
    USERS
        .iter()
        .map(|u| format!("@{u}:{}", kind.server_name()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn users_line(kind: ServerKind) -> String {
    format!("{} (password {PASSWORD})", users_on(kind))
}

async fn register_all(server: &Homeserver) -> Result<Vec<UserCredentials>, String> {
    let mut out = Vec::new();
    for user in USERS {
        let creds = server
            .register_user(user, PASSWORD)
            .await
            .map_err(|e| format!("registering {user}: {e}"))?;
        out.push(creds);
    }
    Ok(out)
}

/// A "Lobby" room alice owns with bob and carol invited, and a direct chat alice to bob.
async fn seed_rooms(server: &Homeserver, creds: &[UserCredentials]) -> Result<(), String> {
    let (alice, bob, carol) = (&creds[0], &creds[1], &creds[2]);
    create_room(server, alice, &[bob, carol], "Lobby", false).await?;
    let dm = create_room(server, alice, &[bob], "", true).await?;
    // Mark the room as a direct chat for alice; bob's client does that when he accepts.
    let http = reqwest::Client::builder()
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;
    let url = server
        .homeserver_url()
        .join(&format!(
            "_matrix/client/v3/user/{}/account_data/m.direct",
            alice.user_id
        ))
        .map_err(|e| e.to_string())?;
    send(
        http.put(url)
            .bearer_auth(&alice.access_token)
            .json(&json!({ bob.user_id.clone(): [dm] })),
    )
    .await?;
    Ok(())
}

/// Create an encrypted room as `owner`, invite `invitees`, and let everyone join calls.
async fn create_room(
    server: &Homeserver,
    owner: &UserCredentials,
    invitees: &[&UserCredentials],
    name: &str,
    direct: bool,
) -> Result<String, String> {
    let http = reqwest::Client::builder()
        .no_proxy()
        .build()
        .map_err(|e| e.to_string())?;
    let url = server
        .homeserver_url()
        .join("_matrix/client/v3/createRoom")
        .map_err(|e| e.to_string())?;
    let invite: Vec<&str> = invitees.iter().map(|u| u.user_id.as_str()).collect();
    let mut body = json!({
        "preset": if direct { "trusted_private_chat" } else { "private_chat" },
        "is_direct": direct,
        "invite": invite,
        "initial_state": [{
            "type": "m.room.encryption",
            "state_key": "",
            "content": { "algorithm": "m.megolm.v1.aes-sha2" }
        }],
        // The override replaces the whole `events` map, so the defaults are listed too.
        "power_level_content_override": {
            "events": {
                "org.matrix.msc3401.call.member": 0,
                "m.room.name": 50,
                "m.room.power_levels": 100,
                "m.room.history_visibility": 100,
                "m.room.canonical_alias": 50,
                "m.room.avatar": 50,
                "m.room.tombstone": 100,
                "m.room.server_acl": 100,
                "m.room.encryption": 100
            }
        }
    });
    if !name.is_empty() {
        body["name"] = json!(name);
    }
    let reply = send(http.post(url).bearer_auth(&owner.access_token).json(&body)).await?;
    reply["room_id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("createRoom answered without a room id: {reply}"))
}

async fn send(request: reqwest::RequestBuilder) -> Result<serde_json::Value, String> {
    let response = request.send().await.map_err(|e| e.to_string())?;
    let status = response.status();
    let body: serde_json::Value = response.json().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("{status}: {body}"));
    }
    Ok(body)
}

fn write_env(state_dir: &Path, env_file: &Path, run: &str, envs: &[Env]) -> std::io::Result<()> {
    std::fs::create_dir_all(state_dir)?;
    let mut out = String::new();
    let _ = writeln!(out, "# Written by gacast-testenv; removed when it stops.");
    let _ = writeln!(out, "TESTENV_RUN={run}");
    let _ = writeln!(out, "TESTENV_PASSWORD={PASSWORD}");
    let _ = writeln!(out, "TESTENV_PID={}", std::process::id());
    let mut stacks = Vec::new();
    for env in envs {
        stacks.push(env.name);
        let key = env.name.to_uppercase();
        let tb = &env.testbed;
        for kind in [ServerKind::Synapse, ServerKind::Conduit] {
            if let Ok(server) = tb.homeserver(kind) {
                let which = match kind {
                    ServerKind::Synapse => "SYNAPSE",
                    ServerKind::Conduit => "CONDUIT",
                };
                let _ = writeln!(out, "TESTENV_{key}_{which}_URL={}", server.homeserver_url());
            }
        }
        if let Some(rtc) = tb.rtc() {
            let _ = writeln!(out, "TESTENV_{key}_CALL_SERVER={}", rtc.jwt_url);
        }
        if let Some(mailpit) = tb.mailpit_url() {
            let _ = writeln!(out, "TESTENV_{key}_MAILPIT_URL={mailpit}");
        }
    }
    let _ = writeln!(out, "TESTENV_STACKS=\"{}\"", stacks.join(" "));
    // Write then rename, so a reader never sees half a file.
    let tmp = env_file.with_extension("env.tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(tmp, env_file)
}

fn print_summary(envs: &[Env], env_file: &Path) {
    println!();
    for env in envs {
        println!("== {} ({})", env.name, env.testbed.run_id());
        for (label, value) in &env.lines {
            println!("   {label:<12} {value}");
        }
    }
    println!();
    println!("Each server has a room \"Lobby\" (alice, bob and carol invited) and a");
    println!("direct chat from alice to bob. Accept the invites as bob or carol.");
    if envs.iter().any(|e| {
        matches!(
            e.testbed.stack(),
            Stack::Federation | Stack::FederationRtc | Stack::FederationSplitRtc
        )
    }) {
        println!("Synapse and Conduit federate: alice on Synapse invited bob and carol on");
        println!("Conduit to \"Federated lobby\", so rooms span both servers.");
    }
    println!("Addresses are in {}.", env_file.display());
    println!("Start the app with scripts/app.sh <alice|bob|carol> [stack]. Ctrl-C here stops all.");
}

async fn shutdown(envs: Vec<Env>) {
    for env in envs {
        if let Err(e) = env.testbed.shutdown().await {
            eprintln!("gacast-testenv: cleaning up {}: {e}", env.name);
        }
    }
}
