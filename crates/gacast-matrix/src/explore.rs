use gacast_core::{PublicRoom, RoomId};
use matrix_sdk::{
    Client,
    ruma::{
        api::client::directory::get_public_rooms_filtered,
        room::{JoinRuleKind, RoomType},
    },
};

use crate::error::Result;

const PAGE: u32 = 100;
const MAX_PAGES: usize = 5;

/// Lists the homeserver's public room directory (up to a few pages).
pub(crate) async fn public_rooms(client: &Client) -> Result<Vec<PublicRoom>> {
    search(client, "", None).await
}

/// The one space the homeserver's own public room directory lists, or `None` when it lists
/// none or several. Matrix has no way for a server to name a space of its own, so this is the
/// nearest the server gets to saying it: the space its directory shows to everyone. The
/// request asks for spaces only (`room_types`), but a server that ignores the filter sends
/// every room, so the type of each entry is checked again. A directory too long to read to its
/// end counts as several.
pub(crate) async fn directory_space(client: &Client) -> Result<Option<RoomId>> {
    use matrix_sdk::ruma::directory::RoomTypeFilter;
    let mut found: Option<RoomId> = None;
    let mut since: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut req = get_public_rooms_filtered::v3::Request::new();
        req.limit = Some(PAGE.into());
        req.since = since.clone();
        req.filter.room_types = vec![RoomTypeFilter::Space];
        let resp = client.public_rooms_filtered(req).await?;
        for c in resp.chunk {
            if !matches!(c.room_type, Some(RoomType::Space)) {
                continue;
            }
            let Ok(id) = RoomId::new(c.room_id.to_string()) else {
                continue;
            };
            if found.as_ref().is_some_and(|f| *f != id) {
                return Ok(None);
            }
            found = Some(id);
        }
        match resp.next_batch {
            Some(next) => since = Some(next),
            None => return Ok(found),
        }
    }
    Ok(None)
}

/// Searches a public room directory for `term` (names, topics, addresses), on `server` or on
/// the account's homeserver. An empty term lists the directory.
pub(crate) async fn search(
    client: &Client,
    term: &str,
    server: Option<&str>,
) -> Result<Vec<PublicRoom>> {
    let server = server
        .map(matrix_sdk::ruma::OwnedServerName::try_from)
        .transpose()
        .map_err(|_| crate::error::Error::other("err.bad_server_name"))?;
    let mut out = Vec::new();
    let mut since: Option<String> = None;
    for _ in 0..MAX_PAGES {
        // Synapse refuses the unauthenticated GET directory unless the admin
        // turned that on, so use the POST form, which sends the access token.
        let mut req = get_public_rooms_filtered::v3::Request::new();
        req.limit = Some(PAGE.into());
        req.since = since.clone();
        req.server = server.clone();
        if !term.is_empty() {
            req.filter.generic_search_term = Some(term.to_owned());
        }
        let resp = client.public_rooms_filtered(req).await?;
        for c in resp.chunk {
            let Ok(id) = RoomId::new(c.room_id.to_string()) else {
                continue;
            };
            out.push(PublicRoom {
                id,
                alias: c.canonical_alias.map(|a| a.to_string()),
                name: c.name,
                topic: c.topic,
                members: u64::from(c.num_joined_members),
                is_space: matches!(c.room_type, Some(RoomType::Space)),
                knock: matches!(
                    c.join_rule,
                    JoinRuleKind::Knock | JoinRuleKind::KnockRestricted
                ),
            });
        }
        match resp.next_batch {
            Some(next) => since = Some(next),
            None => break,
        }
    }
    Ok(out)
}
