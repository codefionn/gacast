//! The room settings dialog: the power gate on every change, the checks core makes before a
//! change goes out, and the per-field saving and error state.

use crate::{
    Account, AccountId, Change, Command, Core, Event, HistoryVisibility, JoinRule, ListDiff,
    Membership, Message, Protection, RoomId, RoomSettings, RoomSummary, SettingChange,
    SettingsField, SettingsPower,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn summary(id: &str) -> RoomSummary {
    RoomSummary {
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
    }
}

fn settings(power: SettingsPower) -> RoomSettings {
    RoomSettings {
        name: "Book club".into(),
        topic: String::new(),
        avatar: None,
        join_rule: JoinRule::Invite,
        history: HistoryVisibility::Shared,
        canonical_alias: None,
        alt_aliases: vec![],
        encrypted: false,
        published: Some(false),
        server: "x".into(),
        power,
    }
}

const ALL: SettingsPower = SettingsPower {
    name: true,
    topic: true,
    avatar: true,
    join_rule: true,
    history: true,
    aliases: true,
    encryption: true,
    directory: true,
};

/// Signed in with `!r:x` open and its settings reported with `power`.
fn open(power: SettingsPower) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        summary("!r:x"),
        summary("!o:x"),
    ])));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Reset(vec![]),
    });
    c.apply(Event::RoomSettingsChanged {
        room: rid("!r:x"),
        settings: settings(power),
    });
    assert!(
        c.dispatch(Command::OpenRoomSettings { room: rid("!r:x") })
            .is_none()
    );
    c
}

fn change(c: &mut Core, change: SettingChange) -> Option<Command> {
    c.dispatch(Command::ChangeRoomSetting {
        room: rid("!r:x"),
        change,
    })
}

fn every_change() -> Vec<SettingChange> {
    vec![
        SettingChange::Name("New".into()),
        SettingChange::Topic("Books".into()),
        SettingChange::Avatar(Some("/a.png".into())),
        SettingChange::JoinRule(JoinRule::Public),
        SettingChange::History(HistoryVisibility::Joined),
        SettingChange::AddAlias("books".into()),
        SettingChange::EnableEncryption,
        SettingChange::Published(true),
    ]
}

#[test]
fn a_member_without_power_sends_nothing() {
    let mut c = open(SettingsPower::default());
    for ch in every_change() {
        assert!(change(&mut c, ch.clone()).is_none(), "{ch:?} went out");
    }
    assert!(
        c.dispatch(Command::PickRoomAvatar {
            room: rid("!r:x"),
            title: String::new(),
        })
        .is_none()
    );
    let p = c.state().room_settings.as_ref().unwrap();
    assert!(p.saving.is_empty());
    assert!(!p.allowed(SettingsField::Name));
}

#[test]
fn an_admin_sends_every_change_and_each_field_shows_saving() {
    let mut c = open(ALL);
    for ch in every_change() {
        let field = ch.field();
        let out = change(&mut c, ch.clone()).expect("goes out");
        let Command::ChangeRoomSetting { change: sent, .. } = out else {
            panic!("not a settings change");
        };
        if let SettingChange::AddAlias(a) = sent {
            assert_eq!(a, "#books:x", "core makes the full address");
        } else {
            assert_eq!(sent, ch);
        }
        let p = c.state().room_settings.as_ref().unwrap();
        assert!(p.saving.contains(&field));
        assert!(
            !p.can_change(field),
            "a field saving takes no second change"
        );
    }
}

#[test]
fn only_one_power_flag_opens_only_its_control() {
    let mut c = open(SettingsPower {
        topic: true,
        ..SettingsPower::default()
    });
    assert!(change(&mut c, SettingChange::Name("New".into())).is_none());
    assert!(change(&mut c, SettingChange::Topic("Books".into())).is_some());
}

#[test]
fn changes_that_change_nothing_or_are_malformed_stay_local() {
    let mut c = open(ALL);
    assert!(change(&mut c, SettingChange::Name(" Book club ".into())).is_none());
    assert!(change(&mut c, SettingChange::JoinRule(JoinRule::Invite)).is_none());
    assert!(change(&mut c, SettingChange::JoinRule(JoinRule::Restricted(None))).is_none());
    assert!(change(&mut c, SettingChange::Published(false)).is_none());
    assert!(
        change(&mut c, SettingChange::Avatar(None)).is_none(),
        "no picture to remove"
    );
    assert!(
        change(&mut c, SettingChange::SetCanonical(Some("#nope:x".into()))).is_none(),
        "only an address of the room can be the main one"
    );
    assert!(change(&mut c, SettingChange::AddAlias("Bad Alias".into())).is_none());
    let p = c.state().room_settings.as_ref().unwrap();
    assert_eq!(
        p.errors.get(&SettingsField::Aliases),
        Some(&Message::new("room_settings.alias_invalid"))
    );
}

#[test]
fn restricted_needs_a_space_and_a_server_that_has_it() {
    let mut c = open(ALL);
    let rule = SettingChange::JoinRule(JoinRule::Restricted(Some(rid("!space:x"))));
    c.state.server_restricted = false;
    assert!(change(&mut c, rule.clone()).is_none());
    c.state.server_restricted = true;
    assert!(change(&mut c, rule).is_some());
}

