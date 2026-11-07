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
