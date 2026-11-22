//! Power levels: the editor's checks, its warnings and its dialog.

use crate::{
    Account, AccountId, Change, Command, Core, Event, ListDiff, LoadedPowers, Membership, Message,
    PowerChange, PowerDialogState, PowerDraft, PowerField, PowerLevels, PowerWarning, Protection,
    Role, RoomId, RoomSummary, UserId,
};

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

/// `@a:x` is at `own`, `@b:x` at 50, `@c:x` at 100 when `other_admin`.
fn levels(own: i64, other_admin: bool) -> PowerLevels {
    let mut l = PowerLevels::default();
    l.users.insert(uid("@a:x"), own);
    l.users.insert(uid("@b:x"), 50);
    if other_admin {
        l.users.insert(uid("@c:x"), 100);
    }
    l
}

fn draft(member: Option<(&str, &str)>, reqs: &[(PowerField, &str)]) -> PowerDraft {
    PowerDraft {
        member: member.map(|(u, l)| (uid(u), l.to_owned())),
        requirements: reqs.iter().map(|(f, t)| (*f, (*t).to_owned())).collect(),
    }
}

fn problem(l: &PowerLevels, d: &PowerDraft) -> Option<(PowerField, &'static str)> {
    crate::power::check(l, &uid("@a:x"), d)
        .err()
        .map(|p| (p.field, p.message.id()))
}

#[test]
fn roles_name_the_three_levels() {
    assert_eq!(Role::of(100), Role::Admin);
    assert_eq!(Role::of(50), Role::Moderator);
    assert_eq!(Role::of(0), Role::Default);
    assert_eq!(Role::of(42), Role::Custom(42));
    assert_eq!(Role::of(crate::CREATOR_LEVEL), Role::Creator);
    assert_eq!(Role::Moderator.level(), 50);
    assert_eq!(Role::Custom(42).level(), 42);
}

#[test]
fn creators_count_as_admins_and_stay_as_they_are() {
    let own = uid("@a:x");
    // A version 12 room: @z:x created it and is in no `users` entry.
    let mut l = levels(100, false);
    l.creators.insert(uid("@z:x"));
    assert_eq!(l.level_of(&uid("@z:x")), crate::CREATOR_LEVEL);
    // The only named admin steps down, but the creator is still there: no last-admin warning.
    let lower = PowerChange {
        member: Some((own.clone(), 50)),
        requirements: vec![],
    };
    assert_eq!(
        crate::power::warning(&l, &own, &lower),
        Some(PowerWarning::LowerSelf)
    );
    // Nobody changes a creator, not even another creator.
    assert!(!l.may_set_member(&own, &uid("@z:x")));
    let d = draft(Some(("@z:x", "50")), &[]);
    assert_eq!(
        problem(&l, &d),
        Some((PowerField::Member, "power.err.creator"))
    );
    l.creators.insert(own.clone());
    assert!(!l.may_set_member(&own, &uid("@z:x")));
    assert!(!l.may_set_member(&own, &own));
    // The creator's own level, as the form shows it, goes through unchanged.
    let d = draft(
        Some(("@a:x", &crate::CREATOR_LEVEL.to_string())),
        &[(PowerField::Ban, "100")],
    );
    let change = crate::power::check(&l, &own, &d).unwrap();
    assert_eq!(change.member, None);
    assert_eq!(change.requirements, vec![(PowerField::Ban, 100)]);
}

#[test]
fn what_the_user_may_change_is_known_before_save() {
    let own = uid("@a:x");
    let mut l = levels(50, true);
    l.ban = 75;
    assert!(l.may_set_requirement(&own, PowerField::Kick));
    assert!(!l.may_set_requirement(&own, PowerField::Ban));
    assert!(l.may_set_member(&own, &own));
    assert!(l.may_set_member(&own, &uid("@d:x")));
    assert!(!l.may_set_member(&own, &uid("@b:x")), "a peer at 50");
    assert!(!l.may_set_member(&own, &uid("@c:x")), "an admin above");
}

#[test]
fn nobody_and_nothing_goes_above_the_users_own_level() {
    let l = levels(50, true);
    let d = draft(Some(("@d:x", "51")), &[]);
    assert_eq!(
        problem(&l, &d),
        Some((PowerField::Member, "power.err.above_own"))
    );
    let d = draft(None, &[(PowerField::Invite, "60")]);
    assert_eq!(
        problem(&l, &d),
        Some((PowerField::Invite, "power.err.above_own"))
    );
    // A peer at the user's own level stays as they are.
    let d = draft(Some(("@b:x", "0")), &[]);
    assert_eq!(
        problem(&l, &d),
        Some((PowerField::Member, "power.err.peer"))
    );
    // A requirement above the user cannot come down either.
    let mut high = l.clone();
    high.ban = 75;
    let d = draft(None, &[(PowerField::Ban, "40")]);
    assert_eq!(
        problem(&high, &d),
        Some((PowerField::Ban, "power.err.above_own"))
    );
    let d = draft(
        Some(("@d:x", "50")),
        &[(PowerField::Kick, "50"), (PowerField::Invite, "10")],
    );
    assert_eq!(problem(&l, &d), None);
}

#[test]
fn levels_are_numbers_in_the_spec_range() {
    let l = levels(100, false);
    let d = draft(None, &[(PowerField::Messages, "lots")]);
    assert_eq!(
        problem(&l, &d),
        Some((PowerField::Messages, "power.err.number"))
    );
    let d = draft(None, &[(PowerField::NotifyRoom, "-9007199254740992")]);
    assert_eq!(
        problem(&l, &d),
        Some((PowerField::NotifyRoom, "power.err.range"))
    );
    let d = draft(None, &[(PowerField::Settings, " -5 ")]);
    assert_eq!(problem(&l, &d), None);
}

