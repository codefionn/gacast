use crate::{
    Account, AccountId, Change, Command, Core, DeviceTrust, Event, Identity, Member, NoticeKind,
    PendingOp, Protection, RoomId, SidePanel, UserId, Verification, VerificationPhase,
};

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn signed_in() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    // These tests are about verifying with other people, which is off by default.
    c.apply(Event::PeerVerificationLoaded(true));
    c
}

fn device(id: &str, verified: bool) -> DeviceTrust {
    DeviceTrust {
        device_id: id.into(),
        display_name: None,
        verified,
    }
}

fn identity(verified: bool, was_verified: bool) -> Identity {
    Identity {
        verified,
        was_verified,
        needs_approval: false,
        devices: vec![device("B", verified), device("A", false)],
    }
}

fn warn(c: &mut Core, room: &str, users: &[&str], was: &[&str]) -> Vec<Change> {
    c.apply(Event::IdentityWarnings {
        room: rid(room),
        users: users.iter().map(|u| uid(u)).collect(),
        was_verified: was.iter().map(|u| uid(u)).collect(),
    })
}

#[test]
fn an_identity_loads_with_sorted_devices_and_updates_in_place() {
    let mut c = signed_in();
    let ch = c.apply(Event::IdentityChanged {
        user: uid("@b:x"),
        identity: Some(identity(false, false)),
    });
    assert_eq!(ch, vec![Change::Identity(uid("@b:x"))]);
    let ids: Vec<_> = c
        .state
        .identity(&uid("@b:x"))
        .unwrap()
        .devices
        .iter()
        .map(|d| d.device_id.as_str())
        .collect();
    assert_eq!(ids, ["A", "B"]);
    // The same identity again is no change.
    assert!(
        c.apply(Event::IdentityChanged {
            user: uid("@b:x"),
            identity: Some(identity(false, false)),
        })
        .is_empty()
    );
    c.apply(Event::IdentityChanged {
        user: uid("@b:x"),
        identity: Some(identity(true, true)),
    });
    assert!(c.state.identity(&uid("@b:x")).unwrap().verified);
    // A user without an identity is forgotten.
    let ch = c.apply(Event::IdentityChanged {
        user: uid("@b:x"),
        identity: None,
    });
    assert_eq!(ch, vec![Change::Identity(uid("@b:x"))]);
    assert!(c.state.identity(&uid("@b:x")).is_none());
}

#[test]
fn a_warning_marks_the_loaded_identity_as_needing_approval() {
    let mut c = signed_in();
    c.apply(Event::IdentityChanged {
        user: uid("@b:x"),
        identity: Some(identity(false, false)),
    });
    let ch = warn(&mut c, "!r:x", &["@b:x"], &[]);
    assert!(ch.contains(&Change::Identity(uid("@b:x"))));
    assert!(c.state.identity(&uid("@b:x")).unwrap().needs_approval);
    // A load that arrives later gets the flag too.
    c.apply(Event::IdentityChanged {
        user: uid("@b:x"),
        identity: Some(identity(false, false)),
    });
    assert!(c.state.identity(&uid("@b:x")).unwrap().needs_approval);
    // A verification violation needs withdrawing, not approval.
    warn(&mut c, "!r:x", &["@b:x"], &["@b:x"]);
    assert!(!c.state.identity(&uid("@b:x")).unwrap().needs_approval);
    warn(&mut c, "!r:x", &[], &[]);
    assert!(c.state.violations.is_empty());
}

#[test]
fn violations_of_a_room_that_is_not_open_make_one_notice_per_user() {
    let mut c = signed_in();
    c.dispatch(Command::SelectRoom(rid("!open:x")));
    warn(&mut c, "!a:x", &["@b:x"], &["@b:x"]);
    warn(&mut c, "!b:x", &["@b:x", "@e:x"], &[]);
    let kinds: Vec<_> = c.state.active_notices().map(|n| n.kind.clone()).collect();
    assert_eq!(kinds.len(), 2);
    // Verified in one room counts as verified.
    assert!(kinds.contains(&NoticeKind::IdentityChange {
        user: uid("@b:x"),
        was_verified: true
    }));
    assert!(kinds.contains(&NoticeKind::IdentityChange {
        user: uid("@e:x"),
        was_verified: false
    }));
    assert!(c.state.trust.identity_warnings.is_empty());
    // One room clearing keeps the user while the other still warns.
    warn(&mut c, "!a:x", &[], &[]);
    assert_eq!(c.state.active_notices().count(), 2);
    warn(&mut c, "!b:x", &[], &[]);
    assert_eq!(c.state.active_notices().count(), 0);
}

#[test]
fn pin_and_withdraw_need_a_violation_in_some_room() {
    let mut c = signed_in();
    c.dispatch(Command::SelectRoom(rid("!open:x")));
    let pin = Command::PinIdentity { user: uid("@b:x") };
    let wd = Command::WithdrawVerification { user: uid("@b:x") };
    assert_eq!(c.dispatch(pin.clone()), None);
    assert_eq!(c.dispatch(wd.clone()), None);
    // The violation is in a room that is not open.
    warn(&mut c, "!other:x", &["@b:x"], &["@b:x"]);
    assert_eq!(c.dispatch(wd.clone()), Some(wd));
    assert!(c.state.pending.contains(&PendingOp::WithdrawVerification));
    assert_eq!(c.dispatch(pin.clone()), Some(pin));
    assert!(c.state.pending.contains(&PendingOp::PinIdentity));
}

