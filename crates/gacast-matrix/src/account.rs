//! The server work behind the Account page: changing the password and writing the account's
//! data to a file.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

use gacast_core::Event;
use gacast_core::Message;
use matrix_sdk::{
    Client, Room,
    room::MessagesOptions,
    ruma::{
        UInt,
        api::client::{
            account::change_password,
            discovery::get_authorization_server_metadata::v1::AccountManagementActionData,
            filter::FilterDefinition,
            sync::sync_events,
            uiaa::{self, AuthType},
        },
    },
};
use serde_json::{Value, json};
use tokio::{
    io::AsyncWriteExt,
    task::{AbortHandle, JoinHandle},
};
use zeroize::Zeroizing;

use crate::{
    error::{Error, Result},
    service::EventSink,
};

/// How often the homeserver is asked whether the user confirmed in the browser.
const CONFIRM_POLL: Duration = Duration::from_secs(2);
/// How long a confirmation in the browser may take.
const CONFIRM_WAIT: Duration = Duration::from_secs(10 * 60);
/// Events per `/messages` request of the download.
const PAGE: u32 = 100;

/// The password change and the download that are running, so a cancel, an account switch or a
/// sign-out can stop them.
#[derive(Default)]
pub(crate) struct Jobs {
    password: Mutex<Option<AbortHandle>>,
    export: Mutex<Option<(JoinHandle<()>, PathBuf)>>,
}

impl Jobs {
    pub(crate) fn set_password(&self, handle: AbortHandle) {
        let old = lock(&self.password).replace(handle);
        if let Some(old) = old {
            old.abort();
        }
    }

    pub(crate) fn set_export(&self, handle: JoinHandle<()>, path: PathBuf) {
        let old = lock(&self.export).replace((handle, path));
        if let Some((old, _)) = old {
            old.abort();
        }
    }

    /// Stops waiting for the confirmation in the browser.
    pub(crate) fn stop_password(&self) {
        if let Some(handle) = lock(&self.password).take() {
            handle.abort();
        }
    }

