//! One `createRoom` request for a new room or space, with every option of the New room dialog.

use gacast_core::{Access, NewRoom, RoomKind};
use matrix_sdk::{
    Client,
    ruma::{
        OwnedRoomId, OwnedUserId, RoomId, RoomVersionId,
        api::client::room::{
            Visibility,
            create_room::v3::{CreationContent, Request as CreateRoom, RoomPreset},
        },
        events::{
            InitialStateEvent,
            room::{
                encryption::RoomEncryptionEventContent,
                join_rules::{AllowRule, RoomJoinRulesEventContent},
            },
            space::{child::SpaceChildEventContent, parent::SpaceParentEventContent},
        },
        room::RoomType,
        serde::Raw,
    },
};

use crate::error::{Error, Result};

/// The room version that has founders (`additional_creators`).
const FOUNDERS_VERSION: &str = "12";

/// What the room version the server gives new rooms can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RoomOffers {
    /// The knock join rule (room version 7 or newer): Ask to join.
    pub knock: bool,
    /// The restricted join rule (room version 8 or newer): Space members.
    pub restricted: bool,
}

impl RoomOffers {
    /// The offers of a default room version. A version that is not a number (an unstable
    /// one) offers neither.
    pub(crate) fn of_version(default: &str) -> Self {
        let version = default.parse::<u32>().ok();
        Self {
            knock: version.is_some_and(|v| v >= 7),
            restricted: version.is_some_and(|v| v >= 8),
        }
    }
}

/// Asks the server for its default room version. An error is a failed request, which says
/// nothing about what the server offers.
pub(crate) async fn room_offers(client: &Client) -> Result<RoomOffers> {
    let versions = client
        .homeserver_capabilities()
        .room_versions()
        .await
        .map_err(Error::external)?;
    Ok(RoomOffers::of_version(versions.default.as_str()))
}

/// Asks once and says what the server offers. A failed request is logged and answers `None`:
/// the dialog asks again each time it opens, so no background loop keeps asking.
pub(crate) async fn ask_offers(client: &Client) -> Option<RoomOffers> {
    answered(room_offers(client).await)
}

/// The answer of one request. A failure is not an answer about the server, so it is only logged.
fn answered(result: Result<RoomOffers>) -> Option<RoomOffers> {
    match result {
        Ok(offers) => Some(offers),
        Err(e) => {
            tracing::debug!("asking for the room versions failed: {e}");
            None
        }
    }
}

/// Builds the request for `new`. `via` is the server of the user, for the space links.
fn request(
    new: &NewRoom,
    parent: Option<&RoomId>,
    via: &[matrix_sdk::ruma::OwnedServerName],
) -> Result<CreateRoom> {
    let mut req = CreateRoom::new();
    req.name = Some(new.name.trim().to_owned());
    req.topic = new
        .topic
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    let public = new.access == Access::Public;
    req.preset = Some(if public {
        RoomPreset::PublicChat
    } else {
        RoomPreset::PrivateChat
    });
    if public {
        req.visibility = Visibility::Public;
        req.room_alias_name = new.alias.as_deref().map(|a| a.trim().to_owned());
    }
    let mut content = CreationContent::new();
    if new.kind == RoomKind::Space {
        content.room_type = Some(RoomType::Space);
    }
    content.federate = new.federate;
    if new.needs_founders() {
        let founders = new
            .founders
            .iter()
            .map(|f| matrix_sdk::ruma::UserId::parse(f.as_str()).map_err(Error::external))
            .collect::<Result<Vec<OwnedUserId>>>()?;
        content.additional_creators = founders.clone();
        req.invite = founders;
        req.room_version =
            Some(RoomVersionId::try_from(FOUNDERS_VERSION).map_err(Error::external)?);
    }
    req.creation_content = Some(Raw::new(&content).map_err(Error::from)?);
    match (new.access, parent) {
        (Access::SpaceMembers, Some(parent)) => req.initial_state.push(
            InitialStateEvent::with_empty_state_key(RoomJoinRulesEventContent::restricted(vec![
                AllowRule::room_membership(parent.to_owned()),
            ]))
            .to_raw_any(),
        ),
        (Access::Knock, _) => req.initial_state.push(
            InitialStateEvent::with_empty_state_key(RoomJoinRulesEventContent::new(
                matrix_sdk::ruma::events::room::join_rules::JoinRule::Knock,
            ))
            .to_raw_any(),
        ),
        _ => {}
    }
    if new.encrypted && new.kind == RoomKind::Room {
        req.initial_state.push(
            InitialStateEvent::with_empty_state_key(
                RoomEncryptionEventContent::with_recommended_defaults(),
            )
            .to_raw_any(),
        );
    }
    if new.kind == RoomKind::Room {
        req.power_level_content_override = Some(crate::rtc::power_level_override()?);
    }
    if let Some(parent) = parent {
        req.initial_state.push(
            InitialStateEvent::new(
                parent.to_owned(),
                SpaceParentEventContent::new(via.to_vec()),
            )
            .to_raw_any(),
        );
    }
    Ok(req)
}

/// Creates the room or space. In a space, the new room carries `m.space.parent` from the start
/// and the space gets `m.space.child`. The second value is the result of that link: the room
/// exists even when it fails.
pub(crate) async fn create(client: &Client, new: &NewRoom) -> Result<(OwnedRoomId, Result<()>)> {
    let parent = new
        .parent
        .as_ref()
        .map(|s| RoomId::parse(s.as_str()).map_err(Error::external))
        .transpose()?;
    let via = vec![
        client
            .user_id()
            .ok_or_else(|| Error::other("err.not_signed_in"))?
            .server_name()
            .to_owned(),
    ];
    let req = request(new, parent.as_deref(), &via)?;
    let room = client.create_room(req).await?;
    let id = room.room_id().to_owned();
    let link = match parent {
        Some(parent) => link_child(client, &parent, &id, via).await,
        None => Ok(()),
    };
    Ok((id, link))
}

/// Writes `m.space.child` on the space.
async fn link_child(
    client: &Client,
    space: &RoomId,
    child: &RoomId,
    via: Vec<matrix_sdk::ruma::OwnedServerName>,
) -> Result<()> {
    let parent = client
        .get_room(space)
        .ok_or_else(|| Error::other("err.unknown_space"))?;
    parent
        .send_state_event_for_key(child, SpaceChildEventContent::new(via))
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_room_version_decides_knock_and_restricted() {
        let of = RoomOffers::of_version;
        assert_eq!(
            of("6"),
            RoomOffers {
                knock: false,
                restricted: false
            }
        );
        assert_eq!(
            of("7"),
            RoomOffers {
                knock: true,
                restricted: false
            }
        );
        assert_eq!(
            of("8"),
            RoomOffers {
                knock: true,
                restricted: true
            }
        );
        assert_eq!(
            of("12"),
            RoomOffers {
                knock: true,
                restricted: true
            }
        );
        assert_eq!(
            of("org.example.unstable"),
            RoomOffers {
                knock: false,
                restricted: false
            }
        );
    }

    #[test]
    fn a_failed_request_is_no_answer_and_a_good_one_is() {
        assert_eq!(answered(Err(Error::external("offline"))), None);
        assert_eq!(
            answered(Ok(RoomOffers::of_version("10"))),
            Some(RoomOffers {
                knock: true,
                restricted: true
            })
        );
    }
}
