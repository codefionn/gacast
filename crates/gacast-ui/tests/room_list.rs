//! The room list: the line under a room's name that says what was said last, the time beside
//! the name, and the filter above the rows.

mod common;

use common::{click, flatten, mentions, serial, settle, start, type_into};
use gacast_core::{Attachment, Event, ListDiff, Message, RoomSummary, TimelineBody};
use gacast_ui::{Ui, fixtures, names};
use schnellui::UiKey;
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

const MINUTE: u64 = 60_000;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// The rooms of Rust Lang, in the order of the list.
const RUST_ROOMS: [&str; 3] = ["general", "help", "async-wg"];

/// The value a screen reader gets for the row `name`.
fn row_value(sim: &Simulator, name: &str) -> Option<String> {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no row {name:?}"))
        .value
        .clone()
}

/// The rows of the list that are rooms of Rust Lang.
fn rows(sim: &Simulator) -> Vec<String> {
    // The main pane lists the same rooms while none is open: only the list column counts.
    let tree = sim.tree();
    let list = flatten(&tree)
        .into_iter()
        .find(|n| n.role.contains("scroll") && n.name.as_deref() == Some("Rooms"))
        .expect("the room list");
    let mut names = Vec::new();
    let mut todo = vec![list];
    while let Some(node) = todo.pop() {
        if node.role == "button"
            && let Some(name) = &node.name
            && RUST_ROOMS.contains(&name.as_str())
        {
            names.push(name.clone());
        }
        todo.extend(node.children.iter().rev());
    }
    names
}

fn field_value(sim: &Simulator, name: &str) -> String {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "text_input" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no field {name:?}"))
        .value
        .clone()
        .unwrap_or_default()
}

fn file(name: &str) -> Box<Attachment> {
    Box::new(Attachment {
        name: name.to_owned(),
        caption: None,
        mime: None,
        size: None,
        width: None,
        height: None,
        media: None,
        spoiler: false,
    })
}

/// A room whose last message is `body`, from Bob.
fn room_with(is_dm: bool, body: TimelineBody) -> RoomSummary {
    RoomSummary {
        preview: fixtures::said("bob", "Bob", body, 1),
        ..fixtures::room("r", "Room", is_dm, 0, &[])
    }
}

fn line(ui: &Ui, room: &RoomSummary) -> String {
    ui.preview_line(room).expect("a preview line")
}

#[test]
fn the_preview_names_the_sender_and_puts_a_word_for_what_is_not_text() {
    let _guard = serial();
    let (ui, _sim, _) = start(fixtures::signed_in_with_spaces());
    let text = |t: &str| TimelineBody::Text(t.to_owned());

    assert_eq!(
        line(&ui, &room_with(false, text("See you there"))),
        "Bob: See you there"
    );
    // A message of several lines is one line in the list.
    assert_eq!(
        line(&ui, &room_with(false, text("First line\n\n  second line"))),
        "Bob: First line second line"
    );
    assert_eq!(
        line(&ui, &room_with(false, TimelineBody::Encrypted)),
        "Bob: Encrypted message"
    );
    assert_eq!(
        line(
            &ui,
            &room_with(false, TimelineBody::File(file("notes.pdf")))
        ),
        "Bob: File: notes.pdf"
    );
    assert_eq!(
        line(&ui, &room_with(false, TimelineBody::Image(file("cat.png")))),
        "Bob: Picture"
    );
    assert_eq!(
        line(
            &ui,
            &room_with(
                false,
                TimelineBody::Other(Message::new("timeline.kind.deleted"))
            )
        ),
        "Bob: Message deleted"
    );
    // A sender without a display name goes by the address.
    let mut nameless = room_with(false, text("hi"));
    nameless.preview.as_mut().expect("preview").sender_name = None;
    assert_eq!(line(&ui, &nameless), "@bob:synapse.test: hi");
    // No message read yet: no line.
    assert_eq!(
        ui.preview_line(&fixtures::room("r", "Room", false, 0, &[])),
        None
    );
}

#[test]
fn a_direct_message_names_only_the_user_and_own_messages_say_you() {
    let _guard = serial();
    let (ui, _sim, _) = start(fixtures::signed_in_with_spaces());
    let text = || TimelineBody::Text("On my way".to_owned());

    // The row already carries the name of the other person.
    assert_eq!(line(&ui, &room_with(true, text())), "On my way");
    let own = |is_dm: bool| RoomSummary {
        preview: fixtures::said("alice", "Alice", text(), 1),
        ..fixtures::room("r", "Room", is_dm, 0, &[])
    };
    assert_eq!(line(&ui, &own(true)), "You: On my way");
    assert_eq!(line(&ui, &own(false)), "You: On my way");

    ui.set_language(gacast_ui::Language::De, None);
    assert_eq!(line(&ui, &own(true)), "Du: On my way");
}

