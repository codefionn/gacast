//! The auto-away state machine, the presence words, and how core keeps presence.

use crate::{
    AWAY_AFTER_MS, AutoAway, Change, Command, Core, Event, Message, Presence, PresenceKind, UserId,
    effective_presence, last_active_message, presence_messages, presence_of, watched,
};

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

#[test]
fn the_app_goes_away_after_the_idle_time_and_comes_back_on_input() {
    let mut a = AutoAway::new(0);
    assert_eq!(a.tick(AWAY_AFTER_MS - 1, false, false), None);
    assert_eq!(a.tick(AWAY_AFTER_MS, false, false), Some(true));
    assert!(a.away());
    // Still idle: nothing new to send.
    assert_eq!(a.tick(AWAY_AFTER_MS + 10_000, false, false), None);
    a.input(AWAY_AFTER_MS + 20_000);
    assert_eq!(a.tick(AWAY_AFTER_MS + 20_001, false, false), Some(false));
    assert!(!a.away());
}

#[test]
fn locking_goes_away_at_once_and_input_while_locked_does_not_come_back() {
    let mut a = AutoAway::new(0);
    assert_eq!(a.tick(1_000, true, false), Some(true));
    a.input(2_000);
    assert_eq!(a.tick(2_001, true, false), None);
    // Unlocked after recent input: back.
    assert_eq!(a.tick(3_000, false, false), Some(false));
}

#[test]
fn unlocking_after_a_long_idle_stays_away_until_input() {
    let mut a = AutoAway::new(0);
    assert_eq!(a.tick(10, true, false), Some(true));
    assert_eq!(a.tick(AWAY_AFTER_MS * 2, false, false), None);
    a.input(AWAY_AFTER_MS * 2 + 5);
    assert_eq!(a.tick(AWAY_AFTER_MS * 2 + 6, false, false), Some(false));
}

#[test]
fn a_call_holds_auto_away_back_and_the_idle_time_counts_from_its_end() {
    let mut a = AutoAway::new(0);
    assert_eq!(a.tick(AWAY_AFTER_MS * 3, false, true), None);
    // Locking during the call does not go away either.
    assert_eq!(a.tick(AWAY_AFTER_MS * 3 + 1, true, true), None);
    let end = AWAY_AFTER_MS * 4;
    assert_eq!(a.tick(end, false, true), None);
    assert_eq!(a.tick(end + AWAY_AFTER_MS - 1, false, false), None);
    assert_eq!(a.tick(end + AWAY_AFTER_MS, false, false), Some(true));
    // A call that starts while away brings the app back.
    assert_eq!(a.tick(end + AWAY_AFTER_MS + 1, false, true), Some(false));
}

#[test]
fn input_from_the_past_does_not_move_the_clock_back() {
    let mut a = AutoAway::new(1_000);
    a.input(10);
    assert_eq!(a.tick(1_000 + AWAY_AFTER_MS - 1, false, false), None);
}

#[test]
fn auto_away_only_changes_a_user_who_chose_online() {
    assert_eq!(
        effective_presence(PresenceKind::Online, true),
        PresenceKind::Unavailable
    );
    assert_eq!(
        effective_presence(PresenceKind::Online, false),
        PresenceKind::Online
    );
    assert_eq!(
        effective_presence(PresenceKind::Offline, true),
        PresenceKind::Offline
    );
    assert_eq!(
        effective_presence(PresenceKind::Unavailable, false),
        PresenceKind::Unavailable
    );
}

#[test]
fn the_choice_round_trips_through_its_stored_name() {
    for k in [
        PresenceKind::Online,
        PresenceKind::Unavailable,
        PresenceKind::Offline,
    ] {
        assert_eq!(PresenceKind::parse(k.as_str()), Some(k));
    }
    assert_eq!(PresenceKind::parse("busy"), None);
}

