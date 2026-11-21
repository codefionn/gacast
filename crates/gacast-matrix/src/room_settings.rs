//! Room settings: the name, topic, picture, join rule, history visibility, addresses,
//! encryption and directory listing of the open room, read for the settings dialog and
//! changed one field at a time.
//!
//! [`run`] reports the settings when a room opens and again on every change of its state.
//! Whether the room is in the room directory is not room state: it is asked once when the
//! room opens and after each change of it.

use std::sync::Arc;

use gacast_core::{
    Event, HistoryVisibility, JoinRule, RoomId, RoomSettings, SettingChange, SettingsPower,
};
use matrix_sdk::{
    Room,
    ruma::{
        OwnedRoomAliasId, OwnedRoomId,
        api::client::room::Visibility,
        events::{
            StateEventType,
            room::{
                history_visibility::HistoryVisibility as SdkHistory,
                join_rules::{AllowRule, JoinRule as SdkJoinRule, Restricted},
            },
        },
    },
};

use crate::{
    error::Error,
    service::{EventSink, Inner, active_client},
};

/// Follows the settings of the open room `room` and reports each change as
/// [`Event::RoomSettingsChanged`]. Runs while the room is open.
pub(crate) async fn run(room: RoomId, sdk_room: Room, sink: Arc<dyn EventSink>) {
    let mut info = sdk_room.subscribe_info();
    let mut published = published(&sdk_room).await;
    let mut last: Option<RoomSettings> = None;
    loop {
        let settings = read(&sdk_room, published.take()).await;
        if last.as_ref() != Some(&settings) {
            last = Some(settings.clone());
            sink.send(Event::RoomSettingsChanged {
                room: room.clone(),
                settings,
            });
        }
        if info.next().await.is_none() {
            break;
        }
    }
}

/// Reports the settings of `room` for a settings dialog opened outside the open room, a
/// space's, until [`stop_dialog`] or the next call.
pub(crate) fn watch_dialog(inner: &Arc<Inner>, room: RoomId) {
    let task = {
        let inner = inner.clone();
        crate::service::spawn_boxed(async move {
            let Ok(client) = active_client(&inner).await else {
                return;
            };
            let Some(sdk_room) = matrix_sdk::ruma::RoomId::parse(room.as_str())
                .ok()
                .and_then(|id| client.get_room(&id))
            else {
                tracing::warn!("settings of a room the client does not know");
                return;
            };
            run(room, sdk_room, inner.sink.clone()).await;
        })
    };
    let old = inner
        .settings_dialog
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .replace(task.abort_handle());
    if let Some(old) = old {
        old.abort();
    }
}

/// Ends what [`watch_dialog`] started.
pub(crate) fn stop_dialog(inner: &Inner) {
    let old = inner
        .settings_dialog
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(old) = old {
        old.abort();
    }
}

/// Whether `room` is in its server's room directory. `None` when the server does not say.
async fn published(room: &Room) -> Option<bool> {
    match room.privacy_settings().get_room_visibility().await {
        Ok(v) => Some(v == Visibility::Public),
        Err(e) => {
            tracing::info!("reading the directory listing failed: {e}");
            None
        }
    }
}

/// The settings of `room` as the local state has them.
async fn read(room: &Room, published: Option<bool>) -> RoomSettings {
    let own = room.own_user_id();
    let power = match room.power_levels().await {
        Ok(levels) => {
            let can = |ty: StateEventType| levels.user_can_send_state(own, ty);
            SettingsPower {
                name: can(StateEventType::RoomName),
                topic: can(StateEventType::RoomTopic),
                avatar: can(StateEventType::RoomAvatar),
                join_rule: can(StateEventType::RoomJoinRules),
                history: can(StateEventType::RoomHistoryVisibility),
                aliases: can(StateEventType::RoomCanonicalAlias),
                encryption: can(StateEventType::RoomEncryption),
                directory: can(StateEventType::RoomCanonicalAlias),
            }
        }
        // Not known yet: offer nothing rather than a control the server refuses.
        Err(_) => SettingsPower::default(),
    };
    RoomSettings {
        name: room.name().unwrap_or_default(),
        topic: room.topic().unwrap_or_default(),
        avatar: room.avatar_url().map(|u| u.to_string()),
        join_rule: room.join_rule().map_or(JoinRule::Invite, |r| join_rule(&r)),
        history: history(&room.history_visibility_or_default()),
        canonical_alias: room.canonical_alias().map(|a| a.to_string()),
        alt_aliases: room.alt_aliases().iter().map(ToString::to_string).collect(),
        encrypted: room.encryption_state().is_encrypted(),
        published,
        server: own.server_name().to_string(),
        power,
    }
}

fn join_rule(rule: &SdkJoinRule) -> JoinRule {
    match rule {
        SdkJoinRule::Invite => JoinRule::Invite,
        SdkJoinRule::Public => JoinRule::Public,
        SdkJoinRule::Knock => JoinRule::Knock,
        SdkJoinRule::Restricted(r) => JoinRule::Restricted(r.allow.iter().find_map(|a| match a {
            AllowRule::RoomMembership(m) => RoomId::new(m.room_id.as_str()).ok(),
            _ => None,
        })),
        _ => JoinRule::Other,
    }
}

fn history(h: &SdkHistory) -> HistoryVisibility {
    match h {
        SdkHistory::Invited => HistoryVisibility::Invited,
        SdkHistory::Joined => HistoryVisibility::Joined,
        SdkHistory::WorldReadable => HistoryVisibility::WorldReadable,
        _ => HistoryVisibility::Shared,
    }
}

