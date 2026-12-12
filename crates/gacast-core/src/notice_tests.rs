use crate::{
    Account, AccountId, Change, Command, Core, CrossSigning, Event, ListDiff, Membership,
    NoticeKind, Protection, Recovery, RoomId, RoomSummary, SyncState, TrustPart, UserId,
    Verification, VerificationPhase,
};

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

fn account(id: &str) -> Account {
    Account {
        id: AccountId::new(id).unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }
}

fn signed_in() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(account("@a:x")));
    // These tests are about verifying with other people, which is off by default.
    c.apply(Event::PeerVerificationLoaded(true));
    c
}

fn flow(incoming: bool, phase: VerificationPhase) -> Verification {
    Verification {
        id: "flow1".into(),
        other_user: uid("@bob:x"),
        other_device: None,
        incoming,
        self_verification: false,
        phase,
    }
}

fn invite(id: &str) -> RoomSummary {
    RoomSummary {
        id: RoomId::new(id).unwrap(),
        name: "Lobby".into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: false,
        membership: Membership::Invited {
            inviter: "Bob".into(),
        },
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

fn kinds(c: &Core) -> Vec<NoticeKind> {
    c.state.active_notices().map(|n| n.kind.clone()).collect()
}

#[test]
fn an_incoming_request_is_a_notice_until_it_is_answered() {
    let mut c = signed_in();
    let ch = c.apply(Event::VerificationChanged(Some(flow(
        true,
        VerificationPhase::Requested,
    ))));
    assert!(ch.contains(&Change::Notices));
    assert_eq!(
        kinds(&c),
        [NoticeKind::VerificationRequest {
            user: uid("@bob:x"),
            self_verification: false
        }]
    );
    assert_eq!(c.state.unread_notices(), 1);
    // Accepted: the request is no longer open.
    c.apply(Event::VerificationChanged(Some(flow(
        true,
        VerificationPhase::Ready,
    ))));
    assert!(kinds(&c).is_empty());
}

#[test]
fn an_outgoing_request_is_no_notice() {
    let mut c = signed_in();
    c.apply(Event::VerificationChanged(Some(flow(
        false,
        VerificationPhase::Requested,
    ))));
    assert!(kinds(&c).is_empty());
}

#[test]
fn a_request_the_other_side_cancels_turns_into_an_ended_notice() {
    let mut c = signed_in();
    c.apply(Event::VerificationChanged(Some(flow(
        true,
        VerificationPhase::Requested,
    ))));
    c.apply(Event::VerificationChanged(Some(flow(
        true,
        VerificationPhase::Cancelled("They cancelled".into()),
    ))));
    assert_eq!(
        kinds(&c),
        [NoticeKind::VerificationEnded {
            user: uid("@bob:x"),
            self_verification: false,
            cancelled: Some("They cancelled".into())
        }]
    );
    // The request was never accepted, so no finished flow lingers behind the notice.
    assert!(c.state.trust.verification.is_none());
}

#[test]
fn declining_ourselves_leaves_no_notice_but_done_does() {
    let mut c = signed_in();
    c.apply(Event::VerificationChanged(Some(flow(
        true,
        VerificationPhase::Requested,
    ))));
    c.dispatch(Command::CancelVerification);
    c.apply(Event::VerificationChanged(Some(flow(
        true,
        VerificationPhase::Cancelled("You cancelled".into()),
    ))));
    assert!(kinds(&c).is_empty());
    assert!(c.state.trust.verification.is_none());

    c.apply(Event::VerificationChanged(None));
    let mut done = flow(true, VerificationPhase::WaitingForOther);
    done.id = "flow2".into();
    c.apply(Event::VerificationChanged(Some(done.clone())));
    done.phase = VerificationPhase::Done;
    c.apply(Event::VerificationChanged(Some(done)));
    assert!(matches!(
        kinds(&c)[..],
        [NoticeKind::VerificationEnded {
            cancelled: None,
            ..
        }]
    ));
}

#[test]
fn an_invite_is_a_notice_until_the_room_is_not_invited() {
    let mut c = signed_in();
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!r:x"))));
    assert_eq!(
        kinds(&c),
        [NoticeKind::Invite {
            room: RoomId::new("!r:x").unwrap(),
            name: "Lobby".into(),
            inviter: "Bob".into()
        }]
    );
    c.apply(Event::RoomsChanged(ListDiff::Clear));
    assert!(kinds(&c).is_empty());
}

#[test]
fn a_moved_invite_stays_read_but_a_declined_one_is_forgotten() {
    let mut c = signed_in();
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!r:x"))));
    let id = kinds(&c)[0].clone();
    c.dispatch(Command::OpenNotices);
    assert_eq!(c.state.unread_notices(), 0);
    // Moved: removed, then an unrelated room is inserted, then the invite comes back.
    c.apply(Event::RoomsChanged(ListDiff::Remove { index: 0 }));
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!other:x"))));
    c.apply(Event::SyncStateChanged(SyncState::Syncing));
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!r:x"))));
    c.apply(Event::RoomsBatchEnd);
    assert!(kinds(&c).contains(&id));
    assert_eq!(c.state.unread_notices(), 1, "only the other invite is new");
    // Declined: gone for good, so a new invite is unread again.
    c.apply(Event::RoomsChanged(ListDiff::Clear));
    c.apply(Event::RoomsBatchEnd);
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!r:x"))));
    assert_eq!(c.state.unread_notices(), 1);
}

#[test]
fn an_interrupted_batch_of_one_account_is_not_finished_in_the_next() {
    let b = || AccountId::new("@b:x").unwrap();
    let a = || AccountId::new("@a:x").unwrap();
    let mut c = signed_in();
    c.apply(Event::SignedIn(account("@b:x")));
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!r:x"))));
    c.dispatch(Command::OpenNotices);
    assert_eq!(c.state.unread_notices(), 0);
    // @a's invite for the same room is removed and its batch never ends.
    c.dispatch(Command::SwitchAccount(a()));
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!r:x"))));
    c.apply(Event::RoomsChanged(ListDiff::Remove { index: 0 }));
    // @b comes back, and its first batch ends before its rooms are loaded.
    c.dispatch(Command::SwitchAccount(b()));
    c.apply(Event::RoomsBatchEnd);
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!r:x"))));
    assert_eq!(c.state.unread_notices(), 0, "@b read this invite before");
    // Signing the active account out drops what is pending too.
    c.apply(Event::RoomsChanged(ListDiff::Remove { index: 0 }));
    c.apply(Event::SignedOut(b()));
    c.apply(Event::SignedIn(account("@b:x")));
    c.dispatch(Command::OpenNotices);
    c.apply(Event::RoomsBatchEnd);
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!r:x"))));
    assert_eq!(
        c.state.unread_notices(),
        1,
        "a new sign-in starts without read marks"
    );
}

#[test]
fn identity_changes_are_notices_with_their_kind() {
    let mut c = signed_in();
    c.dispatch(Command::SelectRoom(RoomId::new("!r:x").unwrap()));
    c.apply(Event::IdentityWarnings {
        room: RoomId::new("!r:x").unwrap(),
        users: vec![uid("@bob:x"), uid("@eve:x")],
        was_verified: vec![uid("@bob:x")],
    });
    let k = kinds(&c);
    assert_eq!(k.len(), 2);
    assert!(k.contains(&NoticeKind::IdentityChange {
        user: uid("@bob:x"),
        was_verified: true
    }));
    assert!(k.contains(&NoticeKind::IdentityChange {
        user: uid("@eve:x"),
        was_verified: false
    }));
    // Leaving the room keeps them: every joined encrypted room warns.
    c.dispatch(Command::SelectRoom(RoomId::new("!q:x").unwrap()));
    assert_eq!(kinds(&c).len(), 2);
    // They end when the room reports no violation, or is gone.
    c.apply(Event::IdentityWarnings {
        room: RoomId::new("!r:x").unwrap(),
        users: vec![],
        was_verified: vec![],
    });
    assert!(kinds(&c).is_empty());
}

#[test]
fn an_unverified_session_and_missing_recovery_are_notices_that_resolve() {
    let mut c = signed_in();
    c.apply(Event::TrustChanged(TrustPart::CrossSigning(
        CrossSigning::Ready,
    )));
    c.apply(Event::TrustChanged(TrustPart::SessionVerified(false)));
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    let k = kinds(&c);
    assert!(k.contains(&NoticeKind::SessionNotVerified));
    assert!(k.contains(&NoticeKind::SetUpRecovery));
    c.apply(Event::TrustChanged(TrustPart::SessionVerified(true)));
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Enabled)));
    assert!(kinds(&c).is_empty());
}

