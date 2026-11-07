use gacast_core::Message;
use matrix_sdk::{
    Client,
    ruma::{MatrixToUri, MatrixUri, OwnedRoomOrAliasId, OwnedServerName, matrix_uri::MatrixId},
};

use crate::error::{Error, Result};

/// Where to join: a room id or alias plus servers that can help.
pub(crate) struct Target {
    pub id: OwnedRoomOrAliasId,
    pub via: Vec<OwnedServerName>,
}

/// Accepts `#alias:server`, `!id:server`, `https://matrix.to/#/...` and
/// `matrix:r/...` links.
pub(crate) fn parse(address: &str) -> Result<Target> {
    let address = address.trim();
    let bad = || Error::other(Message::new("err.bad_room_address").with("address", address));
    let parsed = if address.starts_with("https://matrix.to/") {
        let uri = MatrixToUri::parse(address).map_err(|_| bad())?;
        Some((uri.id().clone(), uri.via().to_vec()))
    } else if address.starts_with("matrix:") {
        let uri = MatrixUri::parse(address).map_err(|_| bad())?;
        Some((uri.id().clone(), uri.via().to_vec()))
    } else {
        None
    };
    match parsed {
        Some((MatrixId::Room(id), via)) => Ok(Target { id: id.into(), via }),
        Some((MatrixId::RoomAlias(alias), via)) => Ok(Target {
            id: alias.into(),
            via,
        }),
        Some(_) => Err(bad()),
        None => Ok(Target {
            id: OwnedRoomOrAliasId::try_from(address).map_err(|_| bad())?,
            via: Vec::new(),
        }),
    }
}

pub(crate) async fn join(client: &Client, address: &str) -> Result<()> {
    let target = parse(address)?;
    client
        .join_room_by_id_or_alias(&target.id, &target.via)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn forms() {
        assert_eq!(parse("#a:b.test").unwrap().id.as_str(), "#a:b.test");
        assert_eq!(parse(" !r:b.test ").unwrap().id.as_str(), "!r:b.test");
        let t = parse("https://matrix.to/#/%23a:b.test?via=b.test").unwrap();
        assert_eq!(t.id.as_str(), "#a:b.test");
        assert_eq!(t.via.len(), 1);
        let t = parse("matrix:r/a:b.test?via=c.test").unwrap();
        assert_eq!(t.id.as_str(), "#a:b.test");
    }

    #[test]
    fn room_id_with_via() {
        let t = parse("matrix:roomid/new:x?via=a.test&via=b.test:8448").unwrap();
        assert_eq!(t.id.as_str(), "!new:x");
        let via: Vec<&str> = t.via.iter().map(|s| s.as_str()).collect();
        assert_eq!(via, ["a.test", "b.test:8448"]);
    }

    #[test]
    fn rejects() {
        assert!(parse("hello").is_err());
        assert!(parse("@user:b.test").is_err());
        assert!(parse("https://matrix.to/#/@user:b.test").is_err());
        assert!(parse("").is_err());
    }
}
