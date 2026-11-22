//! Knocking: the requests to join in the member list and the Ask to join preview.

use crate::{
    Account, AccountId, Command, Core, Event, KnockRequest, KnockRequests, KnockState, ListDiff,
    Membership, Message, PendingOp, Protection, PublicRoom, RoomId, RoomSummary, UserId,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

fn open_room() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    let summary = |id: &str| RoomSummary {
        id: rid(id),
        name: id.into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: false,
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
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        summary("!r:x"),
        summary("!o:x"),
    ])));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c
}

fn requests(room: &str, can_invite: bool, can_kick: bool) -> KnockRequests {
    KnockRequests {
        room: rid(room),
        requests: vec![
            KnockRequest {
                user: uid("@zed:x"),
                name: Some("Zed".into()),
                avatar: None,
                reason: None,
            },
            KnockRequest {
                user: uid("@bob:x"),
                name: Some("Bob".into()),
                avatar: None,
                reason: Some("Friend of Alice".into()),
            },
        ],
        can_invite,
        can_kick,
    }
}

fn knock_room(knock: bool) -> PublicRoom {
    PublicRoom {
        id: rid("!k:x"),
        alias: Some("#k:x".into()),
        name: Some("Knock".into()),
        topic: None,
        members: 3,
        is_space: false,
        knock,
    }
}

#[test]
fn knock_requests_of_the_open_room_are_kept_sorted() {
    let mut c = open_room();
    c.apply(Event::KnockRequestsChanged(requests("!r:x", true, true)));
    let k = c.state.knock_requests.as_ref().unwrap();
    assert_eq!(k.requests[0].user, uid("@bob:x"));
    assert_eq!(
        k.of(&uid("@bob:x")).unwrap().reason.as_deref(),
        Some("Friend of Alice")
    );
}

#[test]
fn knock_requests_of_another_room_are_dropped() {
    let mut c = open_room();
    c.apply(Event::KnockRequestsChanged(requests("!o:x", true, true)));
    assert!(c.state.knock_requests.is_none());
}

#[test]
fn knock_approve_and_deny_need_power_and_a_request() {
    let mut c = open_room();
    c.apply(Event::KnockRequestsChanged(requests("!r:x", false, false)));
    let approve = Command::ApproveKnock {
        room: rid("!r:x"),
        user: uid("@bob:x"),
    };
    let deny = Command::DenyKnock {
        room: rid("!r:x"),
        user: uid("@bob:x"),
        reason: None,
    };
    assert!(c.dispatch(approve.clone()).is_none());
    assert!(c.dispatch(deny.clone()).is_none());
    c.apply(Event::KnockRequestsChanged(requests("!r:x", true, true)));
    let stranger = Command::ApproveKnock {
        room: rid("!r:x"),
        user: uid("@eve:x"),
    };
    assert!(c.dispatch(stranger).is_none());
    assert!(c.dispatch(approve.clone()).is_some());
    assert!(c.state.pending.contains(&PendingOp::AnswerKnock));
    // One answer at a time.
    assert!(c.dispatch(deny.clone()).is_none());
    c.apply(Event::OpFinished {
        op: PendingOp::AnswerKnock,
        error: None,
    });
    assert!(c.dispatch(deny).is_some());
}

#[test]
fn knock_preview_opens_only_for_knock_rooms() {
    let mut c = open_room();
    assert!(
        c.dispatch(Command::OpenKnock {
            room: knock_room(false)
        })
        .is_none()
    );
    assert!(c.state.knock.is_none());
    c.dispatch(Command::OpenKnock {
        room: knock_room(true),
    });
    assert_eq!(c.state.knock.as_ref().unwrap().state, KnockState::Editing);
    assert_eq!(c.state.knock.as_ref().unwrap().address(), "#k:x");
}

#[test]
fn knock_goes_once_and_then_shows_pending() {
    let mut c = open_room();
    let knock = Command::Knock {
        room: rid("!k:x"),
        address: "#k:x".into(),
        reason: Some("hi".into()),
    };
    // No preview, no knock.
    assert!(c.dispatch(knock.clone()).is_none());
    c.dispatch(Command::OpenKnock {
        room: knock_room(true),
    });
    assert!(c.dispatch(knock.clone()).is_some());
    assert_eq!(c.state.knock.as_ref().unwrap().state, KnockState::Sending);
    assert!(c.dispatch(knock).is_none());
    c.apply(Event::Knocked {
        room: rid("!k:x"),
        result: Ok(()),
    });
    assert_eq!(c.state.knock.as_ref().unwrap().state, KnockState::Pending);
    assert!(c.state.knocked.contains(&rid("!k:x")));
    // Opened again later, the preview still says the request waits.
    c.dispatch(Command::CloseKnock);
    c.dispatch(Command::OpenKnock {
        room: knock_room(true),
    });
    assert_eq!(c.state.knock.as_ref().unwrap().state, KnockState::Pending);
}

#[test]
fn knock_failure_shows_why_and_can_be_retried() {
    let mut c = open_room();
    c.dispatch(Command::OpenKnock {
        room: knock_room(true),
    });
    let knock = Command::Knock {
        room: rid("!k:x"),
        address: "#k:x".into(),
        reason: None,
    };
    c.dispatch(knock.clone());
    c.apply(Event::Knocked {
        room: rid("!k:x"),
        result: Err(Message::new("err.knock")),
    });
    assert!(matches!(
        c.state.knock.as_ref().unwrap().state,
        KnockState::Failed(_)
    ));
    assert!(!c.state.knocked.contains(&rid("!k:x")));
    assert!(c.dispatch(knock).is_some());
}

#[test]
fn knock_reason_trims_blanks() {
    assert_eq!(crate::knock_reason("  "), None);
    assert_eq!(crate::knock_reason(" hi "), Some("hi".into()));
}

#[test]
fn a_denied_knock_offers_the_request_again() {
    let mut c = open_room();
    c.dispatch(Command::OpenKnock {
        room: knock_room(true),
    });
    c.dispatch(Command::Knock {
        room: rid("!k:x"),
        address: "#k:x".into(),
        reason: None,
    });
    c.apply(Event::Knocked {
        room: rid("!k:x"),
        result: Ok(()),
    });
    c.apply(Event::KnockedRooms([rid("!k:x")].into()));
    assert_eq!(c.state.knock.as_ref().unwrap().state, KnockState::Pending);
    // The server no longer lists the knock: it was denied.
    c.apply(Event::KnockedRooms(Default::default()));
    assert!(!c.state.knocked.contains(&rid("!k:x")));
    assert_eq!(c.state.knock.as_ref().unwrap().state, KnockState::Editing);
}

#[test]
fn a_knock_still_pending_after_a_restart_shows_pending() {
    let mut c = open_room();
    c.apply(Event::KnockedRooms([rid("!k:x")].into()));
    c.dispatch(Command::OpenKnock {
        room: knock_room(true),
    });
    assert_eq!(c.state.knock.as_ref().unwrap().state, KnockState::Pending);
}
