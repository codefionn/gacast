//! The search in a room: its panel, the server pages, the local search of an encrypted room,
//! stale answers and the jump to a hit.

use crate::{
    Account, AccountId, Change, Command, Core, Event, EventId, ListDiff, Membership, Message,
    MessageTrust, PendingOp, Protection, RoomId, RoomSummary, SearchHit, SendState, SidePanel,
    TimelineBody, TimelineId, TimelineItem, UserId, search_excerpt,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn eid(s: &str) -> EventId {
    EventId::new(s).unwrap()
}

fn item(id: &str) -> TimelineItem {
    TimelineItem {
        id: TimelineId::new(id),
        send_state: SendState::Sent,
        own: false,
        trust: MessageTrust::NotEncrypted,
        event_id: Some(eid(&format!("${id}:x"))),
        sender: UserId::new("@b:x").unwrap(),
        sender_name: None,
        can_edit: false,
        read_by: Vec::new(),
        mentions: Box::default(),
        mentioned: Box::default(),
        mentions_me: false,
        thread: None,
        body: TimelineBody::Text(id.into()),
        timestamp_ms: 1,
        reactions: Vec::new(),
        reply_to: None,
        edited: false,
        sender_avatar: None,
    }
}

fn hit(id: &str) -> SearchHit {
    SearchHit {
        event_id: eid(id),
        sender: UserId::new("@b:x").unwrap(),
        sender_name: Some("Bob".into()),
        timestamp_ms: 5,
        body: "the needle".into(),
        thread_root: None,
    }
}

/// Signed in with `!plain:x` (unencrypted) and `!secret:x` (encrypted), and `room` open.
fn open(room: &str) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    let summary = |id: &str, encrypted: bool| RoomSummary {
        id: rid(id),
        name: id.into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted,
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
        summary("!plain:x", false),
        summary("!secret:x", true),
    ])));
    c.dispatch(Command::SelectRoom(rid(room)));
    c.apply(Event::TimelineChanged {
        room: rid(room),
        diff: ListDiff::Reset(vec![item("loaded")]),
    });
    c
}

fn search(room: &str, term: &str) -> Command {
    Command::SearchRoom {
        room: rid(room),
        term: term.into(),
        from: None,
    }
}

fn answer(term: &str, from: Option<&str>, hits: Vec<SearchHit>, next: Option<&str>) -> Event {
    Event::RoomSearchResults {
        room: rid("!plain:x"),
        term: term.into(),
        from: from.map(str::to_owned),
        local: false,
        hits,
        next_batch: next.map(str::to_owned),
    }
}

#[test]
fn the_search_panel_opens_for_the_open_room_only() {
    let mut c = open("!plain:x");
    assert_eq!(
        c.dispatch(Command::OpenRoomSearch {
            room: rid("!secret:x")
        }),
        None
    );
    assert_eq!(c.state().side_panel, None);
    assert_eq!(
        c.dispatch(Command::OpenRoomSearch {
            room: rid("!plain:x")
        }),
        None
    );
    assert_eq!(c.state().side_panel, Some(SidePanel::Search));
    let s = c.state().room_search.clone().unwrap();
    assert!(!s.local && s.term.is_empty() && !s.loaded);
    c.dispatch(Command::CloseSidePanel);
    assert_eq!(c.state().side_panel, None);
}

#[test]
fn an_encrypted_room_searches_locally_and_says_so() {
    let mut c = open("!secret:x");
    c.dispatch(Command::OpenRoomSearch {
        room: rid("!secret:x"),
    });
    assert!(c.state().room_search.as_ref().unwrap().local);
}

