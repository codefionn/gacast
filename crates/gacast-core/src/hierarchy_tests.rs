//! Browse rooms: opening a space's hierarchy, suggested first across pages, stale pages,
//! browsing into a sub-space and back, and per-row joins.

use std::collections::BTreeMap;

use crate::{Change, ChildLink, Command, Core, Event, Message, RoomId, Selection, SpaceChild};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn child(id: &str, suggested: bool) -> SpaceChild {
    SpaceChild {
        id: rid(id),
        name: Some(id.trim_start_matches('!').into()),
        alias: None,
        topic: None,
        members: 1,
        is_space: false,
        suggested,
        joined: false,
        via: vec!["x".into()],
    }
}

fn browse(c: &mut Core, space: &str) -> Option<Command> {
    c.dispatch(Command::BrowseSpace {
        space: rid(space),
        name: "S".into(),
    })
}

fn page(space: &str, from: Option<&str>, rooms: Vec<SpaceChild>, next: Option<&str>) -> Event {
    Event::HierarchyPage {
        space: rid(space),
        from: from.map(str::to_owned),
        rooms,
        next: next.map(str::to_owned),
        links: BTreeMap::new(),
        error: None,
    }
}

fn failed(space: &str, from: Option<&str>) -> Event {
    Event::HierarchyPage {
        space: rid(space),
        from: from.map(str::to_owned),
        rooms: Vec::new(),
        next: None,
        links: BTreeMap::new(),
        error: Some(Message::new("err.network")),
    }
}

fn ids(c: &Core) -> Vec<String> {
    c.state()
        .hierarchy
        .rooms
        .iter()
        .map(|r| r.id.as_str().to_owned())
        .collect()
}

#[test]
fn browse_asks_for_the_first_page() {
    let mut c = Core::default();
    assert_eq!(
        browse(&mut c, "!s:x"),
        Some(Command::HierarchyPage {
            space: rid("!s:x"),
            from: None
        })
    );
    assert_eq!(c.state().selection, Selection::Browse(rid("!s:x")));
    assert_eq!(c.state().space_context, Some(rid("!s:x")));
    assert!(c.state().hierarchy.pending());
    assert!(!c.state().hierarchy.loaded);
}

#[test]
fn suggested_first_across_pages_and_the_space_itself_left_out() {
    let mut c = Core::default();
    browse(&mut c, "!s:x");
    let ch = c.apply(page(
        "!s:x",
        None,
        vec![
            child("!s:x", false),
            child("!a:x", false),
            child("!b:x", true),
        ],
        Some("t1"),
    ));
    assert_eq!(ch, [Change::Hierarchy]);
    assert_eq!(ids(&c), ["!b:x", "!a:x"]);
    assert!(!c.state().hierarchy.pending());
    assert_eq!(
        c.dispatch(Command::HierarchyMore),
        Some(Command::HierarchyPage {
            space: rid("!s:x"),
            from: Some("t1".into())
        })
    );
    // A page already on its way is not asked for twice.
    assert_eq!(c.dispatch(Command::HierarchyMore), None);
    c.apply(page(
        "!s:x",
        Some("t1"),
        vec![
            child("!c:x", false),
            child("!d:x", true),
            child("!a:x", false),
        ],
        None,
    ));
    assert_eq!(ids(&c), ["!b:x", "!d:x", "!a:x", "!c:x"]);
    assert_eq!(c.state().hierarchy.next, None);
    // The last page is in.
    assert_eq!(c.dispatch(Command::HierarchyMore), None);
}

#[test]
fn stale_pages_are_dropped() {
    let mut c = Core::default();
    browse(&mut c, "!s:x");
    assert!(
        c.apply(page("!other:x", None, vec![child("!a:x", false)], None))
            .is_empty()
    );
    c.apply(page("!s:x", None, vec![child("!a:x", false)], Some("t1")));
    // A second first page, or a page from a token not offered, is not news.
    assert!(
        c.apply(page("!s:x", None, vec![child("!z:x", false)], None))
            .is_empty()
    );
    assert!(
        c.apply(page("!s:x", Some("old"), vec![child("!z:x", false)], None))
            .is_empty()
    );
    assert_eq!(ids(&c), ["!a:x"]);
}

#[test]
fn a_failed_first_page_shows_its_error_and_tries_again() {
    let mut c = Core::default();
    browse(&mut c, "!s:x");
    // Nothing failed yet, so there is nothing to try again.
    assert_eq!(c.dispatch(Command::HierarchyRetry), None);
    c.apply(failed("!s:x", None));
    let h = &c.state().hierarchy;
    assert!(h.loaded && h.rooms.is_empty());
    assert!(h.failed() && !h.pending());
    assert_eq!(
        c.dispatch(Command::HierarchyRetry),
        Some(Command::HierarchyPage {
            space: rid("!s:x"),
            from: None
        })
    );
    let h = &c.state().hierarchy;
    assert!(!h.loaded && h.error.is_none() && h.pending());
    c.apply(page("!s:x", None, vec![child("!a:x", false)], None));
    assert_eq!(ids(&c), ["!a:x"]);
    assert!(!c.state().hierarchy.failed());
}

