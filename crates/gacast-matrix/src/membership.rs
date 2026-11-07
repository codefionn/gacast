//! Leaving and forgetting a room, inviting someone to it, and the user directory search of the
//! Invite dialog.

use std::sync::Arc;
use std::time::Duration;

use gacast_core::{
    Event, MediaRef, RoomId, RoomRights, USER_SEARCH_LIMIT, UserId, UserProfile, is_user_id,
};
use matrix_sdk::{Client, Room, RoomMemberships, ruma::events::room::power_levels::UserPowerLevel};

use crate::avatar;
use crate::error::{Error, Result};
use crate::service::{Inner, active_client};

/// The power of an admin.
const ADMIN: i32 = 100;

fn sdk_room(client: &Client, room: &RoomId) -> Result<Room> {
    let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
    client
        .get_room(&rid)
        .ok_or_else(|| Error::other("err.unknown_room"))
}

/// A creator of a room version 12 room has infinite power, which counts as admin too.
fn is_admin(level: UserPowerLevel) -> bool {
    level >= matrix_sdk::ruma::Int::from(ADMIN)
}

/// What the room's state says about the user: may they invite, are they its last admin, and
/// is it public.
pub(crate) async fn rights(room: &Room) -> RoomRights {
    let me = room.own_user_id();
    let levels = room.power_levels_or_default().await;
    let can_invite = levels.user_can_invite(me);
    let last_admin = is_admin(levels.for_user(me))
        && match room.members(RoomMemberships::JOIN).await {
            Ok(members) => members
                .iter()
                .filter(|m| m.user_id() != me)
                .all(|m| !is_admin(levels.for_user(m.user_id()))),
            // Not known: warn rather than not.
            Err(e) => {
                tracing::warn!("room members for the leave warning: {e}");
                true
            }
        };
    RoomRights {
        can_invite,
        last_admin,
        public: room.is_public() == Some(true),
    }
}

/// Answers `LoadRoomRights` with `RoomRightsChanged`. Nothing when the room is unknown.
pub(crate) async fn load_rights(inner: &Inner, room: RoomId) {
    let Ok(client) = active_client(inner).await else {
        return;
    };
    let Ok(sdk) = sdk_room(&client, &room) else {
        return;
    };
    let rights = rights(&sdk).await;
    inner.sink.send(Event::RoomRightsChanged { room, rights });
}

/// Leaves `room`, then forgets it, so it is gone from every list.
async fn leave_and_forget(inner: &Inner, room: &RoomId) -> Result<()> {
    let client = active_client(inner).await?;
    let sdk = sdk_room(&client, room)?;
    sdk.leave().await?;
    // The SDK marks the room left at once, and a server on classic sync may never send a
    // response that says so.
    inner.rooms_changed.notify_one();
    // A server that forgets on leave may refuse the forget of a room it already forgot.
    let forced = client
        .homeserver_capabilities()
        .forgets_room_when_leaving()
        .await
        .unwrap_or(false);
    if let Err(e) = sdk.forget().await {
        if forced {
            tracing::debug!("forget after leave on a server that forgets itself: {e}");
        } else {
            return Err(e.into());
        }
    }
    inner.rooms_changed.notify_one();
    Ok(())
}

/// Answers `LeaveRoom` with `RoomLeft`.
pub(crate) async fn leave(inner: &Inner, room: RoomId) {
    let error = leave_and_forget(inner, &room).await.err().map(|e| {
        tracing::warn!("leave room failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::RoomLeft { room, error });
}

/// Answers `SendInvite` with `InviteSent`.
pub(crate) async fn invite(inner: &Inner, room: RoomId, user: UserId) {
    let r = async {
        let client = active_client(inner).await?;
        let sdk = sdk_room(&client, &room)?;
        let uid = matrix_sdk::ruma::UserId::parse(user.as_str()).map_err(Error::external)?;
        sdk.invite_user_by_id(&uid).await?;
        Ok::<_, Error>(())
    }
    .await;
    let error = r.err().map(|e| {
        tracing::warn!("invite failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::InviteSent { room, user, error });
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Takes the keystroke of a `SearchUsers` in the order the commands came, before any task
/// runs, so the newest term holds the newest ticket.
pub(crate) fn search_ticket(inner: &Inner) -> (u64, u64) {
    inner
        .user_search
        .lock()
        .map(|mut d| d.input(now_ms()))
        .unwrap_or((0, 0))
}

/// Answers `SearchUsers` with `UsersFound` once the user stopped typing. A newer keystroke
/// drops this search.
pub(crate) async fn search_debounced(
    inner: Arc<Inner>,
    room: RoomId,
    term: String,
    (ticket, wait): (u64, u64),
) {
    tokio::time::sleep(Duration::from_millis(wait)).await;
    let due = inner
        .user_search
        .lock()
        .is_ok_and(|mut d| d.due(ticket, now_ms()));
    if !due {
        return;
    }
    let result = search(&inner, &term).await.map_err(|e| {
        tracing::warn!("user directory search failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::UsersFound { room, term, result });
}

/// The people the user directory finds for `term`. A whole user id comes first, from its
/// profile, even when the directory does not list it.
async fn search(inner: &Inner, term: &str) -> Result<Vec<UserProfile>> {
    let client = active_client(inner).await?;
    let mut out = Vec::new();
    if is_user_id(term)
        && let Ok(uid) = matrix_sdk::ruma::UserId::parse(term)
    {
        let (name, avatar) = match client.account().fetch_user_profile_of(&uid).await {
            Ok(p) => (
                p.get("displayname")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                p.get("avatar_url")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            ),
            Err(e) => {
                tracing::debug!("profile of {uid}: {e}");
                (None, None)
            }
        };
        out.push((uid.to_string(), name, avatar));
    }
    let found = client.search_users(term, USER_SEARCH_LIMIT).await;
    match found {
        Ok(resp) => {
            for u in resp.results {
                if out.iter().any(|(id, ..)| *id == u.user_id.as_str()) {
                    continue;
                }
                out.push((
                    u.user_id.to_string(),
                    u.display_name,
                    u.avatar_url.map(|a| a.to_string()),
                ));
            }
        }
        // A typed id still shows when the directory fails.
        Err(e) if out.is_empty() => return Err(e.into()),
        Err(e) => tracing::warn!("user directory search failed: {e}"),
    }
    let mut profiles = Vec::with_capacity(out.len());
    for (id, name, avatar_url) in out {
        let Ok(user) = UserId::new(id) else { continue };
        let avatar = match avatar_url {
            Some(mxc) => {
                let thumbnail = avatar::fetch_thumbnail(&client, &mxc).await.ok();
                Some(MediaRef { mxc, thumbnail })
            }
            None => None,
        };
        profiles.push(UserProfile { user, name, avatar });
    }
    Ok(profiles)
}