#[test]
fn encryption_is_one_way() {
    let mut c = open(ALL);
    c.dispatch(Command::AskRoomEncryption { ask: true });
    assert!(c.state().room_settings.as_ref().unwrap().confirm_encryption);
    assert!(change(&mut c, SettingChange::EnableEncryption).is_some());
    let p = c.state().room_settings.as_ref().unwrap();
    assert!(!p.confirm_encryption, "the warning closes when it goes out");
    let mut on = settings(ALL);
    on.encrypted = true;
    c.apply(Event::RoomSettingsChanged {
        room: rid("!r:x"),
        settings: on,
    });
    c.apply(Event::RoomSettingSaved {
        room: rid("!r:x"),
        field: SettingsField::Encryption,
        error: None,
    });
    assert!(change(&mut c, SettingChange::EnableEncryption).is_none());
    c.dispatch(Command::AskRoomEncryption { ask: true });
    assert!(!c.state().room_settings.as_ref().unwrap().confirm_encryption);
}

#[test]
fn a_failed_save_shows_on_its_field_until_the_next_try() {
    let mut c = open(ALL);
    change(&mut c, SettingChange::Topic("Books".into())).unwrap();
    let changes = c.apply(Event::RoomSettingSaved {
        room: rid("!r:x"),
        field: SettingsField::Topic,
        error: Some(Message::new("err.external")),
    });
    assert_eq!(changes, [Change::RoomSettings]);
    let p = c.state().room_settings.as_ref().unwrap();
    assert!(p.saving.is_empty());
    assert!(p.errors.contains_key(&SettingsField::Topic));
    change(&mut c, SettingChange::Topic("Books".into())).unwrap();
    assert!(
        !c.state()
            .room_settings
            .as_ref()
            .unwrap()
            .errors
            .contains_key(&SettingsField::Topic)
    );
}

#[test]
fn a_report_without_the_directory_keeps_what_was_known() {
    let mut c = open(ALL);
    let mut s = settings(ALL);
    s.published = Some(true);
    c.apply(Event::RoomSettingsChanged {
        room: rid("!r:x"),
        settings: s.clone(),
    });
    s.published = None;
    s.topic = "t".into();
    c.apply(Event::RoomSettingsChanged {
        room: rid("!r:x"),
        settings: s,
    });
    let got = c.state().room_settings.as_ref().unwrap();
    assert_eq!(got.settings.as_ref().unwrap().published, Some(true));
}

#[test]
fn the_dialog_belongs_to_the_open_room() {
    let mut c = open(ALL);
    assert!(
        c.dispatch(Command::ChangeRoomSetting {
            room: rid("!o:x"),
            change: SettingChange::Name("x".into()),
        })
        .is_none()
    );
    c.dispatch(Command::SelectRoom(rid("!o:x")));
    assert!(c.state().room_settings.is_none());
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

/// Nothing reports a space's settings on its own, so opening its dialog asks the adapter and
/// closing it tells the adapter to stop. The open room's settings went when the space's
/// took their place, so its dialog asks for them once.
#[test]
fn the_settings_of_a_space_are_asked_for_and_given_back() {
    let mut c = open(ALL);
    c.dispatch(Command::CloseRoomSettings);
    c.apply(Event::SpacesChanged(ListDiff::Reset(vec![space("!s:x")])));
    let ask = Command::OpenRoomSettings { room: rid("!s:x") };
    assert_eq!(c.dispatch(ask.clone()), Some(ask));
    let panel = c.state.room_settings.clone().unwrap();
    assert!(panel.open && panel.space && panel.settings.is_none());
    // The open room's watcher goes on reporting: the space's dialog keeps its place.
    c.apply(Event::RoomSettingsChanged {
        room: rid("!r:x"),
        settings: settings(ALL),
    });
    assert_eq!(c.state.room_settings.as_ref().unwrap().room, rid("!s:x"));
    let ch = c.apply(Event::RoomSettingsChanged {
        room: rid("!s:x"),
        settings: settings(ALL),
    });
    assert!(ch.contains(&Change::RoomSettings));
    let rename = Command::ChangeRoomSetting {
        room: rid("!s:x"),
        change: SettingChange::Name("Club".into()),
    };
    assert_eq!(c.dispatch(rename.clone()), Some(rename));

    assert_eq!(
        c.dispatch(Command::CloseRoomSettings),
        Some(Command::CloseRoomSettings)
    );
    assert_eq!(c.state.room_settings, None);
    let again = Command::OpenRoomSettings { room: rid("!r:x") };
    assert_eq!(c.dispatch(again.clone()), Some(again));
    assert!(!c.state.room_settings.as_ref().unwrap().space);
    // A room that is neither open nor a space has no dialog.
    c.dispatch(Command::CloseRoomSettings);
    assert_eq!(
        c.dispatch(Command::OpenRoomSettings { room: rid("!o:x") }),
        None
    );
}