#[test]
fn last_active_counts_minutes_hours_and_days() {
    let now = 10 * 86_400_000;
    assert_eq!(
        last_active_message(now - 30_000, now),
        Message::new("presence.active_now")
    );
    assert_eq!(
        last_active_message(now - 5 * 60_000, now),
        Message::new("presence.active_minutes").with("count", 5u64)
    );
    assert_eq!(
        last_active_message(now - 3 * 3_600_000, now),
        Message::new("presence.active_hours").with("count", 3u64)
    );
    assert_eq!(
        last_active_message(now - 2 * 86_400_000, now),
        Message::new("presence.active_days").with("count", 2u64)
    );
    let p = Presence {
        kind: PresenceKind::Unavailable,
        last_active: Some(now - 60_000),
        currently_active: false,
    };
    let (state, last) = presence_messages(&p, now);
    assert_eq!(state, Message::new("presence.away"));
    assert_eq!(
        last,
        Some(Message::new("presence.active_minutes").with("count", 1u64))
    );
}

#[test]
fn no_dot_shows_until_the_server_reports_presence() {
    let mut core = Core::new();
    let bob = uid("@bob:hs");
    assert!(presence_of(core.state(), &bob).is_none());
    let p = Presence {
        kind: PresenceKind::Online,
        last_active: None,
        currently_active: true,
    };
    let changes = core.apply(Event::PresenceChanged {
        user: bob.clone(),
        presence: p,
    });
    assert!(changes.contains(&Change::Presence));
    assert!(core.state().presence_supported);
    assert_eq!(presence_of(core.state(), &bob), Some(&p));
    // The same report again changes nothing.
    assert!(
        core.apply(Event::PresenceChanged {
            user: bob.clone(),
            presence: p,
        })
        .is_empty()
    );
    // The adapter found the server does not track presence: the dots go.
    core.apply(Event::PresenceSupported(false));
    assert!(presence_of(core.state(), &bob).is_none());
}

#[test]
fn the_own_choice_is_kept_and_only_a_change_goes_out() {
    let mut core = Core::new();
    assert_eq!(core.state().own_presence, PresenceKind::Online);
    assert_eq!(
        core.dispatch(Command::SetPresence(PresenceKind::Online)),
        None
    );
    assert_eq!(
        core.dispatch(Command::SetPresence(PresenceKind::Offline)),
        Some(Command::SetPresence(PresenceKind::Offline))
    );
    assert_eq!(core.state().own_presence, PresenceKind::Offline);
    core.apply(Event::OwnPresenceLoaded(PresenceKind::Unavailable));
    assert_eq!(core.state().own_presence, PresenceKind::Unavailable);
    assert_eq!(
        core.dispatch(Command::AutoAway(true)),
        Some(Command::AutoAway(true))
    );
}

#[test]
fn a_poll_that_only_shifts_the_time_within_the_minute_changes_nothing() {
    let mut core = Core::new();
    let bob = uid("@bob:hs");
    let at = |t: u64| Presence {
        kind: PresenceKind::Unavailable,
        last_active: Some(t),
        currently_active: false,
    };
    core.apply(Event::PresenceChanged {
        user: bob.clone(),
        presence: at(600_000),
    });
    // A few ms of network delay on the next poll.
    assert!(
        core.apply(Event::PresenceChanged {
            user: bob.clone(),
            presence: at(600_007),
        })
        .is_empty()
    );
    // A new minute, or a new state, is a change of this user only.
    assert_eq!(
        core.apply(Event::PresenceChanged {
            user: bob.clone(),
            presence: at(700_000),
        }),
        vec![Change::PresenceOf(bob.clone())]
    );
    assert_eq!(
        core.apply(Event::PresenceChanged {
            user: bob.clone(),
            presence: Presence {
                kind: PresenceKind::Online,
                ..at(700_000)
            },
        }),
        vec![Change::PresenceOf(bob.clone())]
    );
}

