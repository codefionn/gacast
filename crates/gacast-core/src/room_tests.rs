use crate::room::*;
use crate::{Command, Core, Event, PendingOp, RoomId, UserId};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

fn field(r: &NewRoom, me: Option<&UserId>) -> Option<RoomField> {
    r.problem(me, true).map(|p| p.field)
}

#[test]
fn defaults_follow_the_parent() {
    let r = NewRoom::room("general", None);
    assert_eq!(r.access, Access::Private);
    assert!(r.encrypted && r.federate && r.founders.is_empty());
    assert_eq!(r.topic, None);
    let r = NewRoom::room("general", Some(rid("!s:x")));
    assert_eq!(r.access, Access::SpaceMembers);
    assert!(r.encrypted);
}

#[test]
fn encryption_default_per_access_and_kind() {
    assert!(default_encrypted(RoomKind::Room, Access::Private));
    assert!(default_encrypted(RoomKind::Room, Access::SpaceMembers));
    assert!(default_encrypted(RoomKind::Room, Access::Knock));
    assert!(!default_encrypted(RoomKind::Room, Access::Public));
    for a in [
        Access::Private,
        Access::SpaceMembers,
        Access::Knock,
        Access::Public,
    ] {
        assert!(!default_encrypted(RoomKind::Space, a));
    }
    let r = NewRoom::room("x", None).with_access(Access::Public);
    assert!(!r.encrypted);
    let r = r.with_access(Access::Knock);
    assert!(r.encrypted);
    let s = NewRoom::space("x");
    assert_eq!(s.kind, RoomKind::Space);
    assert!(!s.encrypted);
    assert!(!s.with_access(Access::Private).encrypted);
}

#[test]
fn a_default_room_and_space_are_valid() {
    assert_eq!(NewRoom::room("a", None).problem(None, true), None);
    assert_eq!(NewRoom::space("a").problem(None, true), None);
    assert_eq!(
        NewRoom::room("a", Some(rid("!s:x"))).problem(None, true),
        None
    );
}

#[test]
fn name_is_required() {
    assert_eq!(
        field(&NewRoom::room("  ", None), None),
        Some(RoomField::Name)
    );
    assert_eq!(field(&NewRoom::space(""), None), Some(RoomField::Name));
    let p = NewRoom::room("", None).problem(None, true).unwrap();
    assert_eq!(p.message, "room.err.name");
}

#[test]
fn space_members_needs_a_parent() {
    let r = NewRoom::room("a", None).with_access(Access::SpaceMembers);
    assert_eq!(field(&r, None), Some(RoomField::Access));
}

#[test]
fn public_needs_a_well_formed_address() {
    let mut r = NewRoom::room("a", None).with_access(Access::Public);
    assert_eq!(field(&r, None), Some(RoomField::Alias));
    r.alias = Some("  ".into());
    assert_eq!(
        r.problem(None, true).unwrap().message,
        "room.err.alias_required"
    );
    for bad in ["Has Caps", "a b", "a:b", "#a", "a/b", "ä"] {
        r.alias = Some(bad.into());
        assert_eq!(field(&r, None), Some(RoomField::Alias), "{bad}");
        assert!(
            r.problem(None, true)
                .unwrap()
                .message
                .is("room.err.alias_chars")
        );
    }
    r.alias = Some("a".repeat(MAX_ALIAS + 1));
    assert_eq!(field(&r, None), Some(RoomField::Alias));
    for good in ["rust-lang", "a_b.c=d", "x1"] {
        r.alias = Some(good.into());
        assert_eq!(r.problem(None, true), None, "{good}");
    }
}

#[test]
fn the_address_only_matters_for_public() {
    let mut r = NewRoom::room("a", None);
    r.alias = Some("Not Valid".into());
    assert_eq!(r.problem(None, true), None);
}

#[test]
fn founders_are_not_the_user_and_not_repeated() {
    let me = uid("@me:x");
    let mut r = NewRoom::room("a", None);
    r.founders = vec![uid("@b:x")];
    assert!(r.needs_founders());
    assert_eq!(r.problem(Some(&me), true), None);
    r.founders = vec![uid("@b:x"), me.clone()];
    assert_eq!(field(&r, Some(&me)), Some(RoomField::Founders));
    assert!(
        r.problem(Some(&me), true)
            .unwrap()
            .message
            .is("room.err.founder_is_you")
    );
    r.founders = vec![uid("@b:x"), uid("@c:x"), uid("@b:x")];
    let p = r.problem(Some(&me), true).unwrap();
    assert!(p.message.is("room.err.founder_twice"));
    assert_eq!(p.message.text_arg("user"), Some("@b:x"));
}

