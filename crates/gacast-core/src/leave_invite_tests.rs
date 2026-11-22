//! Leaving a room, the Invite dialog and the debounce of the user directory search.

use crate::{
    Account, AccountId, Change, Command, Core, Event, ListDiff, Membership, Message, Protection,
    RoomId, RoomRights, RoomSummary, SearchDebounce, Selection, USER_SEARCH_DEBOUNCE_MS, UserId,
    UserProfile, UserSearch, is_user_id,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

fn summary(id: &str, membership: Membership) -> RoomSummary {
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
        can_pin: false,
        can_redact: false,
        is_call: false,
        preview: None,
        avatar: None,
    }
}

/// Signed in, `!r:x` open in the space `!s:x`, `!o:x` joined, `!inv:x` an invite.
fn signed_in() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        summary("!r:x", Membership::Joined),
        summary("!o:x", Membership::Joined),
        summary(
            "!inv:x",
            Membership::Invited {
                inviter: "b".into(),
            },
        ),
    ])));
    c.dispatch(Command::SelectSpace(rid("!s:x")));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c
}

fn rights(can_invite: bool, last_admin: bool, public: bool) -> RoomRights {
    RoomRights {
        can_invite,
        last_admin,
        public,
    }
}

#[test]
fn leave_asks_first_and_warns_from_the_rights() {
    let mut c = signed_in();
    let out = c.dispatch(Command::AskLeaveRoom { room: rid("!o:x") });
    assert_eq!(out, Some(Command::LoadRoomRights { room: rid("!o:x") }));
    assert_eq!(c.state.leave.as_ref().unwrap().rights, None);
    let ch = c.apply(Event::RoomRightsChanged {
        room: rid("!o:x"),
        rights: rights(true, true, false),
    });
    assert!(ch.contains(&Change::Leave));
    let leave = c.state.leave.clone().unwrap();
    assert_eq!(leave.rights, Some(rights(true, true, false)));
    // Not the open room: its rights are not the open room's.
    assert_eq!(c.state.room_rights, None);
    c.dispatch(Command::CloseLeaveRoom);
    assert_eq!(c.state.leave, None);
}

#[test]
fn only_a_joined_room_can_be_left() {
    let mut c = signed_in();
    assert_eq!(
        c.dispatch(Command::AskLeaveRoom {
            room: rid("!inv:x")
        }),
        None
    );
    assert_eq!(
        c.dispatch(Command::AskLeaveRoom { room: rid("!no:x") }),
        None
    );
    // No question open: no leave.
    assert_eq!(c.dispatch(Command::LeaveRoom { room: rid("!r:x") }), None);
}

#[test]
fn leave_goes_once_and_shows_its_error() {
    let mut c = signed_in();
    c.dispatch(Command::AskLeaveRoom { room: rid("!o:x") });
    let leave = Command::LeaveRoom { room: rid("!o:x") };
    assert_eq!(c.dispatch(leave.clone()), Some(leave.clone()));
    assert_eq!(c.dispatch(leave.clone()), None, "already on its way");
    c.apply(Event::RoomLeft {
        room: rid("!o:x"),
        error: Some(Message::new("err.network")),
    });
    let l = c.state.leave.clone().unwrap();
    assert!(!l.leaving);
    assert_eq!(l.error, Some(Message::new("err.network")));
    assert_eq!(c.dispatch(leave.clone()), Some(leave));
}

#[test]
fn leaving_the_open_room_goes_to_the_space_home() {
    let mut c = signed_in();
    c.dispatch(Command::AskLeaveRoom { room: rid("!r:x") });
    c.dispatch(Command::LeaveRoom { room: rid("!r:x") });
    let ch = c.apply(Event::RoomLeft {
        room: rid("!r:x"),
        error: None,
    });
    assert!(ch.contains(&Change::Selection));
    assert_eq!(c.state.leave, None);
    assert_eq!(c.state.selection, Selection::Space(rid("!s:x")));
    assert!(c.state.timeline.is_none());
    // The list drops it through the adapter's diff.
    c.apply(Event::RoomsChanged(ListDiff::Remove { index: 0 }));
    assert!(!c.state.rooms.iter().any(|r| r.id == rid("!r:x")));
}

#[test]
fn leaving_another_room_keeps_the_open_one() {
    let mut c = signed_in();
    c.dispatch(Command::AskLeaveRoom { room: rid("!o:x") });
    c.dispatch(Command::LeaveRoom { room: rid("!o:x") });
    c.apply(Event::RoomLeft {
        room: rid("!o:x"),
        error: None,
    });
    assert_eq!(c.state.selection, Selection::Room(rid("!r:x")));
}

fn space(id: &str) -> crate::Space {
    crate::Space {
        id: rid(id),
        name: "Space".into(),
        avatar: None,
        can_add_children: false,
        can_invite: false,
        topic: None,
        members: 0,
    }
}