#[test]
fn open_notices_marks_read_and_new_ones_come_first() {
    let mut c = signed_in();
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!r:x"))));
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    assert_eq!(c.state.unread_notices(), 2);
    assert_eq!(kinds(&c)[0], NoticeKind::SetUpRecovery);
    assert_eq!(c.dispatch(Command::OpenNotices), None);
    assert_eq!(c.state.unread_notices(), 0);
    // A later notice is unread again, an old one keeps its state.
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!s:x"))));
    assert_eq!(c.state.unread_notices(), 1);
    assert_eq!(c.state.notices.len(), 3);
}

#[test]
fn dismiss_removes_only_notices_without_an_action() {
    let mut c = signed_in();
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    c.apply(Event::VerificationChanged(Some(flow(
        true,
        VerificationPhase::Requested,
    ))));
    c.apply(Event::VerificationChanged(Some(flow(
        true,
        VerificationPhase::Cancelled("x".into()),
    ))));
    let ended = c
        .state
        .notices
        .iter()
        .find(|n| !n.kind.actionable())
        .unwrap()
        .id;
    let action = c
        .state
        .notices
        .iter()
        .find(|n| n.kind.actionable())
        .unwrap()
        .id;
    c.dispatch(Command::DismissNotice(action));
    assert_eq!(c.state.notices.len(), 2);
    c.dispatch(Command::DismissNotice(ended));
    assert_eq!(c.state.notices.len(), 1);
    // The unanswered request left no flow behind, and dismissing the notice makes none.
    assert!(c.state.trust.verification.is_none());
}

