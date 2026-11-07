//! Power levels editor: reads the room's `m.room.power_levels` into core's
//! [`PowerLevels`], and writes a [`PowerChange`] over the current levels as one state event.
//!
//! Only the changed values are written over the levels the store holds at save time, so a
//! change someone else made while the editor was open stays.

use std::collections::{BTreeMap, BTreeSet};

use gacast_core::{Event, LoadedPowers, PowerChange, PowerField, PowerLevels, RoomId, UserId};
use matrix_sdk::{
    Room,
    ruma::{
        Int, OwnedUserId,
        events::{
            StateEventType,
            room::power_levels::{RoomPowerLevels, RoomPowerLevelsEventContent},
        },
    },
};

use crate::{
    error::{Error, Result},
    service::{Inner, active_client},
};

async fn sdk_room(inner: &Inner, room: &RoomId) -> Result<Room> {
    let client = active_client(inner).await?;
    let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
    client
        .get_room(&rid)
        .ok_or_else(|| Error::other("err.unknown_room"))
}

/// The levels as core sees them. The creators of a version 12 room go to `creators`, at
/// [`gacast_core::CREATOR_LEVEL`], whether or not the user looks at them.
pub(crate) fn to_core(levels: &RoomPowerLevels) -> PowerLevels {
    let users: BTreeMap<UserId, i64> = levels
        .users
        .iter()
        .filter_map(|(u, l)| Some((UserId::new(u.as_str()).ok()?, i64::from(*l))))
        .collect();
    let creators: BTreeSet<UserId> = levels
        .rules
        .privileged_creators
        .iter()
        .flatten()
        .filter_map(|u| UserId::new(u.as_str()).ok())
        .collect();
    PowerLevels {
        users,
        creators,
        users_default: levels.users_default.into(),
        messages: levels.events_default.into(),
        invite: levels.invite.into(),
        kick: levels.kick.into(),
        ban: levels.ban.into(),
        redact: levels.redact.into(),
        settings: levels.state_default.into(),
        notify_room: levels.notifications.room.into(),
    }
}

/// `change` written over `levels`.
pub(crate) fn apply(levels: &mut RoomPowerLevels, change: &PowerChange) -> Result<()> {
    let int = |v: i64| Int::new(v).ok_or_else(|| Error::other("power.err.range"));
    if let Some((user, l)) = &change.member {
        let user = OwnedUserId::try_from(user.as_str()).map_err(Error::external)?;
        if *l == i64::from(levels.users_default) {
            levels.users.remove(&user);
        } else {
            levels.users.insert(user, int(*l)?);
        }
    }
    for (field, l) in &change.requirements {
        let v = int(*l)?;
        match field {
            PowerField::Member => {}
            PowerField::Messages => levels.events_default = v,
            PowerField::Invite => levels.invite = v,
            PowerField::Kick => levels.kick = v,
            PowerField::Ban => levels.ban = v,
            PowerField::Redact => levels.redact = v,
            PowerField::Settings => levels.state_default = v,
            PowerField::NotifyRoom => levels.notifications.room = v,
        }
    }
    Ok(())
}

/// Reads the levels of `room` for the editor. The answer is [`Event::PowerLevelsLoaded`].
pub(crate) async fn load(inner: &Inner, room: RoomId) {
    let r = async {
        let sdk = sdk_room(inner, &room).await?;
        let own = sdk.own_user_id().to_owned();
        let levels = sdk.power_levels_or_default().await;
        let core = to_core(&levels);
        let editable = levels.user_can_send_state(&own, StateEventType::RoomPowerLevels);
        Ok::<_, Error>(LoadedPowers {
            levels: core,
            own: UserId::new(own.as_str()).map_err(Error::external)?,
            editable,
        })
    }
    .await;
    let result = r.map_err(|e| {
        tracing::info!("reading the power levels failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::PowerLevelsLoaded { room, result });
}

/// Writes `change` over the current levels of `room`. The answer is
/// [`Event::PowerLevelsSaved`].
pub(crate) async fn save(inner: &Inner, room: RoomId, change: PowerChange) {
    let r = async {
        let sdk = sdk_room(inner, &room).await?;
        let mut levels = sdk.power_levels_or_default().await;
        apply(&mut levels, &change)?;
        let content = RoomPowerLevelsEventContent::try_from(levels).map_err(Error::external)?;
        sdk.send_state_event(content)
            .await
            .map_err(Error::external)?;
        Ok::<_, Error>(())
    }
    .await;
    let error = r.err().map(|e| {
        tracing::info!("saving the power levels failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::PowerLevelsSaved { room, error });
}