#[test]
fn opening_and_closing_a_user_panel_both_reach_the_adapter() {
    let mut c = signed_in();
    let open = Command::OpenUserPanel(uid("@b:x"));
    assert_eq!(c.dispatch(open.clone()), Some(open));
    assert_eq!(c.state.side_panel, Some(SidePanel::User(uid("@b:x"))));
    // Another user replaces it.
    c.dispatch(Command::OpenUserPanel(uid("@c:x")));
    assert_eq!(c.state.side_panel, Some(SidePanel::User(uid("@c:x"))));
    assert_eq!(
        c.dispatch(Command::CloseSidePanel),
        Some(Command::CloseSidePanel)
    );
    assert_eq!(c.state.side_panel, None);
}

#[test]
fn verifying_from_the_user_panel_moves_the_panel_to_the_flow() {
    let mut c = signed_in();
    c.dispatch(Command::OpenUserPanel(uid("@b:x")));
    let req = Command::RequestUserVerification { user: uid("@b:x") };
    assert!(c.dispatch(req).is_some());
    assert_eq!(c.state.side_panel, Some(SidePanel::Verification));
    // A running flow keeps the panel against a click on another sender.
    assert_eq!(c.dispatch(Command::OpenUserPanel(uid("@c:x"))), None);
    assert_eq!(c.state.side_panel, Some(SidePanel::Verification));
    // A finished flow does not: it is dismissed and the panel moves on.
    c.apply(Event::VerificationChanged(Some(Verification {
        id: "f".into(),
        other_user: uid("@b:x"),
        other_device: None,
        incoming: false,
        self_verification: false,
        phase: VerificationPhase::Done,
    })));
    c.apply(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: None,
    });
    assert!(c.dispatch(Command::OpenUserPanel(uid("@c:x"))).is_some());
    assert_eq!(c.state.side_panel, Some(SidePanel::User(uid("@c:x"))));
    assert!(c.state.trust.verification.is_none());
    assert_eq!(c.take_forwards(), vec![Command::DismissVerification]);
}

fn members(list: &[&str]) -> Vec<Member> {
    list.iter()
        .map(|u| Member {
            user: uid(u),
            name: None,
            avatar: None,
        })
        .collect()
}

#[test]
fn the_member_list_belongs_to_the_open_room() {
    let mut c = signed_in();
    // No room, no list.
    assert_eq!(c.dispatch(Command::OpenMembers), None);
    assert_eq!(c.state.side_panel, None);
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    assert_eq!(c.dispatch(Command::OpenMembers), Some(Command::OpenMembers));
    assert_eq!(c.state.side_panel, Some(SidePanel::Members));
    // A list for another room is ignored.
    assert!(
        c.apply(Event::MembersChanged {
            room: rid("!q:x"),
            members: members(&["@b:x"]),
        })
        .is_empty()
    );
    let ch = c.apply(Event::MembersChanged {
        room: rid("!r:x"),
        members: members(&["@b:x", "@c:x"]),
    });
    assert_eq!(ch, vec![Change::Members]);
    assert_eq!(c.state.open_members().unwrap().len(), 2);
    // Moving to another room closes the member list and hides the old list.
    c.dispatch(Command::SelectRoom(rid("!q:x")));
    assert_eq!(c.state.side_panel, None);
    assert!(c.state.open_members().is_none());
}

#[test]
fn account_data_reset_drops_identities_members_and_violations() {
    let mut c = signed_in();
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c.apply(Event::IdentityChanged {
        user: uid("@b:x"),
        identity: Some(identity(true, true)),
    });
    c.apply(Event::MembersChanged {
        room: rid("!r:x"),
        members: members(&["@b:x"]),
    });
    warn(&mut c, "!r:x", &["@b:x"], &[]);
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@z:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    assert!(c.state.identities.is_empty());
    assert!(c.state.members.is_none());
    assert!(c.state.violations.is_empty());
}

#[test]
fn the_member_list_closes_when_its_room_leaves_the_list() {
    use crate::{ListDiff, Membership, RoomSummary};
    let room = RoomSummary {
        id: rid("!r:x"),
        name: "Lobby".into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: true,
        membership: Membership::Joined,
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
    };
    let mut c = signed_in();
    c.apply(Event::RoomsChanged(ListDiff::PushBack(room.clone())));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c.dispatch(Command::OpenMembers);
    assert_eq!(c.state.side_panel, Some(SidePanel::Members));
    // Another room's entry going does not matter.
    c.apply(Event::RoomsChanged(ListDiff::PushBack(RoomSummary {
        id: rid("!o:x"),
        ..room
    })));
    c.apply(Event::RoomsChanged(ListDiff::Remove { index: 1 }));
    assert_eq!(c.state.side_panel, Some(SidePanel::Members));
    let ch = c.apply(Event::RoomsChanged(ListDiff::Remove { index: 0 }));
    assert_eq!(c.state.side_panel, None);
    assert!(ch.contains(&Change::SidePanel));
}
