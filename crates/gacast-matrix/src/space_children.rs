//! Adds joined rooms to a space and removes them: `m.space.child` in the space and, where the
//! user may send it, `m.space.parent` in the room. The room lists change once sync brings the
//! new state.

use gacast_core::{Event, RoomId};
use matrix_sdk::{
    Client, Room,
    ruma::{
        OwnedServerName,
        api::{client::state::get_state_event_for_key, error::ErrorKind},
        events::{
            StateEventType,
            space::{child::SpaceChildEventContent, parent::SpaceParentEventContent},
        },
    },
};
use serde_json::json;

use crate::{
    error::{Error, Result},
    service::{Inner, active_client},
};

fn sdk_room(client: &Client, id: &RoomId, missing: &'static str) -> Result<Room> {
    let rid = matrix_sdk::ruma::RoomId::parse(id.as_str()).map_err(Error::external)?;
    client.get_room(&rid).ok_or_else(|| Error::other(missing))
}

/// Whether the user may send state events of `kind` in `room`.
async fn may_send(client: &Client, room: &Room, kind: StateEventType) -> bool {
    let Some(me) = client.user_id() else {
        return false;
    };
    room.power_levels_or_default()
        .await
        .user_can_send_state(me, kind)
}

fn via(client: &Client) -> Result<Vec<OwnedServerName>> {
    Ok(vec![
        client
            .user_id()
            .ok_or_else(|| Error::other("err.not_signed_in"))?
            .server_name()
            .to_owned(),
    ])
}

/// Adds each of `rooms` to `space`. A room whose `m.space.parent` the user may not send gets
/// only the child event. Stops at the first refusal. The answer is
/// [`Event::SpaceChildrenChanged`].
pub(crate) async fn add(inner: &Inner, space: RoomId, rooms: Vec<RoomId>) {
    let r = async {
        let client = active_client(inner).await?;
        let parent = sdk_room(&client, &space, "err.unknown_space")?;
        let via = via(&client)?;
        for id in &rooms {
            let child = sdk_room(&client, id, "err.unknown_room")?;
            parent
                .send_state_event_for_key(child.room_id(), SpaceChildEventContent::new(via.clone()))
                .await?;
            if may_send(&client, &child, StateEventType::SpaceParent).await {
                let mut content = SpaceParentEventContent::new(via.clone());
                content.canonical = true;
                child
                    .send_state_event_for_key(parent.room_id(), content)
                    .await?;
            }
        }
        Ok::<_, Error>(())
    }
    .await;
    report(inner, space, r);
}

/// Whether `child` names `space` in an `m.space.parent` event. The store answers when it has
/// the event; a room whose state has not synced it yet asks the server, so a parent sent from
/// another client a moment ago still counts.
async fn has_parent(
    client: &Client,
    child: &Room,
    space: &matrix_sdk::ruma::RoomId,
) -> Result<bool> {
    let stored = child
        .get_state_event(StateEventType::SpaceParent, space.as_str())
        .await
        .ok()
        .flatten();
    if stored.is_some() {
        return Ok(true);
    }
    let req = get_state_event_for_key::v3::Request::new(
        child.room_id().to_owned(),
        StateEventType::SpaceParent,
        space.as_str().to_owned(),
    );
    match client.send(req).await {
        // An emptied parent is `{}`: the room was removed before.
        Ok(resp) => Ok(
            serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(
                resp.event_or_content.get(),
            )
            .is_ok_and(|content| !content.is_empty()),
        ),
        Err(e) if matches!(e.client_api_error_kind(), Some(ErrorKind::NotFound)) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Removes `room` from `space`: an empty `m.space.child`, and an empty `m.space.parent` when
/// the user may send it and the room has one. The answer is [`Event::SpaceChildrenChanged`].
pub(crate) async fn remove(inner: &Inner, space: RoomId, room: RoomId) {
    let r = async {
        let client = active_client(inner).await?;
        let parent = sdk_room(&client, &space, "err.unknown_space")?;
        let child = sdk_room(&client, &room, "err.unknown_room")?;
        let key = child.room_id().as_str();
        // Empty content is how the spec removes a child or parent; the typed contents always
        // carry `via`, so send raw JSON.
        parent
            .send_state_event_raw("m.space.child", key, json!({}))
            .await?;
        if may_send(&client, &child, StateEventType::SpaceParent).await
            && has_parent(&client, &child, parent.room_id()).await?
        {
            child
                .send_state_event_raw("m.space.parent", parent.room_id().as_str(), json!({}))
                .await?;
        }
        Ok::<_, Error>(())
    }
    .await;
    report(inner, space, r);
}

fn report(inner: &Inner, space: RoomId, r: Result<()>) {
    let result = r.map_err(|e| {
        tracing::info!("space change failed: {e}");
        e.user_message()
    });
    inner
        .sink
        .send(Event::SpaceChildrenChanged { space, result });
}
