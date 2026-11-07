//! Push rules through the SDK's [`NotificationSettings`].
//!
//! The writers ([`set_room_mode`], [`set_default_mode`], [`add_keyword`], [`remove_keyword`],
//! [`set_room_mention`]) change the rules on the server and log a failure. They report
//! nothing themselves: [`run`] reads the rules again each time the SDK says they changed
//! (the `m.push_rules` account data in a sync response) and tells core what the server holds.
//!
//! The account defaults are kept for encrypted and unencrypted rooms alike, so gacast reads
//! the unencrypted one and writes both. `@room` mentions have two rules: the current
//! `.m.rule.is_room_mention` (`m.mentions.room`) and the older `.m.rule.roomnotif` (the
//! `@room` text). gacast turns both on or off, skipping one the server does not have.

use std::sync::Arc;

use gacast_core::{Event, NotificationMode, PushRules, RoomId};
use matrix_sdk::{
    Client,
    notification_settings::{IsEncrypted, IsOneToOne, NotificationSettings, RoomNotificationMode},
    ruma::{OwnedUserId, push::RuleKind},
};

use crate::{
    error::Error,
    service::{EventSink, Inner, active_client},
};

const IS_ROOM_MENTION: &str = ".m.rule.is_room_mention";
const ROOM_NOTIF: &str = ".m.rule.roomnotif";

fn to_sdk(mode: NotificationMode) -> RoomNotificationMode {
    match mode {
        NotificationMode::AllMessages => RoomNotificationMode::AllMessages,
        NotificationMode::MentionsAndKeywords => RoomNotificationMode::MentionsAndKeywordsOnly,
        NotificationMode::Mute => RoomNotificationMode::Mute,
    }
}

fn from_sdk(mode: RoomNotificationMode) -> NotificationMode {
    match mode {
        RoomNotificationMode::AllMessages => NotificationMode::AllMessages,
        RoomNotificationMode::MentionsAndKeywordsOnly => NotificationMode::MentionsAndKeywords,
        RoomNotificationMode::Mute => NotificationMode::Mute,
    }
}

/// One `NotificationSettings` per signed-in user, held while a change runs.
///
/// The SDK builds each new `NotificationSettings` from the rules of the last sync. Two quick
/// changes made through fresh ones would both start from the rules before the first change, and
/// the second would undo the first. One kept instance updates its own rules after each change
/// and hears later syncs, and the lock runs the changes one after the other.
#[derive(Default)]
pub(crate) struct Writer(tokio::sync::Mutex<Option<(OwnedUserId, NotificationSettings)>>);

/// The kept settings of the active user, locked until the guard drops.
async fn settings(
    inner: &Inner,
) -> crate::Result<tokio::sync::MappedMutexGuard<'_, NotificationSettings>> {
    let client = active_client(inner).await?;
    let user = client
        .user_id()
        .ok_or_else(|| Error::other("err.not_signed_in"))?
        .to_owned();
    let mut kept = inner.push_settings.0.lock().await;
    if kept.as_ref().map(|(u, _)| u) != Some(&user) {
        *kept = Some((user, client.notification_settings().await));
    }
    Ok(tokio::sync::MutexGuard::map(kept, |k| {
        &mut k.as_mut().expect("set above").1
    }))
}

fn log(what: &str, r: crate::Result<()>) {
    if let Err(e) = r {
        tracing::warn!("{what} failed: {e}");
    }
}

/// Sets `room`'s own mode, or removes its own rules for `None` so it follows the default.
pub(crate) async fn set_room_mode(inner: &Inner, room: &RoomId, mode: Option<NotificationMode>) {
    let r = async {
        let id = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
        let s = settings(inner).await?;
        match mode {
            Some(mode) => s.set_room_notification_mode(&id, to_sdk(mode)).await,
            None => s.delete_user_defined_room_rules(&id).await,
        }
        .map_err(Error::external)
    }
    .await;
    log(&format!("setting the notification mode of {room:?}"), r);
}

