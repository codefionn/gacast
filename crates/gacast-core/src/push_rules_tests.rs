//! Push rules: the commands that change them, the events that report them, sign-out.

use crate::{
    Account, AccountId, Change, Command, Core, Event, ListDiff, Membership, NotificationMode,
    Protection, PushRules, RoomId, RoomSummary, is_muted, room_mode,
};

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
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![RoomSummary {
        id: rid("!a:x"),
        name: "a".into(),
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
    }])));
    c
}

#[test]
fn a_room_mode_goes_out_only_when_it_changes() {
    let mut c = signed_in();
    let mute = Command::SetRoomNotificationMode {
        room: rid("!a:x"),
        mode: Some(NotificationMode::Mute),
    };
    assert_eq!(c.dispatch(mute.clone()), Some(mute.clone()));
    // Core waits for the server: the room is not muted yet.
    assert!(!is_muted(c.state(), &rid("!a:x")));
    let changes = c.apply(Event::RoomNotificationModeChanged {
        room: rid("!a:x"),
        mode: Some(NotificationMode::Mute),
    });
    assert!(changes.contains(&Change::RoomNotificationMode(rid("!a:x"))));
    assert!(is_muted(c.state(), &rid("!a:x")));
    assert_eq!(c.dispatch(mute), None);
    let unknown = Command::SetRoomNotificationMode {
        room: rid("!zz:x"),
        mode: Some(NotificationMode::Mute),
    };
    assert_eq!(c.dispatch(unknown), None);
    // Back to the default.
    let back = Command::SetRoomNotificationMode {
        room: rid("!a:x"),
        mode: None,
    };
    assert_eq!(c.dispatch(back.clone()), Some(back));
    c.apply(Event::RoomNotificationModeChanged {
        room: rid("!a:x"),
        mode: None,
    });
    assert_eq!(room_mode(c.state(), &rid("!a:x")), None);
}

#[test]
fn account_commands_skip_what_the_server_already_has() {
    let mut c = signed_in();
    let rules = PushRules {
        keywords: vec!["lunch".into()],
        ..PushRules::default()
    };
    assert!(
        c.apply(Event::PushRulesChanged(rules.clone()))
            .contains(&Change::PushRules)
    );
    assert!(
        !c.apply(Event::PushRulesChanged(rules))
            .contains(&Change::PushRules)
    );

    let dm_all = Command::SetDefaultNotificationMode {
        dm: true,
        mode: NotificationMode::AllMessages,
    };
    assert_eq!(c.dispatch(dm_all), None);
    let dm_mentions = Command::SetDefaultNotificationMode {
        dm: true,
        mode: NotificationMode::MentionsAndKeywords,
    };
    assert_eq!(c.dispatch(dm_mentions.clone()), Some(dm_mentions));
    let mute_default = Command::SetDefaultNotificationMode {
        dm: false,
        mode: NotificationMode::Mute,
    };
    assert_eq!(c.dispatch(mute_default), None);

    assert_eq!(c.dispatch(Command::AddKeyword("lunch".into())), None);
    assert_eq!(c.dispatch(Command::AddKeyword("   ".into())), None);
    assert_eq!(
        c.dispatch(Command::AddKeyword("  deploy ".into())),
        Some(Command::AddKeyword("deploy".into()))
    );
    assert_eq!(c.dispatch(Command::RemoveKeyword("deploy".into())), None);
    assert_eq!(
        c.dispatch(Command::RemoveKeyword("lunch".into())),
        Some(Command::RemoveKeyword("lunch".into()))
    );

    assert_eq!(c.dispatch(Command::SetRoomMentionNotify(true)), None);
    assert_eq!(
        c.dispatch(Command::SetRoomMentionNotify(false)),
        Some(Command::SetRoomMentionNotify(false))
    );
}

#[test]
fn signing_out_forgets_the_push_rules() {
    let mut c = signed_in();
    c.apply(Event::PushRulesChanged(PushRules::default()));
    c.apply(Event::RoomNotificationModeChanged {
        room: rid("!a:x"),
        mode: Some(NotificationMode::Mute),
    });
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert!(c.state().push_rules.is_none());
    assert!(c.state().room_modes.is_empty());
}

/// A space's menu checks the mode all of its joined rooms have, and none when they differ.
#[test]
fn the_rooms_of_a_space_share_a_mode_or_do_not() {
    use crate::{SpaceMode, space_mode, space_rooms};
    let mut c = signed_in();
    let space = rid("!s:x");
    assert_eq!(space_mode(&c.state, &space), SpaceMode::NoRooms);
    let room = |id: &str| RoomSummary {
        id: rid(id),
        parent_spaces: vec![space.clone()],
        ..c.state.rooms[0].clone()
    };
    let rooms = vec![room("!b:x"), room("!c:x")];
    c.apply(Event::RoomsChanged(ListDiff::Reset(rooms)));
    assert_eq!(space_rooms(&c.state, &space), [rid("!b:x"), rid("!c:x")]);
    assert_eq!(space_mode(&c.state, &space), SpaceMode::All(None));
    let mute = |c: &mut Core, id: &str| {
        c.apply(Event::RoomNotificationModeChanged {
            room: rid(id),
            mode: Some(NotificationMode::Mute),
        });
    };
    mute(&mut c, "!b:x");
    assert_eq!(space_mode(&c.state, &space), SpaceMode::Mixed);
    mute(&mut c, "!c:x");
    assert_eq!(
        space_mode(&c.state, &space),
        SpaceMode::All(Some(NotificationMode::Mute))
    );
}