#[test]
fn a_space_is_left_like_a_room_and_its_list_gives_way_to_the_homeserver() {
    let mut c = signed_in();
    c.apply(Event::SpacesChanged(ListDiff::Reset(vec![
        space("!s:x"),
        space("!t:x"),
    ])));
    c.dispatch(Command::SelectSpace(rid("!s:x")));
    assert_eq!(c.state.selection, Selection::Space(rid("!s:x")));
    let out = c.dispatch(Command::AskLeaveRoom { room: rid("!s:x") });
    assert_eq!(out, Some(Command::LoadRoomRights { room: rid("!s:x") }));
    let leave = c.state.leave.clone().unwrap();
    assert!(leave.space);
    assert_eq!(leave.name, "Space");
    c.dispatch(Command::LeaveRoom { room: rid("!s:x") });
    let ch = c.apply(Event::RoomLeft {
        room: rid("!s:x"),
        error: None,
    });
    assert!(ch.contains(&Change::Selection));
    assert_eq!(c.state.leave, None);
    assert_eq!(c.state.selection, Selection::Homeserver);
    assert_eq!(c.state.space_context, None);
}

#[test]
fn leaving_a_space_that_is_not_open_keeps_the_open_room() {
    let mut c = signed_in();
    c.apply(Event::SpacesChanged(ListDiff::Reset(vec![
        space("!s:x"),
        space("!t:x"),
    ])));
    c.dispatch(Command::AskLeaveRoom { room: rid("!t:x") });
    c.dispatch(Command::LeaveRoom { room: rid("!t:x") });
    c.apply(Event::RoomLeft {
        room: rid("!t:x"),
        error: None,
    });
    assert_eq!(c.state.selection, Selection::Room(rid("!r:x")));
    assert_eq!(c.state.space_context, Some(rid("!s:x")));
    // A room is not a space.
    assert!(!{
        c.dispatch(Command::AskLeaveRoom { room: rid("!o:x") });
        c.state.leave.clone().unwrap().space
    });
}

#[test]
fn a_space_takes_invites_when_its_power_levels_allow() {
    let mut c = signed_in();
    c.apply(Event::SpacesChanged(ListDiff::Reset(vec![
        space("!s:x"),
        crate::Space {
            can_invite: true,
            ..space("!t:x")
        },
    ])));
    c.dispatch(Command::OpenInvite { room: rid("!s:x") });
    assert_eq!(c.state.invite, None);
    c.dispatch(Command::OpenInvite { room: rid("!t:x") });
    assert_eq!(c.state.invite.as_ref().unwrap().room, rid("!t:x"));
    c.dispatch(Command::SearchUsers {
        room: rid("!t:x"),
        term: "b".into(),
    });
    c.apply(Event::UsersFound {
        room: rid("!t:x"),
        term: "b".into(),
        result: Ok(vec![profile("@b:x", "B")]),
    });
    c.dispatch(Command::PickInvitee {
        room: rid("!t:x"),
        user: uid("@b:x"),
    });
    let invite = Command::SendInvite {
        room: rid("!t:x"),
        user: uid("@b:x"),
    };
    assert_eq!(c.dispatch(invite.clone()), Some(invite));
}

/// Mark as read on a space names its joined rooms with something unread, and nothing goes
/// out when all of them are read.
#[test]
fn marking_a_space_read_names_its_unread_rooms() {
    let mut c = signed_in();
    let in_space = |id: &str, unread: u32, marked: bool| RoomSummary {
        parent_spaces: vec![rid("!s:x")],
        unread,
        marked_unread: marked,
        ..summary(id, Membership::Joined)
    };
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        in_space("!new:x", 3, false),
        in_space("!marked:x", 0, true),
        in_space("!read:x", 0, false),
        RoomSummary {
            unread: 2,
            ..summary("!outside:x", Membership::Joined)
        },
    ])));
    let ask = Command::MarkSpaceRead {
        space: rid("!s:x"),
        rooms: vec![],
        private: false,
    };
    // Whether receipts are public is not known yet.
    assert_eq!(c.dispatch(ask.clone()), None);
    c.apply(Event::SendReadReceipts(false));
    assert_eq!(
        c.dispatch(ask.clone()),
        Some(Command::MarkSpaceRead {
            space: rid("!s:x"),
            rooms: vec![rid("!new:x"), rid("!marked:x")],
            private: true,
        })
    );
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![in_space(
        "!read:x", 0, false,
    )])));
    assert_eq!(c.dispatch(ask), None);
}

fn profile(user: &str, name: &str) -> UserProfile {
    UserProfile {
        user: uid(user),
        name: Some(name.into()),
        avatar: None,
    }
}

#[test]
fn invite_needs_the_power_to_invite() {
    let mut c = signed_in();
    assert_eq!(c.dispatch(Command::OpenInvite { room: rid("!r:x") }), None);
    assert!(c.state.invite.is_none(), "rights not known yet");
    c.apply(Event::RoomRightsChanged {
        room: rid("!r:x"),
        rights: rights(false, false, true),
    });
    c.dispatch(Command::OpenInvite { room: rid("!r:x") });
    assert!(c.state.invite.is_none(), "no power to invite");
    c.apply(Event::RoomRightsChanged {
        room: rid("!r:x"),
        rights: rights(true, false, true),
    });
    c.dispatch(Command::OpenInvite { room: rid("!r:x") });
    assert!(c.state.invite.is_some());
    // Another room closes it and forgets the rights.
    c.dispatch(Command::SelectRoom(rid("!o:x")));
    assert!(c.state.invite.is_none());
    assert_eq!(c.state.room_rights, None);
}