#[test]
fn server_pages_append_and_stale_answers_are_dropped() {
    let mut c = open("!plain:x");
    c.dispatch(Command::OpenRoomSearch {
        room: rid("!plain:x"),
    });
    assert_eq!(
        c.dispatch(search("!plain:x", "  needle ")),
        Some(search("!plain:x", "needle"))
    );
    assert!(c.state().pending.contains(&PendingOp::SearchRoom));
    // No second page while none is known.
    assert_eq!(
        c.dispatch(Command::SearchRoomMore {
            room: rid("!plain:x")
        }),
        None
    );
    // The answer to an older search is not this one.
    assert!(
        c.apply(answer("need", None, vec![hit("$old")], None))
            .is_empty()
    );
    assert_eq!(
        c.apply(answer("needle", None, vec![hit("$1")], Some("p2"))),
        [Change::RoomSearch]
    );
    c.apply(Event::OpFinished {
        op: PendingOp::SearchRoom,
        error: None,
    });
    let more = c.dispatch(Command::SearchRoomMore {
        room: rid("!plain:x"),
    });
    assert_eq!(
        more,
        Some(Command::SearchRoom {
            room: rid("!plain:x"),
            term: "needle".into(),
            from: Some("p2".into()),
        })
    );
    // A page already on its way is not asked for twice.
    assert_eq!(
        c.dispatch(Command::SearchRoomMore {
            room: rid("!plain:x")
        }),
        None
    );
    // The second page adds to the first; a hit the server repeats counts once.
    c.apply(answer(
        "needle",
        Some("p2"),
        vec![hit("$1"), hit("$2")],
        None,
    ));
    // The same page again changes nothing.
    assert!(
        c.apply(answer("needle", Some("p2"), vec![hit("$3")], None))
            .is_empty()
    );
    let s = c.state().room_search.clone().unwrap();
    let ids: Vec<&str> = s.hits.iter().map(|h| h.event_id.as_str()).collect();
    assert_eq!(ids, ["$1", "$2"]);
    assert_eq!(s.next_batch, None);

    // A new search starts over.
    c.apply(Event::OpFinished {
        op: PendingOp::SearchRoom,
        error: None,
    });
    c.dispatch(search("!plain:x", "other"));
    let s = c.state().room_search.clone().unwrap();
    assert!(s.hits.is_empty() && !s.loaded && s.term == "other");
    // An empty term sends nothing.
    assert_eq!(c.dispatch(search("!plain:x", "  ")), None);
    assert!(!c.state().pending.contains(&PendingOp::SearchRoom));
}

#[test]
fn a_failed_page_keeps_its_token_so_more_tries_again() {
    let mut c = open("!plain:x");
    c.dispatch(Command::OpenRoomSearch {
        room: rid("!plain:x"),
    });
    c.dispatch(search("!plain:x", "needle"));
    c.apply(answer("needle", None, vec![hit("$1")], Some("p2")));
    c.apply(Event::OpFinished {
        op: PendingOp::SearchRoom,
        error: None,
    });
    let more = Command::SearchRoomMore {
        room: rid("!plain:x"),
    };
    let page = Some(Command::SearchRoom {
        room: rid("!plain:x"),
        term: "needle".into(),
        from: Some("p2".into()),
    });
    assert_eq!(c.dispatch(more.clone()), page);
    // The page fails: the adapter sends no hits for it, only the error.
    let changes = c.apply(Event::OpFinished {
        op: PendingOp::SearchRoom,
        error: Some(Message::new("err.rate_limited")),
    });
    assert!(changes.contains(&Change::Error), "{changes:?}");
    let s = c.state().room_search.clone().unwrap();
    assert_eq!(s.next_batch.as_deref(), Some("p2"), "More stays");
    assert!(s.loaded);
    assert_eq!(s.hits.len(), 1, "the first page stays");
    assert_eq!(
        c.state().error_of(PendingOp::SearchRoom),
        Some(&Message::new("err.rate_limited"))
    );
    // More asks for the same page again and clears the error.
    assert_eq!(c.dispatch(more), page);
    assert_eq!(c.state().error_of(PendingOp::SearchRoom), None);
}

