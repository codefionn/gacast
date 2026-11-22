//! The typing throttle, its idle timing, and the typing line.

use crate::{
    AccountId, Change, Command, Core, Event, Message, RoomId, TYPING_IDLE_MS, TYPING_RENEW_MS,
    Typer, TypingThrottle, UserId, open_room_typing, typing_message,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn typer(id: &str, name: &str) -> Typer {
    Typer {
        user: UserId::new(id).unwrap(),
        name: name.to_owned(),
    }
}

#[test]
fn first_keystroke_sends_true_and_more_keystrokes_send_nothing() {
    let mut t = TypingThrottle::default();
    let r = rid("!r:x");
    assert_eq!(t.input(&r, false, 0), vec![(r.clone(), true)]);
    assert!(t.input(&r, false, 1_000).is_empty());
    assert!(t.input(&r, false, TYPING_RENEW_MS - 1).is_empty());
}

#[test]
fn typing_on_renews_before_the_timeout_runs_out() {
    let mut t = TypingThrottle::default();
    let r = rid("!r:x");
    t.input(&r, false, 0);
    for now in (1_000..TYPING_RENEW_MS).step_by(1_000) {
        assert!(t.input(&r, false, now).is_empty());
    }
    assert_eq!(t.input(&r, false, TYPING_RENEW_MS), vec![(r.clone(), true)]);
    const { assert!(TYPING_RENEW_MS < crate::TYPING_TIMEOUT_MS) };
}

#[test]
fn idle_stops_after_five_seconds_without_input() {
    let mut t = TypingThrottle::default();
    let r = rid("!r:x");
    t.input(&r, false, 0);
    t.input(&r, false, 2_000);
    assert_eq!(t.tick(2_000 + TYPING_IDLE_MS - 1), None);
    assert_eq!(t.tick(2_000 + TYPING_IDLE_MS), Some((r.clone(), false)));
    assert_eq!(t.tick(60_000), None);
    assert!(!t.typing());
    // The next keystroke starts over.
    assert_eq!(t.input(&r, false, 60_000), vec![(r, true)]);
}

#[test]
fn clearing_the_composer_and_send_stop() {
    let mut t = TypingThrottle::default();
    let r = rid("!r:x");
    assert!(t.input(&r, true, 0).is_empty());
    t.input(&r, false, 0);
    assert_eq!(t.input(&r, true, 10), vec![(r.clone(), false)]);
    t.input(&r, false, 20);
    assert_eq!(t.stop(), Some((r, false)));
    assert_eq!(t.stop(), None);
}

#[test]
fn typing_in_another_room_stops_the_first() {
    let mut t = TypingThrottle::default();
    let (a, b) = (rid("!a:x"), rid("!b:x"));
    t.input(&a, false, 0);
    assert_eq!(t.input(&b, false, 10), vec![(a, false), (b.clone(), true)]);
}

#[test]
fn the_line_names_one_two_or_several_and_never_the_user() {
    let me = UserId::new("@me:x").unwrap();
    let (a, b, c) = (
        typer("@a:x", "Alice"),
        typer("@b:x", "Bob"),
        typer("@c:x", "Carol"),
    );
    let mine = typer("@me:x", "Me");
    assert_eq!(typing_message(&[], Some(&me)), None);
    assert_eq!(typing_message(std::slice::from_ref(&mine), Some(&me)), None);
    assert_eq!(
        typing_message(&[a.clone(), mine.clone()], Some(&me)),
        Some(Message::new("composer.typing_one").with("name", "Alice".to_owned()))
    );
    assert_eq!(
        typing_message(&[a.clone(), b.clone()], Some(&me)),
        Some(
            Message::new("composer.typing_two")
                .with("first", "Alice".to_owned())
                .with("second", "Bob".to_owned())
        )
    );
    // Past two, the first two by name and the rest counted.
    let more = |count: usize| {
        Message::new("composer.typing_more")
            .with("first", "Alice".to_owned())
            .with("second", "Bob".to_owned())
            .with("count", count)
    };
    assert_eq!(
        typing_message(&[a.clone(), b.clone(), c.clone()], Some(&me)),
        Some(more(1))
    );
    assert_eq!(
        typing_message(&[a, b, c.clone(), c, mine], Some(&me)),
        Some(more(2))
    );
}

#[test]
fn the_setting_is_on_by_default_and_off_drops_keystrokes() {
    let mut c = Core::new();
    let r = rid("!r:x");
    assert!(c.state().send_typing);
    let cmd = Command::ComposerTyping {
        room: r.clone(),
        empty: false,
    };
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd.clone()));
    assert_eq!(
        c.dispatch(Command::SetSendTyping(false)),
        Some(Command::SetSendTyping(false))
    );
    assert_eq!(c.dispatch(Command::SetSendTyping(false)), None);
    assert_eq!(c.dispatch(cmd), None);
}

#[test]
fn typing_event_of_the_open_room_changes_the_line_without_the_user() {
    let mut c = Core::new();
    let r = rid("!r:x");
    c.dispatch(Command::SelectRoom(r.clone()));
    c.state.active_account = Some(AccountId::new("@me:x").unwrap());
    let ch = c.apply(Event::TypingChanged {
        room: r.clone(),
        typers: vec![typer("@me:x", "Me"), typer("@a:x", "Alice")],
    });
    assert_eq!(ch, vec![Change::Typing]);
    assert_eq!(
        open_room_typing(c.state()),
        Some(Message::new("composer.typing_one").with("name", "Alice".to_owned()))
    );
    // Only the user: nothing to show.
    let ch = c.apply(Event::TypingChanged {
        room: r,
        typers: vec![typer("@me:x", "Me")],
    });
    assert_eq!(ch, vec![Change::Typing]);
    assert_eq!(open_room_typing(c.state()), None);
    // Another room changes no line.
    let ch = c.apply(Event::TypingChanged {
        room: rid("!o:x"),
        typers: vec![typer("@a:x", "Alice")],
    });
    assert!(ch.is_empty());
}
