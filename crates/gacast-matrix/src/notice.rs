//! The sentences for changes to a room and its members: who joined, who named the room. Each
//! is a message with the names of the people in it, so the timeline can say it in one quiet
//! line.

use gacast_core::Message;
use matrix_sdk::ruma::events::{
    StateEventContentChange,
    room::{
        guest_access::GuestAccess, history_visibility::HistoryVisibility, join_rules::JoinRule,
    },
};
use matrix_sdk_ui::timeline::{
    AnyOtherStateEventContentChange, MemberProfileChange, MembershipChange, OtherState,
    RoomMembershipChange,
};

use crate::timeline::name_or_id;

/// What happened to a member. `sender` is the one who did it, which is the member themself
/// for a join or a leave.
pub(crate) fn membership(change: &RoomMembershipChange, sender: &str) -> Message {
    let target = name_or_id(change.display_name().as_deref(), change.user_id().as_str());
    let reason = match change.content() {
        StateEventContentChange::Original { content, .. } => content.reason.as_deref(),
        StateEventContentChange::Redacted(_) => None,
    };
    membership_message(change.change(), sender, &target, reason)
}

/// The sentence for `change`. A kick or a ban says its reason when it has one, so the person
/// removed learns why.
fn membership_message(
    change: Option<MembershipChange>,
    sender: &str,
    target: &str,
    reason: Option<&str>,
) -> Message {
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    let id = match (change, reason) {
        (Some(MembershipChange::Banned), Some(_)) => "timeline.notice.banned_reason",
        (Some(MembershipChange::Kicked), Some(_)) => "timeline.notice.kicked_reason",
        (Some(MembershipChange::KickedAndBanned), Some(_)) => {
            "timeline.notice.kicked_and_banned_reason"
        }
        (Some(MembershipChange::Joined), _) => "timeline.notice.joined",
        (Some(MembershipChange::Left), _) => "timeline.notice.left",
        (Some(MembershipChange::Banned), _) => "timeline.notice.banned",
        (Some(MembershipChange::Unbanned), _) => "timeline.notice.unbanned",
        (Some(MembershipChange::Kicked), _) => "timeline.notice.kicked",
        (Some(MembershipChange::KickedAndBanned), _) => "timeline.notice.kicked_and_banned",
        (Some(MembershipChange::Invited), _) => "timeline.notice.invited",
        (Some(MembershipChange::InvitationAccepted), _) => "timeline.notice.invitation_accepted",
        (Some(MembershipChange::InvitationRejected), _) => "timeline.notice.invitation_rejected",
        (Some(MembershipChange::InvitationRevoked), _) => "timeline.notice.invitation_revoked",
        (Some(MembershipChange::Knocked), _) => "timeline.notice.knocked",
        (Some(MembershipChange::KnockAccepted), _) => "timeline.notice.knock_accepted",
        (Some(MembershipChange::KnockRetracted), _) => "timeline.notice.knock_retracted",
        (Some(MembershipChange::KnockDenied), _) => "timeline.notice.knock_denied",
        _ => "timeline.notice.membership",
    };
    let message = Message::new(id)
        .with("sender", sender)
        .with("target", target);
    match reason {
        Some(reason) if id.ends_with("_reason") => message.with("reason", reason),
        _ => message,
    }
}

fn named(name: &Option<String>) -> Option<&str> {
    name.as_deref().filter(|n| !n.trim().is_empty())
}

/// A member's new name or picture.
pub(crate) fn profile(change: &MemberProfileChange) -> Message {
    let user = change.user_id().as_str();
    if let Some(name) = change.displayname_change() {
        match (named(&name.old), named(&name.new)) {
            (Some(old), Some(new)) => {
                return Message::new("timeline.notice.renamed")
                    .with("old", old)
                    .with("new", new);
            }
            (None, Some(new)) => {
                return Message::new("timeline.notice.name_set")
                    .with("target", user)
                    .with("new", new);
            }
            (Some(old), None) => {
                return Message::new("timeline.notice.name_removed").with("target", old);
            }
            (None, None) => {}
        }
    }
    let target = change
        .displayname_change()
        .and_then(|n| named(&n.new).map(str::to_owned))
        .unwrap_or_else(|| user.to_owned());
    let id = match change.avatar_url_change() {
        Some(picture) if picture.new.is_none() => "timeline.notice.picture_removed",
        Some(_) => "timeline.notice.picture_changed",
        None => "timeline.notice.profile",
    };
    Message::new(id).with("target", target)
}

