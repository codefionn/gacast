//! Moderation: roles from the power levels, the kick, ban and unban gates and dialogs, and
//! the report dialog for a message or the room.

use std::collections::HashMap;

use crate::{
    Account, AccountId, Change, Command, Core, DialogState, Event, EventId, ListDiff, Member,
    Membership, Message, MessageTrust, Moderation, ModerationAction, Protection, ReportTarget,
    Role, RoomId, RoomSummary, SendState, TimelineBody, TimelineId, TimelineItem, UserId,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn tid(s: &str) -> TimelineId {
    TimelineId::new(s)
}

fn eid(s: &str) -> EventId {
    EventId::new(format!("${s}:x")).unwrap()
}

fn item(id: &str, remote: bool, body: TimelineBody) -> TimelineItem {
    TimelineItem {
        id: tid(id),
        send_state: SendState::Sent,
        own: false,
        trust: MessageTrust::Encrypted,
        event_id: remote.then(|| eid(id)),
        sender: UserId::new("@b:x").unwrap(),
        sender_name: None,
        can_edit: false,
        read_by: Vec::new(),
        mentions: Box::default(),
        mentioned: Box::default(),
        mentions_me: false,
        thread: None,
        body,
        timestamp_ms: 1,
        reactions: Vec::new(),
        reply_to: None,
        edited: false,
        sender_avatar: None,
    }
}

fn summary(id: &str, membership: Membership, can_pin: bool) -> RoomSummary {
    RoomSummary {
        id: rid(id),
        name: id.into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: true,
        membership,
        dm_peer: None,
        can_join_call: true,
        marked_unread: false,
        alias: None,
        can_notify_room: false,
        can_pin,
        can_redact: false,
        is_call: false,
        preview: None,
        avatar: None,
    }
}

/// Signed in with `!r:x` open: a message from the server, one still on its way and a notice.
/// `!to:x` is joined, `!inv:x` an invite. The user may pin in `!r:x` when `can_pin`.
fn open_room(can_pin: bool) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        summary("!r:x", Membership::Joined, can_pin),
        summary("!to:x", Membership::Joined, false),
        summary(
            "!inv:x",
            Membership::Invited {
                inviter: "b".into(),
            },
            false,
        ),
    ])));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Reset(vec![
            item("sent", true, TimelineBody::Text("hello".into())),
            item("local", false, TimelineBody::Text("wait".into())),
            item(
                "notice",
                true,
                TimelineBody::Notice(Message::new("timeline.notice.pinned")),
            ),
        ]),
    });
    c
}

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

/// `@a:x` (the user) at `own`, `@mod:x` at 50, `@admin:x` at 100, `@c:x` at 20, everyone
/// else at 0; `@gone:x` is banned. Kick needs 50, ban 60.
fn levels(own: i64) -> Moderation {
    Moderation {
        room: rid("!r:x"),
        own,
        kick: 50,
        ban: 60,
        users_default: 0,
        levels: HashMap::from([
            (uid("@a:x"), own),
            (uid("@mod:x"), 50),
            (uid("@admin:x"), 100),
            (uid("@c:x"), 20),
        ]),
        banned: vec![Member {
            user: uid("@gone:x"),
            name: Some("Gone".into()),
            avatar: None,
        }],
    }
}

fn with_levels(own: i64) -> Core {
    let mut c = open_room(false);
    c.apply(Event::MembersChanged {
        room: rid("!r:x"),
        members: vec![Member {
            user: uid("@b:x"),
            name: Some("Bob".into()),
            avatar: None,
        }],
    });
    assert_eq!(
        c.apply(Event::ModerationChanged(levels(own))),
        [Change::Moderation]
    );
    c
}

fn open(user: &str, action: ModerationAction) -> Command {
    Command::OpenModeration {
        room: rid("!r:x"),
        user: uid(user),
        action,
    }
}

fn moderate(user: &str, action: ModerationAction) -> Command {
    Command::Moderate {
        room: rid("!r:x"),
        user: uid(user),
        action,
        reason: "spam".into(),
    }
}

#[test]
fn roles_follow_the_levels() {
    let m = levels(100);
    assert_eq!(m.role(&uid("@admin:x")), Some(Role::Admin));
    assert_eq!(m.role(&uid("@mod:x")), Some(Role::Moderator));
    assert_eq!(m.role(&uid("@c:x")), Some(Role::Custom(20)));
    assert_eq!(m.role(&uid("@b:x")), None);
    // A room whose default is 10 shows 0 as the default role and 10 as nothing.
    assert_eq!(Role::badge(10, 10), None);
    assert_eq!(Role::badge(0, 10), Some(Role::Default));
    assert_eq!(Role::badge(50, 50), Some(Role::Moderator));
    // A room version 12 creator shows as Creator, and nobody reaches them.
    let mut m = levels(100);
    m.levels.insert(uid("@creator:x"), crate::CREATOR_LEVEL);
    assert_eq!(m.role(&uid("@creator:x")), Some(Role::Creator));
    assert!(m.actions(&uid("@creator:x")).is_empty());
}

#[test]
fn unban_needs_the_kick_level_too() {
    use ModerationAction::*;
    // Kick 70, ban 50: a user at 60 may ban, but unbanning (ban to leave) also needs 70.
    let mut m = levels(60);
    m.kick = 70;
    m.ban = 50;
    assert_eq!(m.actions(&uid("@b:x")), [Ban]);
    assert!(!m.allows(Unban, &uid("@gone:x")));
    m.own = 70;
    m.levels.insert(uid("@a:x"), 70);
    assert!(m.allows(Unban, &uid("@gone:x")));
}