#[test]
fn an_answer_does_not_turn_an_encrypted_search_into_a_server_one() {
    let mut c = open("!secret:x");
    c.dispatch(Command::OpenRoomSearch {
        room: rid("!secret:x"),
    });
    c.dispatch(search("!secret:x", "needle"));
    c.apply(Event::RoomSearchResults {
        room: rid("!secret:x"),
        term: "needle".into(),
        from: None,
        local: false,
        hits: Vec::new(),
        next_batch: None,
    });
    assert!(c.state().room_search.as_ref().unwrap().local);
}

#[test]
fn another_room_drops_the_search_and_its_panel() {
    let mut c = open("!plain:x");
    c.dispatch(Command::OpenRoomSearch {
        room: rid("!plain:x"),
    });
    c.dispatch(search("!plain:x", "needle"));
    c.dispatch(Command::SelectRoom(rid("!secret:x")));
    assert_eq!(c.state().side_panel, None);
    assert_eq!(c.state().room_search, None);
    assert!(!c.state().pending.contains(&PendingOp::SearchRoom));
    // A late answer for the old room changes nothing.
    assert!(
        c.apply(answer("needle", None, vec![hit("$1")], None))
            .is_empty()
    );
}

#[test]
fn a_jump_to_a_loaded_message_needs_no_adapter() {
    let mut c = open("!plain:x");
    let jump = |event: &str| Command::JumpToEvent {
        room: rid("!plain:x"),
        event: eid(event),
    };
    assert_eq!(c.dispatch(jump("$loaded:x")), None);
    assert!(c.state().jump.is_none());
    assert_eq!(c.dispatch(jump("$older:x")), Some(jump("$older:x")));
    assert!(c.state().jump.is_some());
    // Only in the open room.
    assert_eq!(
        c.dispatch(Command::JumpToEvent {
            room: rid("!secret:x"),
            event: eid("$older:x"),
        }),
        None
    );
}

fn marked(runs: &[(String, bool)]) -> Vec<&str> {
    runs.iter()
        .filter(|(_, m)| *m)
        .map(|(t, _)| t.as_str())
        .collect()
}

#[test]
fn the_excerpt_marks_each_word_of_the_term_ignoring_case() {
    let runs = search_excerpt("Find the Needle in the\nhaystack, needle!", "needle hay");
    assert_eq!(marked(&runs), ["Needle", "hay", "needle"]);
    let all: String = runs.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(all, "Find the Needle in the haystack, needle!");
}

#[test]
fn a_long_message_is_cut_around_the_first_match() {
    let text = format!("{} needle {}", "a".repeat(400), "b".repeat(400));
    let runs = search_excerpt(&text, "needle");
    assert_eq!(marked(&runs), ["needle"]);
    let all: String = runs.iter().map(|(t, _)| t.as_str()).collect();
    assert!(all.starts_with('\u{2026}') && all.ends_with('\u{2026}'));
    assert!(all.chars().count() <= crate::SEARCH_EXCERPT_CHARS + 2);
}

#[test]
fn a_message_that_fits_shows_whole_even_with_a_late_match() {
    let text = format!("Yes, {}sync works.", "pulled it an hour ago. ".repeat(3));
    assert!(text.chars().count() <= crate::SEARCH_EXCERPT_CHARS);
    let all: String = search_excerpt(&text, "sync")
        .iter()
        .map(|(t, _)| t.as_str())
        .collect();
    assert_eq!(all, text);
}

#[test]
fn text_without_a_match_shows_unmarked() {
    let runs = search_excerpt("running fast", "run ran");
    assert_eq!(marked(&runs), ["run"]);
    let runs = search_excerpt("walked", "walk!");
    assert!(marked(&runs).is_empty());
    assert_eq!(runs, [("walked".to_owned(), false)]);
}

#[test]
fn a_thread_reply_hit_jumps_to_its_root() {
    let plain = hit("$plain");
    assert_eq!(plain.jump_target(), &eid("$plain"));
    let reply = SearchHit {
        thread_root: Some(eid("$root")),
        ..hit("$reply")
    };
    assert_eq!(reply.jump_target(), &eid("$root"));
}