#[test]
fn a_failed_later_page_keeps_the_rooms_and_the_token() {
    let mut c = Core::default();
    browse(&mut c, "!s:x");
    c.apply(page("!s:x", None, vec![child("!a:x", false)], Some("t1")));
    c.dispatch(Command::HierarchyMore);
    c.apply(failed("!s:x", Some("t1")));
    let h = &c.state().hierarchy;
    assert_eq!(ids(&c), ["!a:x"]);
    assert_eq!(h.next.as_deref(), Some("t1"));
    assert!(h.error.is_some() && !h.failed() && !h.pending());
    assert_eq!(
        c.dispatch(Command::HierarchyMore),
        Some(Command::HierarchyPage {
            space: rid("!s:x"),
            from: Some("t1".into())
        })
    );
    assert!(c.state().hierarchy.error.is_none());
}

#[test]
fn a_stale_answer_leaves_the_newer_request_alone() {
    let mut c = Core::default();
    browse(&mut c, "!a:x");
    // The user moves on to another space before the first page of !a:x is in.
    browse(&mut c, "!b:x");
    assert!(c.apply(failed("!a:x", None)).is_empty());
    let h = &c.state().hierarchy;
    assert!(h.pending(), "the page of !b:x is still on its way");
    assert!(h.error.is_none(), "the error of !a:x does not show on !b:x");
    c.apply(page("!b:x", None, vec![child("!c:x", false)], Some("t1")));
    c.dispatch(Command::HierarchyMore);
    // A second answer to the first page, after More asked for the next one.
    assert!(c.apply(failed("!b:x", None)).is_empty());
    assert!(c.state().hierarchy.pending());
    assert!(c.state().hierarchy.error.is_none());
    c.apply(page("!b:x", Some("t1"), vec![child("!d:x", false)], None));
    assert_eq!(ids(&c), ["!c:x", "!d:x"]);
    assert!(!c.state().hierarchy.pending());
}

#[test]
fn later_pages_take_the_first_pages_links() {
    let mut c = Core::default();
    browse(&mut c, "!s:x");
    let mut links = BTreeMap::new();
    links.insert(
        rid("!late:x"),
        ChildLink {
            suggested: true,
            via: vec!["far.example".into()],
        },
    );
    c.apply(Event::HierarchyPage {
        space: rid("!s:x"),
        from: None,
        rooms: vec![child("!a:x", false)],
        next: Some("t1".into()),
        links,
        error: None,
    });
    c.dispatch(Command::HierarchyMore);
    // The adapter cannot see the links of an unjoined space on a later page.
    c.apply(page(
        "!s:x",
        Some("t1"),
        vec![child("!b:x", false), child("!late:x", false)],
        None,
    ));
    assert_eq!(ids(&c), ["!late:x", "!a:x", "!b:x"]);
    let late = &c.state().hierarchy.rooms[0];
    assert!(late.suggested);
    assert_eq!(late.via, ["far.example"]);
}

#[test]
fn browse_into_a_sub_space_and_back() {
    let mut c = Core::default();
    browse(&mut c, "!s:x");
    let mut sub = child("!sub:x", false);
    sub.is_space = true;
    c.apply(page("!s:x", None, vec![sub], None));
    assert_eq!(
        browse(&mut c, "!sub:x"),
        Some(Command::HierarchyPage {
            space: rid("!sub:x"),
            from: None
        })
    );
    let h = &c.state().hierarchy;
    assert_eq!(h.trail.len(), 2);
    assert!(!h.loaded && h.rooms.is_empty());
    // The space list stays on the top-level space.
    assert_eq!(c.state().selection, Selection::Browse(rid("!s:x")));
    assert_eq!(
        c.dispatch(Command::HierarchyBack),
        Some(Command::HierarchyPage {
            space: rid("!s:x"),
            from: None
        })
    );
    assert_eq!(c.state().hierarchy.trail.len(), 1);
    // A space that is not a listed child starts over.
    browse(&mut c, "!t:x");
    assert_eq!(c.state().hierarchy.trail.len(), 1);
    assert_eq!(c.state().selection, Selection::Browse(rid("!t:x")));
}

#[test]
fn joins_run_per_row() {
    let mut c = Core::default();
    browse(&mut c, "!s:x");
    c.apply(page(
        "!s:x",
        None,
        vec![child("!a:x", false), child("!b:x", false)],
        None,
    ));
    let join = |id: &str| Command::JoinSpaceChild {
        room: rid(id),
        via: vec!["x".into()],
    };
    assert_eq!(c.dispatch(join("!a:x")), Some(join("!a:x")));
    assert_eq!(c.dispatch(join("!a:x")), None);
    // Another row still joins.
    assert_eq!(c.dispatch(join("!b:x")), Some(join("!b:x")));
    assert!(c.state().hierarchy.joining.contains(&rid("!a:x")));
    c.apply(Event::SpaceChildJoined {
        room: rid("!a:x"),
        error: None,
    });
    c.apply(Event::SpaceChildJoined {
        room: rid("!b:x"),
        error: Some(Message::new("err.network")),
    });
    let h = &c.state().hierarchy;
    assert!(h.is_joined(&h.rooms[0]));
    assert!(!h.is_joined(&h.rooms[1]));
    assert!(h.join_errors.contains_key(&rid("!b:x")));
    assert!(h.joining.is_empty());
    // A joined row is not joined again; a failed one may try again.
    assert_eq!(c.dispatch(join("!a:x")), None);
    assert_eq!(c.dispatch(join("!b:x")), Some(join("!b:x")));
    assert!(c.state().hierarchy.join_errors.is_empty());
}
