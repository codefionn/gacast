//! Which spaces the sidebar shows: pinning, spaces of other servers, and the order command.

use crate::{
    Account, AccountId, Change, Command, Core, Event, ListDiff, Protection, RoomId, Space,
    home_spaces, on_rail, rail_spaces, space_link,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn space(id: &str) -> Space {
    Space {
        id: rid(id),
        name: id.into(),
        avatar: None,
        can_add_children: false,
        can_invite: false,
        topic: None,
        members: 0,
    }
}

/// Alice on `x` in `spaces`.
fn signed_in(spaces: &[&str]) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::SpacesChanged(ListDiff::Reset(
        spaces.iter().map(|s| space(s)).collect(),
    )));
    c
}

fn ids(spaces: &[Space]) -> Vec<&str> {
    spaces.iter().map(|s| s.id.as_str()).collect()
}

#[test]
fn a_space_of_the_own_server_is_under_the_homeserver_until_it_is_pinned() {
    let mut c = signed_in(&["!one:x", "!two:x"]);
    assert!(rail_spaces(c.state()).is_empty());
    assert_eq!(ids(&home_spaces(c.state())), ["!one:x", "!two:x"]);

    let pin = c.dispatch(Command::SetSpacePinned {
        space: rid("!two:x"),
        pinned: true,
        all: vec![],
    });
    // The app saves what core filled in.
    assert_eq!(
        pin,
        Some(Command::SetSpacePinned {
            space: rid("!two:x"),
            pinned: true,
            all: vec![rid("!two:x")],
        })
    );
    assert_eq!(ids(&rail_spaces(c.state())), ["!two:x"]);
    // Pinned, it stays in the homeserver's list too.
    assert_eq!(ids(&home_spaces(c.state())), ["!one:x", "!two:x"]);

    let unpin = c.dispatch(Command::SetSpacePinned {
        space: rid("!two:x"),
        pinned: false,
        all: vec![rid("!stale:x")],
    });
    assert_eq!(
        unpin,
        Some(Command::SetSpacePinned {
            space: rid("!two:x"),
            pinned: false,
            all: vec![],
        })
    );
    assert!(rail_spaces(c.state()).is_empty());
}

#[test]
fn pinning_changes_nothing_twice_and_takes_no_unknown_space() {
    let mut c = signed_in(&["!one:x"]);
    let pin = |space: &str, pinned| Command::SetSpacePinned {
        space: rid(space),
        pinned,
        all: vec![],
    };
    assert_eq!(c.dispatch(pin("!gone:x", true)), None);
    assert_eq!(c.dispatch(pin("!one:x", false)), None);
    assert!(c.dispatch(pin("!one:x", true)).is_some());
    assert_eq!(c.dispatch(pin("!one:x", true)), None);
}

#[test]
fn a_space_of_another_server_is_always_in_the_sidebar() {
    let c = signed_in(&["!home:x", "!far:y", "!v12"]);
    assert!(on_rail(c.state(), &rid("!far:y")));
    assert_eq!(ids(&rail_spaces(c.state())), ["!far:y"]);
    // An id that names no server counts as the account's own.
    assert_eq!(ids(&home_spaces(c.state())), ["!home:x", "!v12"]);
}

#[test]
fn the_saved_pins_arrive_as_an_event() {
    let mut c = signed_in(&["!one:x"]);
    assert_eq!(
        c.apply(Event::PinnedSpaces(vec![rid("!one:x")])),
        [Change::PinnedSpaces]
    );
    assert_eq!(c.apply(Event::PinnedSpaces(vec![rid("!one:x")])), []);
    assert_eq!(ids(&rail_spaces(c.state())), ["!one:x"]);
}

#[test]
fn a_pin_set_before_the_saved_pins_arrive_stays() {
    // The load reads the account's database and can come seconds after sign-in (Conduit,
    // CI 2026-12-09: a space pinned right after it was made left the sidebar again).
    let mut c = signed_in(&["!new:x", "!old:x", "!other:x"]);
    c.dispatch(Command::SetSpacePinned {
        space: rid("!new:x"),
        pinned: true,
        all: vec![],
    });
    assert!(c.take_forwards().is_empty());
    assert_eq!(
        c.apply(Event::PinnedSpaces(vec![rid("!old:x")])),
        [Change::PinnedSpaces]
    );
    assert_eq!(ids(&rail_spaces(c.state())), ["!new:x", "!old:x"]);
    // The app saved only the new pin, so it saves the whole set again.
    assert_eq!(
        c.take_forwards(),
        [Command::SetSpacePinned {
            space: rid("!new:x"),
            pinned: true,
            all: vec![rid("!new:x"), rid("!old:x")],
        }]
    );

    // Once loaded, a later load is the saved set as it is.
    assert_eq!(
        c.apply(Event::PinnedSpaces(vec![rid("!other:x")])),
        [Change::PinnedSpaces]
    );
    assert_eq!(ids(&rail_spaces(c.state())), ["!other:x"]);
    assert!(c.take_forwards().is_empty());
}

