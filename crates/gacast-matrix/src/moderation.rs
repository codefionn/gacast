//! Moderation: the open room's power levels and banned members for roles and the member menu,
//! kick, ban and unban with a reason, and reports of an event (`/rooms/{roomId}/report/{eventId}`)
//! or a room (`/rooms/{roomId}/report`, Matrix 1.13).

use std::collections::HashMap;

use gacast_core::{
    CREATOR_LEVEL, Event, Member, Moderation, ModerationAction, ReportTarget, RoomId, UserId,
};
use matrix_sdk::{
    RoomMemberships,
    ruma::{OwnedEventId, events::room::power_levels::UserPowerLevel},
};

use crate::{
    error::{Error, Result},
    service::{Inner, active_client},
};

/// The power levels and banned members of `room` as core wants them.
pub(crate) async fn read(id: &RoomId, room: &matrix_sdk::Room) -> Result<Moderation> {
    let levels = room.power_levels().await.map_err(Error::external)?;
    let own_id = room.own_user_id();
    let level = |l: UserPowerLevel| match l {
        UserPowerLevel::Infinite => CREATOR_LEVEL,
        UserPowerLevel::Int(n) => i64::from(n),
        _ => CREATOR_LEVEL,
    };
    let own = level(levels.for_user(own_id));
    let mut named = HashMap::new();
    for user in levels.users.keys() {
        if let Ok(u) = UserId::new(user.to_string()) {
            named.insert(u, level(levels.for_user(user)));
        }
    }
    // Creators of a version 12 room are not in `users`, but have unlimited power.
    for user in levels.rules.privileged_creators.iter().flatten() {
        if let Ok(u) = UserId::new(user.to_string()) {
            named.insert(u, CREATOR_LEVEL);
        }
    }
    let mut banned = Vec::new();
    for m in room.members(RoomMemberships::BAN).await? {
        let Ok(user) = UserId::new(m.user_id().to_string()) else {
            continue;
        };
        banned.push(Member {
            user,
            name: m.display_name().map(ToOwned::to_owned),
            avatar: None,
        });
    }
    banned.sort_by_cached_key(|m| {
        (
            m.name.clone().unwrap_or_default().to_lowercase(),
            m.user.clone(),
        )
    });
    Ok(Moderation {
        room: id.clone(),
        own,
        kick: i64::from(levels.kick),
        ban: i64::from(levels.ban),
        users_default: i64::from(levels.users_default),
        levels: named,
        banned,
    })
}

async fn sdk_room(inner: &Inner, room: &RoomId) -> Result<matrix_sdk::Room> {
    let client = active_client(inner).await?;
    let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
    client
        .get_room(&rid)
        .ok_or_else(|| Error::other("err.unknown_room"))
}

/// Kicks, bans or unbans `user` in `room`. An empty `reason` sends none. The answer is
/// [`Event::Moderated`]. The new roles, banned members and member list come from the open
/// room's member watcher once sync brings the change; reading the store right after the
/// server answered would only give the state from before it.
pub(crate) async fn moderate(
    inner: &Inner,
    room: RoomId,
    user: UserId,
    action: ModerationAction,
    reason: String,
) {
    let r = async {
        let sdk = sdk_room(inner, &room).await?;
        let target = matrix_sdk::ruma::UserId::parse(user.as_str()).map_err(Error::external)?;
        let reason = Some(reason.trim()).filter(|r| !r.is_empty());
        match action {
            ModerationAction::Kick => sdk.kick_user(&target, reason).await?,
            ModerationAction::Ban => sdk.ban_user(&target, reason).await?,
            ModerationAction::Unban => sdk.unban_user(&target, reason).await?,
        }
        Ok::<_, Error>(())
    }
    .await;
    let result = r.map_err(|e| {
        tracing::info!("{action:?} failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::Moderated {
        room,
        user,
        action,
        result,
    });
}

/// Reports an event or the room `room` to the homeserver's admins. A server without the
/// room report endpoint answers with an error, which the dialog shows.
pub(crate) async fn report(inner: &Inner, room: RoomId, target: ReportTarget, reason: String) {
    let r = async {
        let sdk = sdk_room(inner, &room).await?;
        let reason = reason.trim().to_owned();
        match &target {
            ReportTarget::Room => {
                sdk.report_room(reason).await?;
            }
            ReportTarget::Event(event) => {
                let eid = OwnedEventId::try_from(event.as_str()).map_err(Error::external)?;
                sdk.report_content(eid, Some(reason).filter(|r| !r.is_empty()))
                    .await?;
            }
        }
        Ok::<_, Error>(())
    }
    .await;
    if let Err(e) = &r {
        tracing::info!("the report failed: {e}");
    }
    inner.sink.send(Event::Reported {
        room,
        target,
        result: r.map_err(|e| e.user_message()),
    });
}