fn alias(a: &str) -> Result<OwnedRoomAliasId, Error> {
    OwnedRoomAliasId::try_from(a).map_err(Error::external)
}

/// Makes `change` in `room`. The result comes back as [`Event::RoomSettingSaved`]; the new
/// state arrives through [`run`], and the directory listing with a report of its own.
pub(crate) async fn change(inner: &Inner, room: RoomId, change: SettingChange) {
    let field = change.field();
    let r = apply(inner, &room, change).await;
    let error = r.err().map(|e| {
        tracing::info!("changing the room setting {field:?} failed: {e}");
        e.user_message()
    });
    inner
        .sink
        .send(Event::RoomSettingSaved { room, field, error });
}

async fn apply(inner: &Inner, room: &RoomId, change: SettingChange) -> Result<(), Error> {
    let client = active_client(inner).await?;
    let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
    let sdk_room = client
        .get_room(&rid)
        .ok_or_else(|| Error::other("err.unknown_room"))?;
    let privacy = sdk_room.privacy_settings();
    match change {
        SettingChange::Name(name) => {
            sdk_room.set_name(name).await.map_err(Error::external)?;
        }
        SettingChange::Topic(topic) => {
            sdk_room
                .set_room_topic(&topic)
                .await
                .map_err(Error::external)?;
        }
        SettingChange::Avatar(None) => {
            sdk_room.remove_avatar().await.map_err(Error::external)?;
        }
        SettingChange::Avatar(Some(path)) => {
            let data = tokio::fs::read(&path).await.map_err(Error::external)?;
            let mime = crate::chat::mime_of(&path);
            if mime.type_() != mime::IMAGE {
                return Err(Error::other("room_settings.avatar_not_image"));
            }
            sdk_room
                .upload_avatar(&mime, data, None)
                .await
                .map_err(Error::external)?;
        }
        SettingChange::JoinRule(rule) => {
            let rule = match rule {
                JoinRule::Invite => SdkJoinRule::Invite,
                JoinRule::Public => SdkJoinRule::Public,
                JoinRule::Knock => SdkJoinRule::Knock,
                JoinRule::Restricted(Some(space)) => {
                    let space = OwnedRoomId::try_from(space.as_str()).map_err(Error::external)?;
                    SdkJoinRule::Restricted(Restricted::new(vec![AllowRule::room_membership(
                        space,
                    )]))
                }
                JoinRule::Restricted(None) | JoinRule::Other => {
                    return Err(Error::other("err.external"));
                }
            };
            privacy
                .update_join_rule(rule)
                .await
                .map_err(Error::external)?;
        }
        SettingChange::History(h) => {
            let h = match h {
                HistoryVisibility::Shared => SdkHistory::Shared,
                HistoryVisibility::Invited => SdkHistory::Invited,
                HistoryVisibility::Joined => SdkHistory::Joined,
                HistoryVisibility::WorldReadable => SdkHistory::WorldReadable,
            };
            privacy
                .update_room_history_visibility(h)
                .await
                .map_err(Error::external)?;
        }
        SettingChange::AddAlias(a) => {
            let a = alias(&a)?;
            let made = privacy
                .publish_room_alias_in_room_directory(&a)
                .await
                .map_err(Error::external)?;
            if !made {
                return Err(Error::other("room_settings.alias_taken"));
            }
            let mut alt = sdk_room.alt_aliases();
            if !alt.contains(&a) {
                alt.push(a);
            }
            privacy
                .update_canonical_alias(sdk_room.canonical_alias(), alt)
                .await
                .map_err(Error::external)?;
        }
        SettingChange::RemoveAlias(a) => {
            let a = alias(&a)?;
            let canonical = sdk_room.canonical_alias().filter(|c| *c != a);
            let alt = sdk_room
                .alt_aliases()
                .into_iter()
                .filter(|x| *x != a)
                .collect();
            privacy
                .update_canonical_alias(canonical, alt)
                .await
                .map_err(Error::external)?;
            // Only an address on the user's server is in its directory; another server's
            // stays as its owner left it.
            if a.server_name() == sdk_room.own_user_id().server_name() {
                privacy
                    .remove_room_alias_from_room_directory(&a)
                    .await
                    .map_err(Error::external)?;
            }
        }
        SettingChange::SetCanonical(new) => {
            let new = new.as_deref().map(alias).transpose()?;
            // The old main address stays an address of the room.
            let mut alt: Vec<OwnedRoomAliasId> = sdk_room
                .alt_aliases()
                .into_iter()
                .filter(|x| Some(x) != new.as_ref())
                .collect();
            if let Some(old) = sdk_room.canonical_alias()
                && Some(&old) != new.as_ref()
                && !alt.contains(&old)
            {
                alt.push(old);
            }
            privacy
                .update_canonical_alias(new, alt)
                .await
                .map_err(Error::external)?;
        }
        SettingChange::EnableEncryption => {
            sdk_room
                .enable_encryption()
                .await
                .map_err(Error::external)?;
        }
        SettingChange::Published(on) => {
            let v = if on {
                Visibility::Public
            } else {
                Visibility::Private
            };
            privacy
                .update_room_visibility(v)
                .await
                .map_err(Error::external)?;
            let mut settings = read(&sdk_room, Some(on)).await;
            settings.published = published(&sdk_room).await.or(Some(on));
            inner.sink.send(Event::RoomSettingsChanged {
                room: room.clone(),
                settings,
            });
        }
    }
    Ok(())
}
