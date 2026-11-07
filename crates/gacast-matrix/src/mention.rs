//! Pills in messages. A send turns each pill into a `matrix.to` link in the formatted body and
//! lists the mentioned users in `m.mentions`; a received message's links become mention spans
//! of its rich body (see `crate::html`).

use std::collections::BTreeSet;

use gacast_core::{EventId, Mention, MentionTarget, Message, RoomId, UserId};
use matrix_sdk::ruma::{
    self, OwnedUserId,
    events::{
        Mentions,
        room::message::{FormattedBody, MessageType, RoomMessageEventContentWithoutRelation},
    },
    matrix_uri::{MatrixId, MatrixToUri},
};

use crate::{
    error::{Error, Result},
    service::{Inner, open_timeline},
    timeline,
};

/// The message content for `body` with its pills: `body` stays the plain text with the
/// names, the formatted body links each pill, and `m.mentions` names the users and `@room`.
pub(crate) fn content(body: &str, mentions: &[Mention]) -> RoomMessageEventContentWithoutRelation {
    let mut sorted: Vec<&Mention> = mentions.iter().collect();
    sorted.sort_by_key(|m| m.start);
    let mut markdown = String::new();
    let mut users = BTreeSet::new();
    let mut room = false;
    let mut at = 0;
    for m in sorted {
        let (Some(before), Some(words)) = (body.get(at..m.start), body.get(m.start..m.end)) else {
            continue;
        };
        markdown.push_str(before);
        at = m.end;
        let link = match &m.target {
            MentionTarget::User(user) => OwnedUserId::try_from(user.as_str()).ok().map(|id| {
                let uri = id.matrix_to_uri().to_string();
                users.insert(id);
                uri
            }),
            MentionTarget::Room(address) => room_uri(address),
            MentionTarget::Everyone => {
                room = true;
                None
            }
        };
        match link {
            Some(uri) => {
                markdown.push('[');
                markdown.push_str(&escape_markdown(words));
                markdown.push_str("](");
                markdown.push_str(&uri);
                markdown.push(')');
            }
            None => markdown.push_str(words),
        }
    }
    markdown.push_str(body.get(at..).unwrap_or_default());
    // Markdown gives no HTML for plain text with line breaks; then send no formatted body,
    // so clients keep the line breaks of the plain body.
    let msgtype = match FormattedBody::markdown(&markdown) {
        Some(f) => MessageType::text_html(body, f.body),
        None => MessageType::text_plain(body),
    };
    let content = RoomMessageEventContentWithoutRelation::new(msgtype)
        .add_mentions(Mentions::with_user_ids(users));
    if room {
        content.add_mentions(Mentions::with_room_mention())
    } else {
        content
    }
}

fn room_uri(address: &str) -> Option<String> {
    if let Ok(alias) = ruma::RoomAliasId::parse(address) {
        return Some(alias.matrix_to_uri().to_string());
    }
    ruma::RoomId::parse(address)
        .ok()
        .map(|id| id.matrix_to_uri().to_string())
}