#[test]
fn only_the_loaded_choice_marks_the_own_presence_changed() {
    let mut core = Core::new();
    assert_eq!(
        core.apply(Event::OwnPresenceLoaded(PresenceKind::Offline)),
        vec![Change::OwnPresence]
    );
    let changes = core.apply(Event::PresenceChanged {
        user: uid("@bob:hs"),
        presence: Presence::default(),
    });
    assert!(!changes.contains(&Change::OwnPresence));
}

#[test]
fn signing_out_drops_the_presence_of_the_last_account() {
    let mut core = Core::new();
    let id = crate::AccountId::new("@a:x").unwrap();
    core.apply(Event::SignedIn(crate::Account {
        id: id.clone(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: crate::Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    let bob = uid("@bob:hs");
    core.apply(Event::PresenceChanged {
        user: bob.clone(),
        presence: Presence {
            kind: PresenceKind::Online,
            last_active: None,
            currently_active: true,
        },
    });
    core.dispatch(Command::SetPresence(PresenceKind::Offline));
    assert!(core.state().presence_supported);
    core.apply(Event::SignedOut(id));
    assert!(presence_of(core.state(), &bob).is_none());
    assert!(!core.state().presence_supported);
    assert_eq!(core.state().own_presence, PresenceKind::Online);
}

fn dm(id: &str, peer: &str, membership: crate::Membership) -> crate::RoomSummary {
    crate::RoomSummary {
        id: crate::RoomId::new(id).unwrap(),
        name: peer.into(),
        is_dm: true,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: true,
        membership,
        dm_peer: Some(uid(peer)),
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

fn member(user: &str) -> crate::Member {
    crate::Member {
        user: uid(user),
        name: None,
        avatar: None,
    }
}

#[test]
fn the_watched_users_are_those_on_screen_and_the_dm_peers() {
    let mut core = Core::new();
    core.apply(Event::SignedIn(crate::Account {
        id: crate::AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: crate::Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    let s = &mut core.state;
    s.rooms = vec![
        dm("!d1:x", "@bob:x", crate::Membership::Joined),
        dm(
            "!d2:x",
            "@inviter:x",
            crate::Membership::Invited {
                inviter: "@inviter:x".into(),
            },
        ),
    ];
    // No panel: the peers of joined direct messages only.
    assert_eq!(watched(s), vec![uid("@bob:x")]);
    let open = crate::RoomId::new("!big:x").unwrap();
    s.timeline = Some((open.clone(), Vec::new()));
    let mut list = vec![member("@a:x"), member("@bob:x")];
    list.extend((0..30).map(|n| member(&format!("@m{n}:x"))));
    s.members = Some((open.clone(), list));
    // Listed but not shown: no members.
    assert_eq!(watched(s), vec![uid("@bob:x")]);
    s.side_panel = Some(crate::SidePanel::Members);
    let got = watched(s);
    assert_eq!(got.len(), crate::WATCH_MAX);
    // Without the user, without repeats, the members first.
    assert_eq!(&got[..3], &[uid("@bob:x"), uid("@m0:x"), uid("@m1:x")]);
    // A person panel puts its user first and keeps the room's members.
    s.side_panel = Some(crate::SidePanel::User(uid("@m25:x")));
    let got = watched(s);
    assert_eq!(&got[..2], &[uid("@m25:x"), uid("@bob:x")]);
    // The member list of another room does not count.
    s.timeline = Some((crate::RoomId::new("!other:x").unwrap(), Vec::new()));
    assert_eq!(watched(s), vec![uid("@m25:x"), uid("@bob:x")]);
    // A thread panel shows no presence.
    s.side_panel = Some(crate::SidePanel::Threads);
    assert_eq!(watched(s), vec![uid("@bob:x")]);
}

#[test]
fn watch_presence_goes_to_the_adapter() {
    let mut core = Core::new();
    let cmd = Command::WatchPresence(vec![uid("@bob:x")]);
    assert_eq!(core.dispatch(cmd.clone()), Some(cmd));
}
