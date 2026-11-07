//! URL previews: the first web link of a message, and the card the server describes for it.
//!
//! Previews are off by default and never asked for in an encrypted room, because the
//! homeserver fetches the page and so learns the link.

use crate::{AppState, Message, RichBlock, RoomId, Thumbnail, TimelineBody};

/// What the homeserver's `preview_url` said about a page. At least one field is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkPreview {
    pub title: Option<String>,
    pub description: Option<String>,
    /// The page's picture, already scaled down by the adapter.
    pub image: Option<Thumbnail>,
}

impl LinkPreview {
    /// True when there is nothing to show.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.description.is_none() && self.image.is_none()
    }
}

/// A preview of one URL. Kept in `AppState::previews` by URL for the whole session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewState {
    Loading,
    Ready(LinkPreview),
    /// The fetch failed, or the page had nothing to show. The view shows nothing.
    Failed(Message),
}

/// The first http or https link of a message, from its link spans when it is formatted and
/// from its words otherwise.
#[must_use]
pub fn first_link(body: &TimelineBody) -> Option<String> {
    match body {
        TimelineBody::Text(text) => link_in_text(text),
        TimelineBody::Rich(rich) => {
            let spans = rich.blocks.iter().flat_map(RichBlock::spans);
            spans
                .filter_map(|s| s.link.as_deref())
                .find(|l| is_web(l))
                .map(str::to_owned)
                .or_else(|| link_in_text(&rich.plain))
        }
        _ => None,
    }
}

fn is_web(link: &str) -> bool {
    let lower = link.get(..8).unwrap_or(link).to_ascii_lowercase();
    (lower.starts_with("http://") && link.len() > 7)
        || (lower.starts_with("https://") && link.len() > 8)
}

fn link_in_text(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))
        .map(|w| {
            let start = w.find("http").unwrap_or(w.len());
            w[start..].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\''])
        })
        .find(|w| is_web(w))
        .map(str::to_owned)
}

/// Whether `room` is encrypted, as far as core knows. A room core has not heard of counts
/// as encrypted, so a preview never leaks a link by accident.
#[must_use]
pub fn room_is_encrypted(s: &AppState, room: &RoomId) -> bool {
    let header = s
        .header
        .as_ref()
        .filter(|(id, _)| id == room)
        .is_some_and(|(_, h)| h.encrypted);
    let summary = s.rooms.iter().find(|r| &r.id == room).map(|r| r.encrypted);
    header || summary.unwrap_or(true)
}

/// The URL a message of the open room shows a preview card for: its first web link, when
/// the setting is on and the room is not encrypted.
#[must_use]
pub fn preview_url(s: &AppState, room: &RoomId, body: &TimelineBody) -> Option<String> {
    if !s.link_previews || room_is_encrypted(s, room) {
        return None;
    }
    first_link(body)
}