#[test]
fn a_space_is_never_encrypted() {
    let mut s = NewRoom::space("a");
    s.encrypted = true;
    assert_eq!(field(&s, None), Some(RoomField::Encryption));
}

#[test]
fn the_first_problem_wins() {
    let mut r = NewRoom::room("", None).with_access(Access::Public);
    r.founders = vec![uid("@me:x")];
    assert_eq!(field(&r, Some(&uid("@me:x"))), Some(RoomField::Name));
    r.name = "n".into();
    assert_eq!(field(&r, Some(&uid("@me:x"))), Some(RoomField::Alias));
}

#[test]
fn dispatch_refuses_an_invalid_room_and_keeps_the_problem() {
    let mut c = Core::new();
    let bad = NewRoom::room(" ", None);
    assert_eq!(c.dispatch(Command::CreateRoom(bad)), None);
    assert!(c.state().pending.is_empty());
    assert_eq!(
        c.state().room_problem.as_ref().unwrap().field,
        RoomField::Name
    );
    let ok = Command::CreateRoom(NewRoom::room("general", None));
    assert_eq!(c.dispatch(ok.clone()), Some(ok.clone()));
    assert!(c.state().room_problem.is_none());
    assert!(c.state().pending.contains(&PendingOp::CreateRoom));
    assert_eq!(c.dispatch(ok), None);
}

#[test]
fn a_new_room_and_a_new_space_are_both_opened() {
    let mut c = Core::new();
    c.dispatch(Command::CreateRoom(NewRoom::room("r", None)));
    assert_eq!(c.state().select_after_create, 1);
    c.dispatch(Command::CreateRoom(NewRoom::space("s")));
    // The pending op is shared, so the second is refused until the first finishes.
    c.apply(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: None,
    });
    c.state.select_after_create = 0;
    c.dispatch(Command::CreateRoom(NewRoom::space("s")));
    assert_eq!(c.state().select_after_create, 1);
    assert!(c.state().pending.contains(&PendingOp::CreateRoom));
}

#[test]
fn the_room_offers_are_asked_again_only_when_signed_in() {
    let mut c = Core::new();
    assert_eq!(c.dispatch(Command::AskRoomOffers), None);
    c.state.active_account = Some(crate::AccountId::new("@a:x").unwrap());
    assert_eq!(
        c.dispatch(Command::AskRoomOffers),
        Some(Command::AskRoomOffers)
    );
}

#[test]
fn ask_to_join_needs_a_server_with_knock() {
    let r = NewRoom::room("a", None).with_access(Access::Knock);
    assert_eq!(r.problem(None, true), None);
    let p = r.problem(None, false).unwrap();
    assert_eq!(p.field, RoomField::Access);
    assert!(p.message.is("room.err.no_knock"));
    // Other access types do not care.
    assert_eq!(NewRoom::room("a", None).problem(None, false), None);
}

#[test]
fn dispatch_refuses_ask_to_join_until_the_server_reports_knock() {
    let mut c = Core::new();
    let cmd = Command::CreateRoom(NewRoom::room("a", None).with_access(Access::Knock));
    assert_eq!(c.dispatch(cmd.clone()), None);
    assert!(!c.state().pending.contains(&PendingOp::CreateRoom));
    c.apply(Event::KnockOffered(true));
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
}

#[test]
fn dispatch_refuses_space_members_when_the_server_has_no_restricted_rooms() {
    let mut c = Core::new();
    let cmd = Command::CreateRoom(
        NewRoom::room("a", Some(rid("!s:x"))).with_access(Access::SpaceMembers),
    );
    // Not asked yet: allowed.
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd.clone()));
    c.apply(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: None,
    });
    c.apply(Event::RestrictedOffered(false));
    assert_eq!(c.dispatch(cmd.clone()), None);
    assert!(!c.state().pending.contains(&PendingOp::CreateRoom));
    let p = c.state().room_problem.clone().unwrap();
    assert_eq!(p.field, RoomField::Access);
    assert!(p.message.is("room.err.no_space_members"));
    // Other access types do not care, and a server that has the rule takes it again.
    let plain = Command::CreateRoom(NewRoom::room("a", None));
    assert_eq!(c.dispatch(plain.clone()), Some(plain));
    c.apply(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: None,
    });
    c.apply(Event::RestrictedOffered(true));
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
}