#[test]
fn the_time_is_a_clock_today_a_weekday_this_week_and_a_date_before() {
    let _guard = serial();
    let (ui, _sim, _) = start(fixtures::signed_in_with_spaces());
    // Thursday 28 May 2026, noon.
    let now = fixtures::NOW_MS;
    ui.set_clock(move || now);

    assert_eq!(ui.preview_time(now - 2 * HOUR - 48 * MINUTE), "09:12");
    // Midnight of the same day is still today.
    assert_eq!(ui.preview_time(now - 12 * HOUR), "00:00");
    // A minute earlier it was Wednesday.
    assert_eq!(ui.preview_time(now - 12 * HOUR - MINUTE), "Wed");
    assert_eq!(ui.preview_time(now - 3 * DAY), "Mon");
    assert_eq!(ui.preview_time(now - 6 * DAY), "Fri");
    // A week back the weekday would be today's, so the date takes over.
    assert_eq!(ui.preview_time(now - 7 * DAY), "21 May");
    assert_eq!(ui.preview_time(now - 40 * DAY), "18 Apr");

    ui.set_language(gacast_ui::Language::De, None);
    assert_eq!(ui.preview_time(now - 3 * DAY), "Mo");
    assert_eq!(ui.preview_time(now - 7 * DAY), "21. Mai");
}

#[test]
fn times_and_days_follow_the_time_zone() {
    let _guard = serial();
    let (ui, _sim, _) = start(fixtures::signed_in_with_spaces());
    // Thursday 28 May 2026, noon UTC.
    let now = fixtures::NOW_MS;
    ui.set_clock(move || now);

    // Two hours ahead of UTC it is 14:00 there.
    ui.set_zone(|_| (2 * HOUR) as i64);
    assert_eq!(ui.clock(now), "14:00");
    assert!(ui.date_time(now).contains("14:00"), "{}", ui.date_time(now));
    // 23:59 UTC on Wednesday is already Thursday there.
    let late_wednesday = now - 12 * HOUR - MINUTE;
    assert_eq!(ui.preview_time(late_wednesday), "01:59");
    assert!(ui.same_day(late_wednesday, now));
    assert!(ui.day_line(late_wednesday).starts_with("Thursday"));
    assert_eq!(ui.preview_time(now - 14 * HOUR - MINUTE), "Wed");

    // Five hours behind UTC, 04:00 UTC on Thursday is still Wednesday night.
    ui.set_zone(|_| -((5 * HOUR) as i64));
    let early_thursday = now - 8 * HOUR;
    assert_eq!(ui.clock(early_thursday), "23:00");
    assert_eq!(ui.preview_time(early_thursday), "Wed");
    assert!(!ui.same_day(early_thursday, now));
}

#[test]
fn rows_carry_the_preview_and_the_time_and_a_room_without_one_stays_short() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    let at = |minutes: u64| ui.preview_time(fixtures::NOW_MS - minutes * MINUTE);

    assert_eq!(
        row_value(&sim, "help"),
        Some(format!(
            "4 unread, Carol: Pushed the fix. Tagging the release after lunch., {}",
            at(168)
        ))
    );
    assert_eq!(
        row_value(&sim, "general"),
        Some(format!("Bob: Welcome to the room., {}", at(3 * 24 * 60)))
    );

    // A two-line row is taller than a row with the name alone.
    let height = |sim: &Simulator, name: &str| {
        let id = sim.find(Role::Button, Some(name)).expect("row");
        sim.app().scene().layout(id).expect("laid out").rect.height
    };
    let with_preview = height(&sim, "help");
    click(&ui, &mut sim, Role::Button, "Book Club");
    assert_eq!(row_value(&sim, "this-months-book"), None);
    assert!(height(&sim, "this-months-book") < with_preview);

    // A new message replaces the line.
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    let (index, mut room) = ui.with_state(|s| {
        let i = s
            .rooms
            .iter()
            .position(|r| r.id == fixtures::room_id("general"))
            .expect("general room");
        (i, s.rooms[i].clone())
    });
    room.preview = fixtures::preview("alice", "Alice", "Thanks, all.", 0);
    ui.apply_event(Event::RoomsChanged(ListDiff::Set { index, value: room }));
    settle(&ui, &mut sim);
    assert_eq!(
        row_value(&sim, "general"),
        Some(format!("You: Thanks, all., {}", at(0)))
    );
}

