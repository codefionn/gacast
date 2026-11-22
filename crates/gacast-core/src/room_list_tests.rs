//! Room tags and room upgrades: the tag command, the events that report tags and upgrade
//! links, the list order and the hiding of replaced rooms.

use crate::{
    Account, AccountId, Change, Command, Core, Event, ListDiff, Membership, Protection,
    Replacement, RoomId, RoomSummary, RoomTag, arrange, replaced_and_joined,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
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

fn signed_in(rooms: &[&str]) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(
        rooms
            .iter()
            .map(|r| summary(r, Membership::Joined))
            .collect(),
    )));
    c
}

fn ids(rooms: &[RoomSummary]) -> Vec<&str> {
    rooms.iter().map(|r| r.id.as_str()).collect()
}

#[test]
fn set_tag_goes_to_the_adapter_only_when_it_changes() {
    let mut c = signed_in(&["!a:x"]);
    let cmd = Command::SetRoomTag {
        room: rid("!a:x"),
        tag: Some(RoomTag::Favourite),
    };
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd.clone()));
    c.apply(Event::RoomTagChanged {
        room: rid("!a:x"),
        tag: Some(RoomTag::Favourite),
    });
    assert_eq!(c.dispatch(cmd), None);
    // A room core does not know is not tagged.
    let unknown = Command::SetRoomTag {
        room: rid("!zz:x"),
        tag: Some(RoomTag::LowPriority),
    };
    assert_eq!(c.dispatch(unknown), None);
}

#[test]
fn tag_events_report_a_change_once() {
    let mut c = signed_in(&["!a:x"]);
    let ev = || Event::RoomTagChanged {
        room: rid("!a:x"),
        tag: Some(RoomTag::LowPriority),
    };
    assert!(c.apply(ev()).contains(&Change::RoomTag(rid("!a:x"))));
    assert!(!c.apply(ev()).contains(&Change::RoomTag(rid("!a:x"))));
    c.apply(Event::RoomTagChanged {
        room: rid("!a:x"),
        tag: None,
    });
    assert!(c.state().room_tags.is_empty());
}

#[test]
fn favourites_lead_and_low_priority_trails_in_a_stable_order() {
    let mut c = signed_in(&["!a:x", "!b:x", "!c:x", "!d:x", "!e:x"]);
    for (room, tag) in [
        ("!a:x", RoomTag::LowPriority),
        ("!d:x", RoomTag::Favourite),
        ("!b:x", RoomTag::Favourite),
        ("!c:x", RoomTag::LowPriority),
    ] {
        c.apply(Event::RoomTagChanged {
            room: rid(room),
            tag: Some(tag),
        });
    }
    let s = c.state();
    let order = arrange(s, s.rooms.clone());
    assert_eq!(ids(&order), ["!b:x", "!d:x", "!e:x", "!a:x", "!c:x"]);
}

#[test]
fn a_replaced_room_leaves_the_list_once_the_new_room_is_joined() {
    let mut c = signed_in(&["!old:x"]);
    let changes = c.apply(Event::ReplacementChanged {
        room: rid("!old:x"),
        replacement: Replacement {
            successor: Some(rid("!new:x")),
            predecessor: None,
            via: vec!["x".into()],
        },
    });
    assert!(changes.contains(&Change::Replacements));
    // Not joined yet: the old room stays so the banner can offer the join.
    assert!(!replaced_and_joined(c.state(), &rid("!old:x")));
    assert_eq!(
        ids(&arrange(c.state(), c.state().rooms.clone())),
        ["!old:x"]
    );
    c.apply(Event::RoomsChanged(ListDiff::PushBack(summary(
        "!new:x",
        Membership::Invited {
            inviter: "b".into(),
        },
    ))));
    assert!(!replaced_and_joined(c.state(), &rid("!old:x")));
    c.apply(Event::RoomsChanged(ListDiff::Set {
        index: 1,
        value: summary("!new:x", Membership::Joined),
    }));
    assert!(replaced_and_joined(c.state(), &rid("!old:x")));
    assert_eq!(
        ids(&arrange(c.state(), c.state().rooms.clone())),
        ["!new:x"]
    );
    // The old room is still known, so the new room's link opens its history.
    assert!(c.state().rooms.iter().any(|r| r.id == rid("!old:x")));
}

#[test]
fn an_empty_replacement_is_forgotten_and_sign_out_clears_both_maps() {
    let mut c = signed_in(&["!a:x"]);
    c.apply(Event::ReplacementChanged {
        room: rid("!a:x"),
        replacement: Replacement {
            successor: None,
            predecessor: Some(rid("!older:x")),
            via: Vec::new(),
        },
    });
    c.apply(Event::RoomTagChanged {
        room: rid("!a:x"),
        tag: Some(RoomTag::Favourite),
    });
    assert_eq!(
        crate::predecessor_of(c.state(), &rid("!a:x")),
        Some(&rid("!older:x"))
    );
    assert!(
        !c.apply(Event::ReplacementChanged {
            room: rid("!b:x"),
            replacement: Replacement::default(),
        })
        .contains(&Change::Replacements)
    );
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert!(c.state().room_tags.is_empty());
    assert!(c.state().replacements.is_empty());
}

#[test]
fn joining_the_successor_runs_once_and_keeps_its_error() {
    let mut c = Core::default();
    let old = rid("!old:x");
    let join = Command::JoinSuccessor { room: old.clone() };
    // A room that was not replaced has nothing to join.
    assert_eq!(c.dispatch(join.clone()), None);
    c.apply(Event::ReplacementChanged {
        room: old.clone(),
        replacement: Replacement {
            successor: Some(rid("!new:x")),
            predecessor: None,
            via: vec!["x".into()],
        },
    });
    assert_eq!(c.dispatch(join.clone()), Some(join.clone()));
    assert_eq!(c.dispatch(join.clone()), None, "a join is on its way");
    // An answer for another room changes nothing.
    assert!(
        c.apply(Event::SuccessorJoined {
            room: rid("!else:x"),
            error: None,
        })
        .is_empty()
    );
    assert_eq!(
        c.apply(Event::SuccessorJoined {
            room: old.clone(),
            error: Some(crate::Message::new("err.network")),
        }),
        [Change::Replacements]
    );
    let s = c.state();
    assert!(s.successor_joins.is_empty());
    assert!(s.successor_errors.contains_key(&old));
    // Trying again clears the error.
    assert_eq!(c.dispatch(join.clone()), Some(join));
    assert!(c.state().successor_errors.is_empty());
}