#[test]
fn only_what_changed_goes_out() {
    let l = levels(100, false);
    let d = draft(
        Some(("@b:x", "100")),
        &[(PowerField::Kick, "50"), (PowerField::Invite, "50")],
    );
    let change = crate::power::check(&l, &uid("@a:x"), &d).unwrap();
    assert_eq!(
        change,
        PowerChange {
            member: Some((uid("@b:x"), 100)),
            requirements: vec![(PowerField::Invite, 50)],
        }
    );
    // Back to the default level drops the user's entry.
    let back = l.with(&PowerChange {
        member: Some((uid("@b:x"), 0)),
        requirements: vec![],
    });
    assert!(!back.users.contains_key(&uid("@b:x")));
}

#[test]
fn lowering_oneself_or_the_last_admin_asks_first() {
    let own = uid("@a:x");
    let lower = PowerChange {
        member: Some((own.clone(), 50)),
        requirements: vec![],
    };
    assert_eq!(
        crate::power::warning(&levels(100, false), &own, &lower),
        Some(PowerWarning::LastAdmin)
    );
    assert_eq!(
        crate::power::warning(&levels(100, true), &own, &lower),
        Some(PowerWarning::LowerSelf)
    );
    let raise = PowerChange {
        member: Some((uid("@b:x"), 100)),
        requirements: vec![],
    };
    assert_eq!(
        crate::power::warning(&levels(100, false), &own, &raise),
        None
    );
}

fn summary(id: &str) -> RoomSummary {
    RoomSummary {
        id: rid(id),
        name: "r".into(),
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
    }
}

fn core_with(own: i64, editable: bool) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![summary("!r:x")])));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    let open = Command::OpenPowerLevels {
        room: rid("!r:x"),
        member: Some(uid("@b:x")),
    };
    assert_eq!(c.dispatch(open.clone()), Some(open));
    let changes = c.apply(Event::PowerLevelsLoaded {
        room: rid("!r:x"),
        result: Ok(LoadedPowers {
            levels: levels(own, false),
            own: uid("@a:x"),
            editable,
        }),
    });
    assert_eq!(changes, vec![Change::PowerLevels]);
    c
}

fn save(c: &mut Core, d: PowerDraft, confirmed: bool) -> Option<Command> {
    c.dispatch(Command::SavePowerLevels {
        room: rid("!r:x"),
        draft: d,
        confirmed,
    })
}

fn state(c: &Core) -> PowerDialogState {
    c.state().power_levels.as_ref().unwrap().state.clone()
}

#[test]
fn a_save_goes_out_once_and_closes_on_success() {
    let mut c = core_with(100, true);
    let out = save(
        &mut c,
        draft(Some(("@b:x", "50")), &[(PowerField::Invite, "50")]),
        false,
    );
    assert_eq!(
        out,
        Some(Command::SetPowerLevels {
            room: rid("!r:x"),
            change: PowerChange {
                member: None,
                requirements: vec![(PowerField::Invite, 50)],
            },
        })
    );
    assert_eq!(state(&c), PowerDialogState::Saving);
    assert_eq!(
        save(&mut c, draft(None, &[(PowerField::Invite, "50")]), false),
        None
    );
    c.apply(Event::PowerLevelsSaved {
        room: rid("!r:x"),
        error: Some(Message::new("x")),
    });
    assert_eq!(state(&c), PowerDialogState::Failed(Message::new("x")));
    assert!(save(&mut c, draft(None, &[(PowerField::Invite, "50")]), false).is_some());
    c.apply(Event::PowerLevelsSaved {
        room: rid("!r:x"),
        error: None,
    });
    assert!(c.state().power_levels.is_none());
}

#[test]
fn a_warning_waits_for_the_users_confirm() {
    let mut c = core_with(100, true);
    let d = draft(Some(("@a:x", "50")), &[]);
    assert_eq!(save(&mut c, d.clone(), false), None);
    assert_eq!(
        state(&c),
        PowerDialogState::Confirm(PowerWarning::LastAdmin)
    );
    c.dispatch(Command::DismissPowerWarning);
    assert_eq!(state(&c), PowerDialogState::Editing { problem: None });
    assert_eq!(save(&mut c, d.clone(), false), None);
    assert!(matches!(
        save(&mut c, d, true),
        Some(Command::SetPowerLevels { .. })
    ));
}

#[test]
fn a_problem_stays_in_the_dialog() {
    let mut c = core_with(50, true);
    assert_eq!(
        save(&mut c, draft(None, &[(PowerField::Ban, "70")]), false),
        None
    );
    assert!(matches!(
        state(&c),
        PowerDialogState::Editing { problem: Some(p) } if p.field == PowerField::Ban
    ));
}

#[test]
fn a_user_without_power_saves_nothing() {
    let mut c = core_with(0, false);
    assert!(!c.state().power_levels.as_ref().unwrap().editable());
    assert_eq!(
        save(&mut c, draft(None, &[(PowerField::Invite, "0")]), true),
        None
    );
}

#[test]
fn close_closes_the_editor() {
    let mut c = core_with(100, true);
    c.dispatch(Command::ClosePowerLevels);
    assert!(c.state().power_levels.is_none());
}

#[test]
fn the_editor_closes_when_another_room_opens() {
    let mut c = core_with(100, true);
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        summary("!r:x"),
        summary("!other:x"),
    ])));
    assert!(c.state().power_levels.is_some());
    c.dispatch(Command::SelectRoom(rid("!other:x")));
    assert!(c.state().power_levels.is_none());
}