#[test]
fn the_filter_narrows_the_rows_and_clears() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    assert_eq!(rows(&sim), RUST_ROOMS);
    assert!(
        sim.find(Role::Button, Some(names::rooms::CLEAR_FILTER))
            .is_err()
    );
    let sent = sink.commands().len();

    // Any case, anywhere in the name.
    type_into(&ui, &mut sim, names::rooms::FILTER, "E");
    assert_eq!(rows(&sim), ["general", "help"]);
    type_into(&ui, &mut sim, names::rooms::FILTER, "SYNC");
    assert_eq!(rows(&sim), ["async-wg"]);
    assert!(!mentions(&sim, names::rooms::NO_MATCH));

    type_into(&ui, &mut sim, names::rooms::FILTER, "pottery");
    assert!(rows(&sim).is_empty());
    assert!(mentions(&sim, names::rooms::NO_MATCH));

    // The X empties the field and brings every room back.
    click(&ui, &mut sim, Role::Button, names::rooms::CLEAR_FILTER);
    assert_eq!(rows(&sim), RUST_ROOMS);
    assert_eq!(field_value(&sim, names::rooms::FILTER), "");
    assert!(!mentions(&sim, names::rooms::NO_MATCH));
    assert!(
        sim.find(Role::Button, Some(names::rooms::CLEAR_FILTER))
            .is_err()
    );

    // Escape does the same.
    type_into(&ui, &mut sim, names::rooms::FILTER, "help");
    assert_eq!(rows(&sim), ["help"]);
    sim.key(UiKey::Escape);
    settle(&ui, &mut sim);
    assert_eq!(rows(&sim), RUST_ROOMS);
    assert_eq!(field_value(&sim, names::rooms::FILTER), "");

    // The filter is the window's own business: core was not asked.
    assert_eq!(sink.commands().len(), sent);
}

#[test]
fn the_filter_starts_empty_in_another_list_and_holds_while_the_rooms_change() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    type_into(&ui, &mut sim, names::rooms::FILTER, "help");
    assert_eq!(rows(&sim), ["help"]);

    // A room of the same list changes: the filter stays, and still applies.
    let (index, mut room) = ui.with_state(|s| {
        let i = s
            .rooms
            .iter()
            .position(|r| r.id == fixtures::room_id("general"))
            .expect("general room");
        (i, s.rooms[i].clone())
    });
    room.name = "helpdesk".to_owned();
    ui.apply_event(Event::RoomsChanged(ListDiff::Set { index, value: room }));
    settle(&ui, &mut sim);
    assert_eq!(field_value(&sim, names::rooms::FILTER), "help");
    assert!(sim.find(Role::Button, Some("helpdesk")).is_ok());
    assert!(sim.find(Role::Button, Some("async-wg")).is_err());

    // Another list starts without a filter.
    click(&ui, &mut sim, Role::Button, "Book Club");
    assert_eq!(field_value(&sim, names::rooms::FILTER), "");
    assert!(sim.find(Role::Button, Some("this-months-book")).is_ok());
    assert_eq!(ui.room_filter(), "");

    // And so does the first list when the user comes back.
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    assert_eq!(field_value(&sim, names::rooms::FILTER), "");
    assert!(sim.find(Role::Button, Some("async-wg")).is_ok());
}

/// Invites come before the chats, so one that waits for an answer is not at the far end of
/// the list. Each has a labelled Accept and Decline.
#[test]
fn invites_sit_above_the_chats_with_labelled_answers() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_invites());
    let tree = sim.tree();
    let flat = flatten(&tree);
    let invite = flat
        .iter()
        .position(|n| n.role == "button" && n.name.as_deref() == Some(names::invites::ACCEPT))
        .expect("an invite");
    let chat = flat
        .iter()
        .position(|n| n.role == "button" && n.name.as_deref() == Some("Bob"))
        .expect("a chat row");
    assert!(invite < chat, "the invites come first");
    for name in [names::invites::ACCEPT, names::invites::DECLINE] {
        let buttons = flat
            .iter()
            .filter(|n| n.role == "button" && n.name.as_deref() == Some(name))
            .count();
        assert_eq!(buttons, 2, "{name}");
    }
}