#[test]
fn actions_need_the_room_level_and_a_lower_target() {
    use ModerationAction::*;
    let admin = levels(100);
    assert_eq!(admin.actions(&uid("@b:x")), [Kick, Ban]);
    assert_eq!(admin.actions(&uid("@mod:x")), [Kick, Ban]);
    assert_eq!(admin.actions(&uid("@gone:x")), [Unban]);
    assert!(admin.actions(&uid("@admin:x")).is_empty(), "same level");
    assert!(admin.actions(&uid("@a:x")).is_empty(), "not oneself");
    // A moderator at 50 kicks lower members but cannot ban (60) nor touch another moderator.
    let moderator = levels(50);
    assert_eq!(moderator.actions(&uid("@b:x")), [Kick]);
    assert!(moderator.actions(&uid("@mod:x")).is_empty());
    assert!(moderator.actions(&uid("@gone:x")).is_empty());
    // A plain member gets nothing.
    let member = levels(0);
    for u in ["@b:x", "@c:x", "@gone:x"] {
        assert!(member.actions(&uid(u)).is_empty(), "{u}");
    }
}

#[test]
fn the_dialog_opens_only_where_allowed_and_sends_once() {
    use ModerationAction::*;
    let mut c = with_levels(50);
    assert!(c.dispatch(open("@b:x", Ban)).is_none());
    assert!(c.state().moderation_dialog.is_none(), "ban needs 60");
    assert!(c.dispatch(moderate("@b:x", Kick)).is_none(), "no dialog");
    assert!(
        c.dispatch(open("@b:x", Kick)).is_none(),
        "nothing to the adapter"
    );
    let d = c.state().moderation_dialog.clone().unwrap();
    assert_eq!(d.name.as_deref(), Some("Bob"));
    assert_eq!(d.state, DialogState::Editing);
    assert_eq!(
        c.dispatch(moderate("@b:x", Kick)),
        Some(moderate("@b:x", Kick))
    );
    assert_eq!(
        c.state().moderation_dialog.as_ref().unwrap().state,
        DialogState::Sending
    );
    assert!(
        c.dispatch(moderate("@b:x", Kick)).is_none(),
        "already sending"
    );
    let failed = c.apply(Event::Moderated {
        room: rid("!r:x"),
        user: uid("@b:x"),
        action: Kick,
        result: Err(Message::new("err.x")),
    });
    assert_eq!(failed, [Change::ModerationDialog]);
    assert_eq!(
        c.state().moderation_dialog.as_ref().unwrap().state,
        DialogState::Failed(Message::new("err.x"))
    );
    assert!(c.dispatch(moderate("@b:x", Kick)).is_some(), "try again");
    c.apply(Event::Moderated {
        room: rid("!r:x"),
        user: uid("@b:x"),
        action: Kick,
        result: Ok(()),
    });
    assert!(c.state().moderation_dialog.is_none());
}

#[test]
fn unban_is_for_banned_members_and_lost_power_closes_the_dialog() {
    use ModerationAction::*;
    let mut c = with_levels(100);
    assert!(c.dispatch(open("@b:x", Unban)).is_none());
    assert!(c.state().moderation_dialog.is_none());
    c.dispatch(open("@gone:x", Unban));
    assert_eq!(
        c.state()
            .moderation_dialog
            .as_ref()
            .unwrap()
            .name
            .as_deref(),
        Some("Gone")
    );
    // Demoted to a plain member: the dialog closes.
    let changes = c.apply(Event::ModerationChanged(levels(0)));
    assert!(changes.contains(&Change::ModerationDialog));
    assert!(c.state().moderation_dialog.is_none());
}

#[test]
fn another_room_drops_moderation_state() {
    let mut c = with_levels(100);
    c.dispatch(open("@b:x", ModerationAction::Ban));
    c.dispatch(Command::OpenReport {
        room: rid("!r:x"),
        target: ReportTarget::Room,
    });
    c.dispatch(Command::SelectRoom(rid("!to:x")));
    let s = c.state();
    assert!(s.moderation.is_none() && s.moderation_dialog.is_none() && s.report.is_none());
    // Levels of a room that is not open are dropped.
    assert!(c.apply(Event::ModerationChanged(levels(100))).is_empty());
}

#[test]
fn report_opens_for_a_message_the_server_has_or_the_open_room() {
    let mut c = open_room(false);
    let report = |target: ReportTarget| Command::OpenReport {
        room: rid("!r:x"),
        target,
    };
    assert!(
        c.dispatch(report(ReportTarget::Event(eid("nope"))))
            .is_none()
    );
    assert!(c.state().report.is_none());
    assert!(
        c.dispatch(Command::OpenReport {
            room: rid("!to:x"),
            target: ReportTarget::Room,
        })
        .is_none()
    );
    assert!(c.state().report.is_none(), "not the open room");
    c.dispatch(report(ReportTarget::Event(eid("sent"))));
    assert!(c.state().report.is_some());
    let send = Command::Report {
        room: rid("!r:x"),
        target: ReportTarget::Event(eid("sent")),
        reason: "rude".into(),
    };
    assert_eq!(c.dispatch(send.clone()), Some(send.clone()));
    assert!(c.dispatch(send).is_none(), "already sending");
    let changes = c.apply(Event::Reported {
        room: rid("!r:x"),
        target: ReportTarget::Event(eid("sent")),
        result: Ok(()),
    });
    assert_eq!(changes, [Change::Report]);
    assert!(c.state().report.is_none());
    c.dispatch(Command::CloseReport);
}
