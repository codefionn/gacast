//! Knocking: asking to join a knock room, and the requests to join of an open room with
//! their answers (approve invites, deny kicks).

use std::sync::Arc;

use futures_util::StreamExt as _;
use gacast_core::{Event, KnockRequest, KnockRequests, Message, RoomId, UserId};
use matrix_sdk::Client;

use crate::EventSink;
use crate::error::{Error, Result};

/// Knocks on the room at `address`, with `reason` if given.
pub(crate) async fn knock(client: &Client, address: &str, reason: Option<String>) -> Result<()> {
    let target = crate::join::parse(address)?;
    client.knock(target.id, reason, target.via).await?;
    Ok(())
}

/// Sends the requests to join of `room` while it is open, each time they change or the
/// power levels change what the user may answer.
pub(crate) async fn run(id: RoomId, room: matrix_sdk::Room, sink: Arc<dyn EventSink>) {
    let (stream, cleanup) = match room.subscribe_to_knock_requests().await {
        Ok(s) => s,
        Err(e) => {
            tracing::debug!("no knock requests for {id}: {e}");
            return;
        }
    };
    // The cleanup task lives as long as this one.
    let _cleanup = AbortOnDrop(cleanup);
    let mut stream = std::pin::pin!(stream);
    // A new power levels event comes with a room info update, as any state does.
    let mut info = room.subscribe_info();
    let mut requests: Option<Vec<KnockRequest>> = None;
    let mut last: Option<KnockRequests> = None;
    loop {
        tokio::select! {
            list = stream.next() => {
                let Some(list) = list else { return };
                requests = Some(
                    list.into_iter()
                        .filter_map(|r| {
                            let info = r.member_info;
                            Some(KnockRequest {
                                user: UserId::new(info.user_id.to_string()).ok()?,
                                name: info.display_name,
                                avatar: info.avatar_url.map(|u| u.to_string()),
                                reason: info.reason,
                            })
                        })
                        .collect(),
                );
            }
            changed = info.next() => {
                if changed.is_none() {
                    return;
                }
            }
        }
        // Nothing to answer until the first list came.
        let Some(requests) = requests.clone() else {
            continue;
        };
        let (can_invite, can_kick) = match room.power_levels().await {
            Ok(levels) => (
                levels.user_can_invite(room.own_user_id()),
                levels.user_can_kick(room.own_user_id()),
            ),
            Err(_) => (false, false),
        };
        let next = KnockRequests {
            room: id.clone(),
            requests,
            can_invite,
            can_kick,
        };
        if last.as_ref() != Some(&next) {
            sink.send(Event::KnockRequestsChanged(next.clone()));
            last = Some(next);
        }
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn joined_room(client: &Client, room: &RoomId) -> Result<matrix_sdk::Room> {
    let rid = matrix_sdk::ruma::RoomId::parse(room.as_str())
        .map_err(|_| Error::other(Message::new("err.knock_answer")))?;
    client
        .get_room(&rid)
        .ok_or_else(|| Error::other(Message::new("err.knock_answer")))
}

fn user_id(user: &UserId) -> Result<matrix_sdk::ruma::OwnedUserId> {
    matrix_sdk::ruma::OwnedUserId::try_from(user.as_str())
        .map_err(|_| Error::other(Message::new("err.knock_answer")))
}

/// Lets `user` into `room`: an invite.
pub(crate) async fn approve(client: &Client, room: &RoomId, user: &UserId) -> Result<()> {
    joined_room(client, room)?
        .invite_user_by_id(&user_id(user)?)
        .await?;
    Ok(())
}

/// Turns `user` away from `room`: a kick, with `reason` if given.
pub(crate) async fn deny(
    client: &Client,
    room: &RoomId,
    user: &UserId,
    reason: Option<&str>,
) -> Result<()> {
    joined_room(client, room)?
        .kick_user(&user_id(user)?, reason)
        .await?;
    Ok(())
}

/// The rooms the client has knocked on and that have not answered: the server's view of
/// pending knocks.
fn knocked_rooms(client: &Client) -> std::collections::BTreeSet<RoomId> {
    client
        .rooms()
        .into_iter()
        .filter(|r| r.state() == matrix_sdk::RoomState::Knocked)
        .filter_map(|r| RoomId::new(r.room_id().to_string()).ok())
        .collect()
}

/// Sends [`Event::KnockedRooms`] at start and after each sync that changes the set. An
/// approval turns the room to invited and a denial to left, so either ends the pending
/// state, and a restart picks up knocks that still wait.
pub(crate) async fn watch(client: Client, sink: Arc<dyn EventSink>) {
    let mut updates = client.subscribe_to_all_room_updates();
    let mut last = None;
    loop {
        let now = knocked_rooms(&client);
        if last.as_ref() != Some(&now) {
            sink.send(Event::KnockedRooms(now.clone()));
            last = Some(now);
        }
        use tokio::sync::broadcast::error::RecvError::{Closed, Lagged};
        match updates.recv().await {
            Ok(_) | Err(Lagged(_)) => {}
            Err(Closed) => return,
        }
    }
}