/// How often the views asked for the picture `mxc`.
fn avatar_loads(sink: &gacast_ui::RecordingSink, mxc: &str) -> usize {
    sink.commands()
        .iter()
        .filter(|c| matches!(c, gacast_core::Command::LoadAvatar { mxc: m } if m == mxc))
        .count()
}

#[test]
fn a_room_with_a_picture_asks_for_it_once_and_shows_it_in_its_row() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    let face = "mxc://synapse.test/general-face";
    let (index, mut room) = ui.with_state(|s| {
        let i = s
            .rooms
            .iter()
            .position(|r| r.id == fixtures::room_id("general"))
            .expect("general room");
        (i, s.rooms[i].clone())
    });
    room.avatar = Some(face.to_owned());
    ui.apply_event(Event::RoomsChanged(ListDiff::Set { index, value: room }));
    settle(&ui, &mut sim);
    assert_eq!(avatar_loads(&sink, face), 1);
    let row = || {
        sim.find(Role::Button, Some("general"))
            .expect("general row")
    };
    assert!(!sim.paint_fingerprint(row()).contains("ImageQuad"));

    ui.apply_event(Event::AvatarLoaded {
        mxc: face.to_owned(),
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&ui, &mut sim);
    let row = sim
        .find(Role::Button, Some("general"))
        .expect("general row");
    assert!(sim.paint_fingerprint(row).contains("ImageQuad"));
    // A row built again with the picture asks for nothing new.
    assert_eq!(avatar_loads(&sink, face), 1);
}

/// The rows of the list among `wanted`, in the order of the list.
fn rows_of(sim: &Simulator, wanted: &[&str]) -> Vec<String> {
    let tree = sim.tree();
    let list = flatten(&tree)
        .into_iter()
        .find(|n| n.role.contains("scroll") && n.name.as_deref() == Some("Rooms"))
        .expect("the room list");
    let mut names = Vec::new();
    let mut todo = vec![list];
    while let Some(node) = todo.pop() {
        if node.role == "button"
            && let Some(name) = &node.name
            && wanted.contains(&name.as_str())
        {
            names.push(name.clone());
        }
        todo.extend(node.children.iter().rev());
    }
    names
}

#[test]
fn voice_rooms_lead_the_list_and_each_group_folds_under_its_caption() {
    use gacast_core::{Command, RoomGroups};
    const ALL: [&str; 6] = [
        "Standup", "Pairing", "Lounge", "general", "help", "async-wg",
    ];
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_voice_rooms());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    settle(&ui, &mut sim);
    assert_eq!(
        rows_of(&sim, &ALL),
        ALL,
        "voice rooms come first by default"
    );

    sink.clear();
    click(&ui, &mut sim, Role::Button, names::rooms::COLLAPSE_VOICE);
    settle(&ui, &mut sim);
    let folded = RoomGroups {
        voice_folded: true,
        ..RoomGroups::default()
    };
    assert_eq!(sink.commands(), vec![Command::SetRoomGroups(folded)]);
    assert_eq!(rows_of(&sim, &ALL), ["general", "help", "async-wg"]);
    assert!(mentions(&sim, names::rooms::EXPAND_VOICE));

    click(&ui, &mut sim, Role::Button, names::rooms::COLLAPSE_CHATS);
    settle(&ui, &mut sim);
    assert!(
        rows_of(&sim, &ALL).is_empty(),
        "both groups show only their captions"
    );

    // A filter opens every group, so what it finds shows.
    type_into(&ui, &mut sim, names::rooms::FILTER, "l");
    settle(&ui, &mut sim);
    assert_eq!(rows_of(&sim, &ALL), ["Lounge", "general", "help"]);
    ui.clear_room_filter();
    settle(&ui, &mut sim);

    click(&ui, &mut sim, Role::Button, names::rooms::EXPAND_VOICE);
    click(&ui, &mut sim, Role::Button, names::rooms::EXPAND_CHATS);
    settle(&ui, &mut sim);
    assert_eq!(rows_of(&sim, &ALL), ALL);

    // The setting puts the rooms for chat first.
    ui.set_room_groups(RoomGroups {
        voice_first: false,
        ..RoomGroups::default()
    });
    settle(&ui, &mut sim);
    assert_eq!(
        rows_of(&sim, &ALL),
        [
            "general", "help", "async-wg", "Standup", "Pairing", "Lounge"
        ]
    );
}