fn invite_open() -> Core {
    let mut c = signed_in();
    c.apply(Event::RoomRightsChanged {
        room: rid("!r:x"),
        rights: rights(true, false, true),
    });
    c.dispatch(Command::OpenInvite { room: rid("!r:x") });
    c
}

#[test]
fn search_shows_only_the_answer_for_what_is_typed() {
    let mut c = invite_open();
    let out = c.dispatch(Command::SearchUsers {
        room: rid("!r:x"),
        term: " bo ".into(),
    });
    assert_eq!(
        out,
        Some(Command::SearchUsers {
            room: rid("!r:x"),
            term: "bo".into()
        })
    );
    c.dispatch(Command::SearchUsers {
        room: rid("!r:x"),
        term: "bob".into(),
    });
    // The answer for the old text is dropped.
    c.apply(Event::UsersFound {
        room: rid("!r:x"),
        term: "bo".into(),
        result: Ok(vec![profile("@bo:x", "Bo")]),
    });
    assert_eq!(
        c.state.invite.as_ref().unwrap().search,
        UserSearch::Searching
    );
    c.apply(Event::UsersFound {
        room: rid("!r:x"),
        term: "bob".into(),
        result: Ok(vec![profile("@bob:x", "Bob")]),
    });
    assert_eq!(
        c.state.invite.as_ref().unwrap().search,
        UserSearch::Found(vec![profile("@bob:x", "Bob")])
    );
    // Emptying the field searches nothing.
    assert_eq!(
        c.dispatch(Command::SearchUsers {
            room: rid("!r:x"),
            term: "  ".into(),
        }),
        None
    );
    assert_eq!(c.state.invite.as_ref().unwrap().search, UserSearch::Empty);
}

#[test]
fn a_failed_search_says_so() {
    let mut c = invite_open();
    c.dispatch(Command::SearchUsers {
        room: rid("!r:x"),
        term: "bob".into(),
    });
    c.apply(Event::UsersFound {
        room: rid("!r:x"),
        term: "bob".into(),
        result: Err(Message::new("err.network")),
    });
    assert_eq!(
        c.state.invite.as_ref().unwrap().search,
        UserSearch::Failed(Message::new("err.network"))
    );
}

#[test]
fn pick_previews_then_send_invites() {
    let mut c = invite_open();
    c.dispatch(Command::SearchUsers {
        room: rid("!r:x"),
        term: "bob".into(),
    });
    c.apply(Event::UsersFound {
        room: rid("!r:x"),
        term: "bob".into(),
        result: Ok(vec![profile("@bob:x", "Bob")]),
    });
    let send = Command::SendInvite {
        room: rid("!r:x"),
        user: uid("@bob:x"),
    };
    assert_eq!(c.dispatch(send.clone()), None, "nobody picked");
    c.dispatch(Command::PickInvitee {
        room: rid("!r:x"),
        user: uid("@bob:x"),
    });
    assert_eq!(
        c.state.invite.as_ref().unwrap().picked,
        Some(profile("@bob:x", "Bob"))
    );
    assert_eq!(c.dispatch(send.clone()), Some(send.clone()));
    assert_eq!(c.dispatch(send.clone()), None, "already on its way");
    c.apply(Event::InviteSent {
        room: rid("!r:x"),
        user: uid("@bob:x"),
        error: Some(Message::new("err.forbidden")),
    });
    let d = c.state.invite.clone().unwrap();
    assert!(!d.sending);
    assert_eq!(d.error, Some(Message::new("err.forbidden")));
    c.dispatch(send.clone());
    c.apply(Event::InviteSent {
        room: rid("!r:x"),
        user: uid("@bob:x"),
        error: None,
    });
    assert!(c.state.invite.is_none());
}

#[test]
fn only_the_newest_keystroke_fires_after_the_quiet_time() {
    let mut d = SearchDebounce::default();
    let (first, wait) = d.input(0);
    assert_eq!(wait, USER_SEARCH_DEBOUNCE_MS);
    let (second, _) = d.input(100);
    assert!(!d.due(first, USER_SEARCH_DEBOUNCE_MS));
    assert!(!d.due(second, 100 + USER_SEARCH_DEBOUNCE_MS - 1));
    assert!(d.due(second, 100 + USER_SEARCH_DEBOUNCE_MS));
    assert!(!d.due(second, 1_000), "fires once");
}

#[test]
fn a_whole_user_id_is_told_apart() {
    assert!(is_user_id("@bob:example.org"));
    assert!(is_user_id(" @bob:x "));
    assert!(!is_user_id("bob"));
    assert!(!is_user_id("@bob"));
    assert!(!is_user_id("@:x"));
    assert!(!is_user_id("@bo b:x"));
}