/// A change to the room itself: its name, topic, rules or setup.
pub(crate) fn room(state: &OtherState, sender: &str) -> Message {
    use AnyOtherStateEventContentChange as C;
    let said = |id: &'static str| Message::new(id).with("sender", sender);
    match state.content() {
        C::RoomCreate(_) => said("timeline.notice.created"),
        C::RoomName(StateEventContentChange::Original { content, .. }) => {
            if content.name.trim().is_empty() {
                said("timeline.notice.room_name_removed")
            } else {
                said("timeline.notice.room_named").with("name", content.name.as_str())
            }
        }
        C::RoomTopic(StateEventContentChange::Original { content, .. }) => {
            if content.topic.trim().is_empty() {
                said("timeline.notice.topic_removed")
            } else {
                said("timeline.notice.topic_set").with("topic", content.topic.as_str())
            }
        }
        C::RoomAvatar(StateEventContentChange::Original { content, .. }) => {
            if content.url.is_some() {
                said("timeline.notice.room_picture_changed")
            } else {
                said("timeline.notice.room_picture_removed")
            }
        }
        C::RoomEncryption(_) => said("timeline.notice.encrypted"),
        C::RoomJoinRules(StateEventContentChange::Original { content, .. }) => said(match content
            .join_rule
        {
            JoinRule::Public => "timeline.notice.join_public",
            JoinRule::Invite | JoinRule::Private => "timeline.notice.join_invite",
            JoinRule::Knock => "timeline.notice.join_knock",
            JoinRule::Restricted(_) | JoinRule::KnockRestricted(_) => "timeline.notice.join_space",
            _ => "timeline.notice.join_rules",
        }),
        C::RoomHistoryVisibility(StateEventContentChange::Original { content, .. }) => {
            said(match content.history_visibility {
                HistoryVisibility::WorldReadable => "timeline.notice.history_anyone",
                HistoryVisibility::Shared => "timeline.notice.history_members",
                HistoryVisibility::Invited => "timeline.notice.history_invited",
                HistoryVisibility::Joined => "timeline.notice.history_joined",
                _ => "timeline.notice.history",
            })
        }
        C::RoomGuestAccess(StateEventContentChange::Original { content, .. }) => {
            said(match content.guest_access {
                GuestAccess::CanJoin => "timeline.notice.guests_allowed",
                _ => "timeline.notice.guests_forbidden",
            })
        }
        C::RoomPowerLevels(_) => said("timeline.notice.power_levels"),
        C::RoomCanonicalAlias(StateEventContentChange::Original { content, .. }) => {
            match &content.alias {
                Some(alias) => said("timeline.notice.address_set").with("address", alias.as_str()),
                None => said("timeline.notice.addresses"),
            }
        }
        C::RoomPinnedEvents(_) => said("timeline.notice.pinned"),
        C::RoomServerAcl(_) => said("timeline.notice.server_acl"),
        C::RoomTombstone(_) => said("timeline.notice.tombstone"),
        C::RoomThirdPartyInvite(StateEventContentChange::Original { content, .. }) => {
            said("timeline.notice.invited").with("target", content.display_name.as_str())
        }
        C::SpaceChild(_) => said("timeline.notice.space_child"),
        C::SpaceParent(_) => said("timeline.notice.space_parent"),
        C::PolicyRuleRoom(_) | C::PolicyRuleServer(_) | C::PolicyRuleUser(_) => {
            said("timeline.notice.policy")
        }
        // A redacted change, or a kind of state the app does not know.
        _ => said("timeline.notice.room"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kick_or_ban_says_its_reason() {
        let kick = membership_message(
            Some(MembershipChange::Kicked),
            "Alice",
            "Carol",
            Some(" spamming "),
        );
        assert_eq!(
            kick,
            Message::new("timeline.notice.kicked_reason")
                .with("sender", "Alice")
                .with("target", "Carol")
                .with("reason", "spamming")
        );
        let ban = membership_message(Some(MembershipChange::Banned), "Alice", "Dave", Some("x"));
        assert_eq!(ban.id(), "timeline.notice.banned_reason");
    }

    #[test]
    fn without_a_reason_the_plain_sentence_stays() {
        for reason in [None, Some("  ")] {
            let kick = membership_message(Some(MembershipChange::Kicked), "Alice", "Carol", reason);
            assert_eq!(
                kick,
                Message::new("timeline.notice.kicked")
                    .with("sender", "Alice")
                    .with("target", "Carol")
            );
        }
        // A leave with a reason is not a kick: no reason shows.
        let left = membership_message(Some(MembershipChange::Left), "Bob", "Bob", Some("bye"));
        assert_eq!(left.id(), "timeline.notice.left");
    }
}