fn escape_markdown(words: &str) -> String {
    let mut out = String::with_capacity(words.len());
    for c in words.chars() {
        if matches!(c, '\\' | '[' | ']' | '*' | '_' | '`' | '<' | '>' | '~') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Sends `body` with its pills to the open `room`, as an answer to `reply_to` when it is set.
/// The SDK adds the answered sender to `m.mentions`. A send the queue refuses shows as a
/// failed own message.
pub(crate) async fn send(
    inner: &Inner,
    room: &RoomId,
    body: &str,
    mentions: &[Mention],
    reply_to: Option<&EventId>,
) -> Result<()> {
    let (tl, local) = open_timeline(inner, room).await?;
    let content = content(body, mentions);
    let sent = match reply_to {
        Some(to) => {
            let to = ruma::EventId::parse(to.as_str()).map_err(Error::external)?;
            tl.send_reply(content, to).await.map(drop)
        }
        None => tl.send(content.with_relation(None).into()).await.map(drop),
    };
    if let Err(e) = sent {
        let _ = local.send(timeline::Local::Fail {
            body: body.to_owned(),
            error: Message::with_error("err.external", e),
        });
    }
    Ok(())
}

/// Adds an `@room` pill for each `@room` in `body` that no pill covers yet, keeping the pills
/// in order. Other clients write `@room` as plain text and set `m.mentions.room`.
pub(crate) fn add_everyone(body: &str, pills: &mut Vec<Mention>) {
    let word = gacast_core::EVERYONE;
    for (start, _) in body.match_indices(word) {
        let end = start + word.len();
        // `@roomy` is a different word.
        if body[end..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
        {
            continue;
        }
        if pills.iter().any(|p| p.start < end && start < p.end) {
            continue;
        }
        pills.push(Mention {
            start,
            end,
            target: MentionTarget::Everyone,
        });
    }
    pills.sort_by_key(|p| p.start);
}

/// What a `matrix.to` link names, when it is a user, a room alias or a room id.
pub(crate) fn target_of(href: &str) -> Option<MentionTarget> {
    let uri = MatrixToUri::parse(href).ok()?;
    match uri.id() {
        MatrixId::User(user) => UserId::new(user.to_string()).ok().map(MentionTarget::User),
        MatrixId::RoomAlias(alias) => Some(MentionTarget::Room(alias.to_string())),
        MatrixId::Room(id) => Some(MentionTarget::Room(id.to_string())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_room_only_message_keeps_its_line_breaks() {
        let body = "@room a\nb";
        let mentions = vec![Mention {
            start: 0,
            end: 5,
            target: MentionTarget::Everyone,
        }];
        let c = content(body, &mentions);
        let MessageType::Text(text) = &c.msgtype else {
            panic!("text")
        };
        assert_eq!(text.body, body);
        if let Some(f) = &text.formatted {
            assert!(f.body.contains("<br"), "{}", f.body);
        }
        assert!(c.mentions.expect("m.mentions").room);
    }

    fn user(id: &str) -> MentionTarget {
        MentionTarget::User(UserId::new(id).unwrap())
    }

    #[test]
    fn a_pill_becomes_a_link_and_a_mention() {
        let body = "hi Alice, see #rust:x and @room";
        let mentions = vec![
            Mention {
                start: 3,
                end: 8,
                target: user("@alice:x"),
            },
            Mention {
                start: 14,
                end: 21,
                target: MentionTarget::Room("#rust:x".into()),
            },
            Mention {
                start: 26,
                end: 31,
                target: MentionTarget::Everyone,
            },
        ];
        let c = content(body, &mentions);
        let MessageType::Text(text) = &c.msgtype else {
            panic!("text")
        };
        assert_eq!(text.body, body);
        let html = &text.formatted.as_ref().expect("formatted").body;
        assert!(
            html.contains("<a href=\"https://matrix.to/#/@alice:x\">Alice</a>"),
            "{html}"
        );
        assert!(html.contains("matrix.to/#/%23rust:x"), "{html}");
        let m = c.mentions.expect("m.mentions");
        assert!(
            m.user_ids
                .contains(<&ruma::UserId>::try_from("@alice:x").unwrap())
        );
        assert!(m.room);
        // And back: the received links are pills again.
        let back: Vec<_> = crate::html::parse(html)
            .iter()
            .flat_map(|b| b.spans().to_vec())
            .filter_map(|s| Some((s.text, s.mention?)))
            .collect();
        assert_eq!(
            back,
            [
                ("Alice".to_owned(), user("@alice:x")),
                ("#rust:x".to_owned(), MentionTarget::Room("#rust:x".into())),
            ]
        );
    }

    #[test]
    fn no_everyone_without_the_pill() {
        let c = content("plain", &[]);
        assert!(!c.mentions.expect("m.mentions").room);
    }

    #[test]
    fn matrix_to_links_name_users_and_rooms() {
        assert_eq!(
            target_of("https://matrix.to/#/%40bob%3Ax"),
            Some(user("@bob:x"))
        );
        assert_eq!(
            target_of("https://matrix.to/#/!r:x"),
            Some(MentionTarget::Room("!r:x".into()))
        );
        assert_eq!(target_of("https://example.org"), None);
    }

    #[test]
    fn a_plain_at_room_becomes_a_pill_beside_the_links() {
        let body = "Bob and @room, not @roomy";
        let mut pills = vec![Mention {
            start: 0,
            end: 3,
            target: user("@bob:x"),
        }];
        add_everyone(body, &mut pills);
        assert_eq!(
            pills,
            [
                Mention {
                    start: 0,
                    end: 3,
                    target: user("@bob:x"),
                },
                Mention {
                    start: 8,
                    end: 13,
                    target: MentionTarget::Everyone,
                },
            ]
        );
    }
}