#[test]
fn notices_of_a_removed_account_go_and_others_stay() {
    let mut c = signed_in();
    // @a keeps a finished verification. It has no action, so it outlives the switch.
    let mut f = flow(true, VerificationPhase::WaitingForOther);
    c.apply(Event::VerificationChanged(Some(f.clone())));
    f.phase = VerificationPhase::Done;
    c.apply(Event::VerificationChanged(Some(f)));
    assert_eq!(c.state.notices.len(), 1);
    c.apply(Event::SignedIn(account("@b:x")));
    // @b is active now. Give it and @a a finished verification each.
    let mut f = flow(true, VerificationPhase::WaitingForOther);
    c.apply(Event::VerificationChanged(Some(f.clone())));
    f.phase = VerificationPhase::Done;
    c.apply(Event::VerificationChanged(Some(f)));
    assert_eq!(c.state.notices.len(), 2);
    c.apply(Event::SignedOut(AccountId::new("@b:x").unwrap()));
    assert_eq!(c.state.notices.len(), 1);
    assert_eq!(c.state.notices[0].account, AccountId::new("@a:x").unwrap());

    let mut c = signed_in();
    c.apply(Event::SignedIn(account("@b:x")));
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    assert_eq!(c.state.notices.len(), 1);
    c.apply(Event::SessionEnded {
        account: AccountId::new("@b:x").unwrap(),
        message: "gone".into(),
    });
    assert!(c.state.notices.is_empty());
    assert!(c.state.read_notices.is_empty());
}

#[test]
fn switching_account_drops_the_old_actions_and_keeps_the_notice_list_per_account() {
    let mut c = signed_in();
    c.apply(Event::SignedIn(account("@b:x")));
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    assert_eq!(c.state.unread_notices(), 1);
    c.dispatch(Command::SwitchAccount(AccountId::new("@a:x").unwrap()));
    assert_eq!(c.state.unread_notices(), 0);
    assert!(c.state.notices.is_empty());
}

#[test]
fn add_account_shows_sign_in_and_switching_back_restores_the_account() {
    let mut c = signed_in();
    assert_eq!(c.dispatch(Command::AddAccount), None);
    assert_ne!(c.state.auth, crate::AuthState::Ready);
    assert_eq!(c.state.accounts.len(), 1);
    let a = AccountId::new("@a:x").unwrap();
    assert_eq!(c.dispatch(Command::SwitchAccount(a)), None);
    assert_eq!(c.state.auth, crate::AuthState::Ready);
    // Signed out: nothing to add to.
    let mut c = Core::new();
    c.dispatch(Command::AddAccount);
    assert_eq!(
        c.state.auth,
        crate::AuthState::SignedOut {
            pending: false,
            error: None
        }
    );
}