    /// Stops a running download and removes what it wrote. A finished download keeps its file.
    pub(crate) fn stop_export(&self) {
        let Some((handle, path)) = lock(&self.export).take() else {
            return;
        };
        if handle.is_finished() {
            return;
        }
        handle.abort();
        // The file goes once the task has let go of it.
        tokio::spawn(async move {
            let _ = handle.await;
            if let Err(e) = tokio::fs::remove_file(&path).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!("could not remove the unfinished download: {e}");
            }
        });
    }

    pub(crate) fn stop_all(&self) {
        self.stop_password();
        self.stop_export();
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn password_request(new: &str, auth: Option<uiaa::AuthData>) -> change_password::v3::Request {
    let mut request = change_password::v3::Request::new(new.to_owned());
    // The other sessions stay signed in. Signing them out would cost each of them its keys.
    request.logout_devices = false;
    request.auth = auth;
    request
}

/// Changes the password of an account whose homeserver keeps it.
///
/// The homeserver says how the user proves it is them. With a password stage and `current`, the
/// old password does. With an SSO stage, the browser opens the homeserver's confirmation page
/// and this waits until the user went through it.
pub(crate) async fn change_password(
    client: &Client,
    sink: &dyn EventSink,
    current: Option<&Zeroizing<String>>,
    new: &Zeroizing<String>,
) -> Result<()> {
    let me = client
        .user_id()
        .ok_or_else(|| Error::other("err.not_signed_in"))?;
    let err = match client.send(password_request(new, None)).await {
        Ok(_) => return Ok(()),
        Err(e) => e,
    };
    let Some(info) = err.as_uiaa_response() else {
        return Err(err.into());
    };
    let offers = |stage: AuthType| info.flows.iter().any(|f| f.stages == [stage.clone()]);
    if let Some(current) = current
        && offers(AuthType::Password)
    {
        let mut auth = uiaa::Password::new(
            uiaa::UserIdentifier::Matrix(uiaa::MatrixUserIdentifier::new(
                me.localpart().to_owned(),
            )),
            current.to_string(),
        );
        auth.session = info.session.clone();
        let auth = uiaa::AuthData::Password(auth);
        return match client.send(password_request(new, Some(auth))).await {
            Ok(_) => Ok(()),
            // The server asks again: the password was refused.
            Err(e) if e.as_uiaa_response().is_some() => Err(Error::other("err.wrong_password")),
            Err(e) => Err(e.into()),
        };
    }
    if offers(AuthType::Sso) {
        let session = info
            .session
            .clone()
            .ok_or_else(|| Error::other("err.no_confirm_session"))?;
        return confirm_in_browser(client, sink, new, session).await;
    }
    if offers(AuthType::Password) {
        return Err(Error::other("err.enter_current_password"));
    }
    let stages: Vec<String> = info
        .flows
        .iter()
        .map(|f| {
            f.stages
                .iter()
                .map(|s| s.as_str().to_owned())
                .collect::<Vec<_>>()
                .join(" + ")
        })
        .collect();
    Err(Error::other(
        Message::new("err.confirm_unsupported").with("stages", stages.join(" or ")),
    ))
}

/// The SSO stage of user-interactive auth: the user confirms on the homeserver's fallback page,
/// and the request goes through once repeated with the session alone.
async fn confirm_in_browser(
    client: &Client,
    sink: &dyn EventSink,
    new: &Zeroizing<String>,
    session: String,
) -> Result<()> {
    let mut url = client
        .homeserver()
        .join("_matrix/client/v3/auth/m.login.sso/fallback/web")
        .map_err(Error::external)?;
    url.query_pairs_mut().append_pair("session", &session);
    sink.send(Event::PasswordBrowserUrl { url: url.into() });
    let started = tokio::time::Instant::now();
    loop {
        tokio::time::sleep(CONFIRM_POLL).await;
        let auth = uiaa::AuthData::fallback_acknowledgement(session.clone());
        match client.send(password_request(new, Some(auth))).await {
            Ok(_) => return Ok(()),
            // Still unconfirmed.
            Err(e) if e.as_uiaa_response().is_some() => {
                if started.elapsed() > CONFIRM_WAIT {
                    return Err(Error::other("err.confirm_timeout"));
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Sends the browser to the account page of the authorization server, which owns the password
/// of an OAuth account.
pub(crate) async fn manage_password(client: &Client, sink: &dyn EventSink) -> Result<()> {
    let meta = client.oauth().cached_server_metadata().await?;
    let url = meta
        .account_management_url_with_action(AccountManagementActionData::Profile)
        .ok_or_else(|| Error::other("err.no_account_page"))?;
    sink.send(Event::PasswordBrowserUrl { url: url.into() });
    Ok(())
}

/// Writes the account's data to `path` as one JSON document: the profile, the sessions, the
/// account data the server keeps, and every joined room with the events the user sent there.
/// Events of encrypted rooms are written decrypted where this session has the keys.
///
/// A failure leaves no file behind.
pub(crate) async fn export(client: &Client, sink: &dyn EventSink, path: &Path) -> Result<()> {
    let r = export_inner(client, sink, path).await;
    if r.is_err() {
        let _ = tokio::fs::remove_file(path).await;
    }
    r
}

async fn export_inner(client: &Client, sink: &dyn EventSink, path: &Path) -> Result<()> {
    let me = client
        .user_id()
        .ok_or_else(|| Error::other("err.not_signed_in"))?
        .to_owned();
    // The caller made the file and with it decided who may read it. Never created here: a
    // download that was cancelled and removed must not come back through a late open.
    let file = tokio::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .await?;
    let mut out = tokio::io::BufWriter::new(file);

    let account = client.account();
    let head = json!({
        "format": "gacast-export",
        "version": 1,
        "exported_at": now_ms(),
        "account": {
            "user_id": me.as_str(),
            "device_id": client.device_id().map(|d| d.as_str().to_owned()),
            "homeserver": client.homeserver().as_str(),
            "display_name": account.get_display_name().await?,
            "avatar_url": account.get_avatar_url().await?.map(|u| u.to_string()),
        },
        "sessions": sessions(client).await?,
        "account_data": account_data(client).await?,
    });
    // The head without its closing brace, then the rooms as they are read.
    let head = serde_json::to_string_pretty(&head)?;
    out.write_all(head.trim_end_matches('}').trim_end().as_bytes())
        .await?;
    out.write_all(b",\n  \"rooms\": [").await?;

    let rooms = client.joined_rooms();
    let total = u32::try_from(rooms.len()).unwrap_or(u32::MAX);
    sink.send(Event::ExportProgress { done: 0, total });
    for (i, room) in rooms.iter().enumerate() {
        let entry = room_entry(room, &me).await;
        out.write_all(if i == 0 { b"\n" } else { b",\n" }).await?;
        out.write_all(serde_json::to_string(&entry)?.as_bytes())
            .await?;
        let done = u32::try_from(i + 1).unwrap_or(u32::MAX);
        sink.send(Event::ExportProgress { done, total });
    }
    out.write_all(b"\n  ]\n}\n").await?;
    out.flush().await?;
    out.into_inner().sync_all().await?;
    Ok(())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

async fn sessions(client: &Client) -> Result<Vec<Value>> {
    Ok(client
        .devices()
        .await?
        .devices
        .into_iter()
        .map(|d| {
            json!({
                "device_id": d.device_id.as_str(),
                "display_name": d.display_name,
                "last_seen_ip": d.last_seen_ip,
                "last_seen_ts": d.last_seen_ts.map(|t| u64::from(t.0)),
            })
        })
        .collect())
}

/// Every global account data event, by type. One `/sync` without a position and with a filter
/// that leaves out the rooms and presence returns them all, and the client's own sync does not
/// see it.
async fn account_data(client: &Client) -> Result<Value> {
    let filter: FilterDefinition = serde_json::from_value(json!({
        "room": { "rooms": [] },
        "presence": { "not_types": ["*"] },
    }))?;
    let mut request = sync_events::v3::Request::new();
    request.filter = Some(sync_events::v3::Filter::FilterDefinition(filter));
    request.timeout = Some(Duration::ZERO);
    let response = client.send(request).await?;
    let mut out = serde_json::Map::new();
    for raw in response.account_data.events {
        let Ok(Value::Object(mut event)) = serde_json::from_str::<Value>(raw.json().get()) else {
            continue;
        };
        let (Some(Value::String(kind)), Some(content)) =
            (event.remove("type"), event.remove("content"))
        else {
            continue;
        };
        out.insert(kind, content);
    }
    Ok(Value::Object(out))
}

/// One room of the download. A room whose history the server refuses is listed with the reason
/// in place of its messages, so one room cannot fail the whole download.
async fn room_entry(room: &Room, me: &matrix_sdk::ruma::UserId) -> Value {
    let name = room.display_name().await.ok().map(|n| n.to_string());
    let mut entry = json!({
        "room_id": room.room_id().as_str(),
        "name": name,
        "topic": room.topic(),
        "canonical_alias": room.canonical_alias().map(|a| a.to_string()),
        "direct": room.is_direct().await.unwrap_or(false),
        "encrypted": room.encryption_state().is_encrypted(),
    });
    match sent_events(room, me).await {
        Ok(events) => entry["sent_events"] = Value::Array(events),
        Err(e) => {
            tracing::warn!("download: no history of {}: {e}", room.room_id());
            entry["error"] = Value::String(e.to_string());
        }
    }
    entry
}

/// The events `me` sent to `room`, oldest first. The server filters by sender, and the events
/// are checked again here, because not every server honors the filter.
async fn sent_events(room: &Room, me: &matrix_sdk::ruma::UserId) -> Result<Vec<Value>> {
    let mut events = Vec::new();
    let mut from: Option<String> = None;
    loop {
        let mut options = MessagesOptions::backward().from(from.as_deref());
        options.limit = UInt::from(PAGE);
        options.filter.senders = Some(vec![me.to_owned()]);
        let page = room.messages(options).await?;
        for event in &page.chunk {
            if let Some(value) = sent_event(event, me) {
                events.push(value);
            }
        }
        match page.end {
            // A server that hands the same position back has nothing older.
            Some(end) if from.as_deref() != Some(end.as_str()) => from = Some(end),
            _ => break,
        }
    }
    events.reverse();
    Ok(events)
}

/// What the download keeps of one event, or `None` for somebody else's.
fn sent_event(
    event: &matrix_sdk::deserialized_responses::TimelineEvent,
    me: &matrix_sdk::ruma::UserId,
) -> Option<Value> {
    use matrix_sdk::deserialized_responses::TimelineEventKind;
    let Value::Object(mut raw) = serde_json::from_str::<Value>(event.raw().json().get()).ok()?
    else {
        return None;
    };
    if raw.get("sender").and_then(Value::as_str) != Some(me.as_str()) {
        return None;
    }
    let mut out = serde_json::Map::new();
    for key in [
        "event_id",
        "origin_server_ts",
        "type",
        "state_key",
        "content",
    ] {
        if let Some(value) = raw.remove(key) {
            out.insert(key.to_owned(), value);
        }
    }
    match &event.kind {
        TimelineEventKind::Decrypted(_) => {
            out.insert("encrypted".to_owned(), Value::Bool(true));
        }
        // This session has no key for it: the ciphertext is all there is.
        TimelineEventKind::UnableToDecrypt { .. } => {
            out.insert("encrypted".to_owned(), Value::Bool(true));
            out.insert("undecrypted".to_owned(), Value::Bool(true));
        }
        TimelineEventKind::PlainText { .. } => {}
    }
    Some(Value::Object(out))
}