/// Sets the default for one-to-one rooms (`dm`) or for the others, encrypted or not.
pub(crate) async fn set_default_mode(inner: &Inner, dm: bool, mode: NotificationMode) {
    let r = async {
        let s = settings(inner).await?;
        for encrypted in [false, true] {
            s.set_default_room_notification_mode(
                IsEncrypted::from(encrypted),
                IsOneToOne::from(dm),
                to_sdk(mode),
            )
            .await
            .map_err(Error::external)?;
        }
        Ok(())
    }
    .await;
    log("setting the default notification mode", r);
}

pub(crate) async fn add_keyword(inner: &Inner, keyword: String) {
    let r = async {
        settings(inner)
            .await?
            .add_keyword(keyword)
            .await
            .map_err(Error::external)
    }
    .await;
    log("adding a keyword", r);
}

pub(crate) async fn remove_keyword(inner: &Inner, keyword: String) {
    let r = async {
        settings(inner)
            .await?
            .remove_keyword(&keyword)
            .await
            .map_err(Error::external)
    }
    .await;
    log("removing a keyword", r);
}

/// Turns both `@room` rules on or off. Fails only when the server has neither.
pub(crate) async fn set_room_mention(inner: &Inner, on: bool) {
    let r = async {
        let s = settings(inner).await?;
        let mut last = None;
        let mut any = false;
        for rule in [IS_ROOM_MENTION, ROOM_NOTIF] {
            match s.set_push_rule_enabled(RuleKind::Override, rule, on).await {
                Ok(()) => any = true,
                Err(e) => last = Some(e),
            }
        }
        match (any, last) {
            (false, Some(e)) => Err(Error::external(e)),
            _ => Ok(()),
        }
    }
    .await;
    log("setting @room notifications", r);
}

async fn read_rules(s: &NotificationSettings) -> PushRules {
    let default =
        |dm: bool| s.get_default_room_notification_mode(IsEncrypted::No, IsOneToOne::from(dm));
    let room_mention = match s
        .is_push_rule_enabled(RuleKind::Override, IS_ROOM_MENTION)
        .await
    {
        Ok(on) => on,
        Err(_) => s
            .is_push_rule_enabled(RuleKind::Override, ROOM_NOTIF)
            .await
            .unwrap_or(true),
    };
    PushRules {
        dm_default: from_sdk(default(true).await),
        group_default: from_sdk(default(false).await),
        keywords: s.enabled_keywords().await.into_iter().collect(),
        room_mention,
    }
}

/// Reports the account's push settings and each room's own mode to core, then again after
/// every change the SDK announces. A lagged receiver just reads everything again.
pub(crate) async fn run(client: Client, sink: Arc<dyn EventSink>) {
    let s = client.notification_settings().await;
    let mut changes = s.subscribe_to_changes();
    let mut known: std::collections::BTreeMap<RoomId, NotificationMode> = Default::default();
    let mut rules: Option<PushRules> = None;
    loop {
        let now = read_rules(&s).await;
        if rules.as_ref() != Some(&now) {
            sink.send(Event::PushRulesChanged(now.clone()));
            rules = Some(now);
        }
        let mut modes = std::collections::BTreeMap::new();
        for raw in s.get_rooms_with_user_defined_rules(None).await {
            let Ok(sdk_id) = matrix_sdk::ruma::RoomId::parse(&raw) else {
                continue;
            };
            let Ok(id) = RoomId::new(raw) else { continue };
            if let Some(mode) = s.get_user_defined_room_notification_mode(&sdk_id).await {
                modes.insert(id, from_sdk(mode));
            }
        }
        for (room, mode) in &modes {
            if known.get(room) != Some(mode) {
                sink.send(Event::RoomNotificationModeChanged {
                    room: room.clone(),
                    mode: Some(*mode),
                });
            }
        }
        for room in known.keys().filter(|r| !modes.contains_key(*r)) {
            sink.send(Event::RoomNotificationModeChanged {
                room: room.clone(),
                mode: None,
            });
        }
        known = modes;
        use tokio::sync::broadcast::error::RecvError::{Closed, Lagged};
        match changes.recv().await {
            Ok(()) | Err(Lagged(_)) => {}
            Err(Closed) => return,
        }
    }
}