#[test]
fn a_read_notice_derived_again_stays_read() {
    let mut c = signed_in();
    let room = RoomId::new("!r:x").unwrap();
    c.dispatch(Command::SelectRoom(room.clone()));
    c.apply(Event::IdentityWarnings {
        room: room.clone(),
        users: vec![uid("@bob:x")],
        was_verified: vec![],
    });
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!i:x"))));
    assert_eq!(c.state.unread_notices(), 2);
    c.dispatch(Command::OpenNotices);
    assert_eq!(c.state.unread_notices(), 0);
    // Leave the room and come back: the warning stays, unchanged.
    c.dispatch(Command::SelectRoom(RoomId::new("!q:x").unwrap()));
    assert_eq!(c.state.notices.len(), 2);
    c.dispatch(Command::SelectRoom(room.clone()));
    c.apply(Event::IdentityWarnings {
        room,
        users: vec![uid("@bob:x")],
        was_verified: vec![],
    });
    assert_eq!(c.state.notices.len(), 2);
    assert_eq!(c.state.unread_notices(), 0);
    // A different warning is new.
    c.apply(Event::IdentityWarnings {
        room: RoomId::new("!r:x").unwrap(),
        users: vec![uid("@bob:x"), uid("@eve:x")],
        was_verified: vec![],
    });
    assert_eq!(c.state.unread_notices(), 1);
}

#[test]
fn switching_accounts_and_back_keeps_read_notices_read() {
    let mut c = signed_in();
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    c.dispatch(Command::OpenNotices);
    assert_eq!(c.state.unread_notices(), 0);
    c.apply(Event::SignedIn(account("@b:x")));
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    // The other account's recovery notice is its own and unread.
    assert_eq!(c.state.unread_notices(), 1);
    c.dispatch(Command::SwitchAccount(AccountId::new("@a:x").unwrap()));
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    assert_eq!(kinds(&c), vec![NoticeKind::SetUpRecovery]);
    assert_eq!(c.state.unread_notices(), 0);
}

/// Resolving a notice forgets that it was read: the same thing happening again is new.
#[test]
fn a_resolved_notice_comes_back_unread() {
    let mut c = signed_in();
    let room = RoomId::new("!r:x").unwrap();
    c.dispatch(Command::SelectRoom(room.clone()));
    let warn = |users: Vec<UserId>| Event::IdentityWarnings {
        room: RoomId::new("!r:x").unwrap(),
        users,
        was_verified: vec![],
    };
    c.apply(warn(vec![uid("@bob:x")]));
    c.dispatch(Command::OpenNotices);
    assert_eq!(c.state.unread_notices(), 0);
    c.apply(warn(vec![]));
    assert!(kinds(&c).is_empty());
    c.apply(warn(vec![uid("@bob:x")]));
    assert_eq!(c.state.unread_notices(), 1);

    // Recovery off again.
    c.dispatch(Command::OpenNotices);
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    c.dispatch(Command::OpenNotices);
    assert_eq!(c.state.unread_notices(), 0);
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Enabled)));
    c.apply(Event::TrustChanged(TrustPart::Recovery(Recovery::Disabled)));
    assert_eq!(c.state.unread_notices(), 1);

    // A re-invite to the same room.
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!i:x"))));
    c.dispatch(Command::OpenNotices);
    assert_eq!(c.state.unread_notices(), 0);
    c.apply(Event::RoomsChanged(ListDiff::Clear));
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!i:x"))));
    assert_eq!(c.state.unread_notices(), 0, "a reset keeps it");
    c.apply(Event::RoomsChanged(ListDiff::Set {
        index: 0,
        value: RoomSummary {
            membership: Membership::Joined,
            ..invite("!i:x")
        },
    }));
    c.apply(Event::RoomsChanged(ListDiff::Set {
        index: 0,
        value: invite("!i:x"),
    }));
    assert_eq!(c.state.unread_notices(), 1);
}