#[test]
fn an_unpin_before_the_saved_pins_arrive_stays() {
    let mut c = signed_in(&["!one:x"]);
    let pin = |pinned| Command::SetSpacePinned {
        space: rid("!one:x"),
        pinned,
        all: vec![],
    };
    c.dispatch(pin(true));
    c.dispatch(pin(false));
    c.apply(Event::PinnedSpaces(vec![rid("!one:x")]));
    assert!(rail_spaces(c.state()).is_empty());
    assert_eq!(
        c.take_forwards(),
        [Command::SetSpacePinned {
            space: rid("!one:x"),
            pinned: false,
            all: vec![],
        }]
    );
}

#[test]
fn moving_a_space_sends_the_whole_new_order_and_waits_for_sync() {
    let mut c = signed_in(&["!a:x", "!b:x", "!c:x"]);
    let mv = |space: &str, target: &str| Command::MoveSpace {
        space: rid(space),
        target: rid(target),
        order: vec![],
    };
    let order = |cmd: Option<Command>| match cmd {
        Some(Command::MoveSpace { order, .. }) => order,
        other => panic!("not a move: {other:?}"),
    };
    // Down: behind the target. Up: in front of it.
    assert_eq!(
        order(c.dispatch(mv("!a:x", "!c:x"))),
        [rid("!b:x"), rid("!c:x"), rid("!a:x")]
    );
    assert_eq!(
        order(c.dispatch(mv("!c:x", "!a:x"))),
        [rid("!c:x"), rid("!a:x"), rid("!b:x")]
    );
    // The list itself moves when the adapter reports the order back.
    assert_eq!(ids(&c.state().spaces), ["!a:x", "!b:x", "!c:x"]);
    assert_eq!(c.dispatch(mv("!a:x", "!a:x")), None);
    assert_eq!(c.dispatch(mv("!a:x", "!gone:x")), None);
}

/// The link names the space and a server to reach it through. A room version 12 id names no
/// server, so the account's stands in.
#[test]
fn a_space_link_goes_through_a_server_that_knows_the_space() {
    let c = signed_in(&["!s:far.example:8448"]);
    assert_eq!(
        space_link(&c.state, &rid("!s:far.example:8448")),
        "https://matrix.to/#/!s%3Afar.example%3A8448?via=far.example%3A8448"
    );
    assert_eq!(
        space_link(&c.state, &rid("!AbC_d-12")),
        "https://matrix.to/#/!AbC_d-12?via=x"
    );
}

#[test]
fn a_space_the_directory_does_not_list_is_no_main_space_even_if_it_is_the_only_one() {
    // The user's own space, alone on the server: it stays a row under the homeserver.
    let c = signed_in(&["!mine:x", "!far:y"]);
    assert!(crate::main_space(c.state()).is_none());
    assert_eq!(ids(&home_spaces(c.state())), ["!mine:x"]);

    // The directory names a space the user has not joined: still none.
    let mut c = signed_in(&["!mine:x"]);
    c.apply(Event::ServerSpace(Some(rid("!lobby:x"))));
    assert!(crate::main_space(c.state()).is_none());
}

#[test]
fn the_directory_space_is_the_main_space_beside_other_spaces_of_the_server() {
    let mut c = signed_in(&["!mine:x", "!main:x", "!v12"]);
    assert_eq!(
        c.apply(Event::ServerSpace(Some(rid("!main:x")))),
        [Change::ServerSpace]
    );
    assert_eq!(c.apply(Event::ServerSpace(Some(rid("!main:x")))), []);
    assert_eq!(
        crate::main_space(c.state()).map(|s| s.id.as_str()),
        Some("!main:x")
    );
    assert_eq!(ids(&home_spaces(c.state())), ["!mine:x", "!v12"]);

    // The directory stops listing it, or lists a second space.
    c.apply(Event::ServerSpace(None));
    assert!(crate::main_space(c.state()).is_none());
    assert_eq!(ids(&home_spaces(c.state())), ["!mine:x", "!main:x", "!v12"]);
}

#[test]
fn a_directory_space_made_on_another_server_counts_as_the_homeservers() {
    let mut c = signed_in(&["!hq:elsewhere"]);
    assert_eq!(ids(&rail_spaces(c.state())), ["!hq:elsewhere"]);
    c.apply(Event::ServerSpace(Some(rid("!hq:elsewhere"))));
    assert!(rail_spaces(c.state()).is_empty());
    assert_eq!(
        crate::main_space(c.state()).map(|s| s.id.as_str()),
        Some("!hq:elsewhere")
    );
}

#[test]
fn the_directory_space_is_the_main_space_until_pinned() {
    let mut c = signed_in(&["!main:x", "!far:y"]);
    c.apply(Event::ServerSpace(Some(rid("!main:x"))));
    assert_eq!(
        crate::main_space(c.state()).map(|s| s.id.as_str()),
        Some("!main:x")
    );
    // The homeserver's entry stands for it: it is no row under it and no entry beside it.
    assert!(home_spaces(c.state()).is_empty());
    assert_eq!(ids(&rail_spaces(c.state())), ["!far:y"]);

    // Pinned, it is a server of its own again.
    c.dispatch(Command::SetSpacePinned {
        space: rid("!main:x"),
        pinned: true,
        all: vec![],
    });
    assert!(crate::main_space(c.state()).is_none());
    assert_eq!(ids(&home_spaces(c.state())), ["!main:x"]);
    assert_eq!(ids(&rail_spaces(c.state())), ["!main:x", "!far:y"]);
}