/// Another room's warnings do not make the read notice of this room come back unread.
#[test]
fn a_read_identity_notice_stays_read_across_another_room() {
    let mut c = signed_in();
    let a = RoomId::new("!a:x").unwrap();
    let b = RoomId::new("!b:x").unwrap();
    let warn = |room: &RoomId, user: &str| Event::IdentityWarnings {
        room: room.clone(),
        users: vec![uid(user)],
        was_verified: vec![],
    };
    c.dispatch(Command::SelectRoom(a.clone()));
    c.apply(warn(&a, "@bob:x"));
    c.dispatch(Command::OpenNotices);
    assert_eq!(c.state.unread_notices(), 0);
    c.dispatch(Command::SelectRoom(b.clone()));
    c.apply(warn(&b, "@eve:x"));
    // Eve's warning in the other room is a new notice. Bob's stays read.
    assert_eq!(c.state.unread_notices(), 1);
    c.dispatch(Command::SelectRoom(a.clone()));
    c.apply(warn(&a, "@bob:x"));
    assert_eq!(c.state.unread_notices(), 1);
    let bob = c
        .state
        .notices
        .iter()
        .find(|n| matches!(&n.kind, NoticeKind::IdentityChange { user, .. } if *user == uid("@bob:x")))
        .unwrap();
    assert!(bob.read);
}

/// The room list moves an invite with a Remove and an Insert. That is not a new invite.
#[test]
fn a_moved_invite_keeps_its_read_state() {
    let mut c = signed_in();
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!i:x"))));
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!j:x"))));
    c.dispatch(Command::OpenNotices);
    assert_eq!(c.state.unread_notices(), 0);
    c.apply(Event::RoomsChanged(ListDiff::Remove { index: 0 }));
    c.apply(Event::RoomsChanged(ListDiff::Insert {
        index: 1,
        value: invite("!i:x"),
    }));
    assert_eq!(c.state.unread_notices(), 0);
    // An invite that is gone for good is forgotten once something else is reported.
    c.apply(Event::RoomsChanged(ListDiff::Remove { index: 0 }));
    c.apply(Event::RoomsBatchEnd);
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!k:x"))));
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invite("!j:x"))));
    assert_eq!(c.state.unread_notices(), 2);
}

/// A read identity notice is remembered while the change is open and pruned when it is
/// resolved, so the next change of that user is news.
#[test]
fn a_read_identity_entry_is_pruned_with_its_change() {
    let mut c = signed_in();
    let room = RoomId::new("!r:x").unwrap();
    c.dispatch(Command::SelectRoom(room.clone()));
    let warn = |users: Vec<UserId>, was: Vec<UserId>| Event::IdentityWarnings {
        room: RoomId::new("!r:x").unwrap(),
        users,
        was_verified: was,
    };
    let is_identity = |c: &Core| {
        c.state
            .read_notices
            .iter()
            .filter(|(_, k)| matches!(k, NoticeKind::IdentityChange { .. }))
            .count()
    };
    c.apply(warn(vec![uid("@bob:x")], vec![]));
    c.dispatch(Command::OpenNotices);
    assert_eq!(is_identity(&c), 1);
    // The same user's change turns into a verification violation: that is news.
    c.apply(warn(vec![uid("@bob:x")], vec![uid("@bob:x")]));
    assert_eq!(c.state.unread_notices(), 1);
    assert_eq!(is_identity(&c), 0, "the old key is not a current change");
    c.dispatch(Command::OpenNotices);
    assert_eq!(is_identity(&c), 1);
    // Resolved: nothing is kept, and the next change is unread.
    c.apply(warn(vec![], vec![]));
    assert_eq!(is_identity(&c), 0);
    c.apply(warn(vec![uid("@bob:x")], vec![uid("@bob:x")]));
    assert_eq!(c.state.unread_notices(), 1);
}

#[test]
fn a_removal_leaves_a_notice_with_its_reason_until_dismissed() {
    let mut c = signed_in();
    let room = RoomId::new("!hall:x").unwrap();
    let ch = c.apply(Event::RemovedFromRoom {
        room: room.clone(),
        name: "Town Hall".into(),
        by: "Alice".into(),
        reason: Some("spamming".into()),
        banned: false,
    });
    assert!(ch.contains(&Change::Notices));
    let n = c.state.active_notices().next().expect("a notice").clone();
    assert!(!n.read);
    assert_eq!(
        n.kind,
        NoticeKind::RemovedFromRoom {
            room,
            name: "Town Hall".into(),
            by: "Alice".into(),
            reason: Some("spamming".into()),
            banned: false,
        }
    );
    // Not derived from the state: a later event keeps it.
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![])));
    assert_eq!(c.state.active_notices().count(), 1);
    c.dispatch(Command::DismissNotice(n.id));
    assert_eq!(c.state.active_notices().count(), 0);
}
