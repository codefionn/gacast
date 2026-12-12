//! The composer, send state, trust markers and the New message and New room
//! dialogs.

mod common;

use common::{click, flatten, mentions, serial, settle, start, type_into};
use gacast_core::{Command, Event, ListDiff, NewRoom, PendingOp, TimelineId};
use gacast_ui::{Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::raw_keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey};
use schnellui::testing::Simulator;
use schnellui::{
    FocusedInputEvent, FocusedInputResult, RawInputState, RawKeyEvent, RawModifiers, UiKey,
};

fn open_help(items: Vec<gacast_core::TimelineItem>) -> (Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

fn enter(shift: bool) -> FocusedInputEvent {
    FocusedInputEvent::Key(RawKeyEvent {
        logical_key: Key::Named(NamedKey::Enter),
        physical_key: PhysicalKey::Code(KeyCode::Enter),
        key_without_modifiers: Key::Named(NamedKey::Enter),
        location: KeyLocation::Standard,
        modifiers: RawModifiers {
            shift,
            ..RawModifiers::default()
        },
        state: RawInputState::Pressed,
        repeat: false,
        text: None,
        text_with_all_modifiers: None,
    })
}

fn composer_value(sim: &Simulator) -> Option<String> {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "multiline_text_input" && n.name.as_deref() == Some("Message"))
        .map(|n| n.value.clone().unwrap_or_default())
}

#[test]
fn enter_sends_and_clears_the_composer_in_the_same_frame() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::messages());
    sim.focus(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.type_text("hello **world**");
    assert_eq!(composer_value(&sim).as_deref(), Some("hello **world**"));

    let result = sim.app_mut().dispatch_focused_input(enter(false));
    assert_eq!(result, FocusedInputResult::Handled);
    // The frame the windowed host runs next: region updates, then paint.
    ui.sync(sim.app_mut());
    sim.frame();

    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::SendText {
            room: fixtures::room_id("help"),
            body: "hello **world**".to_owned()
        })
    );
    assert_eq!(composer_value(&sim).as_deref(), Some(""));
}

#[test]
fn enter_on_an_empty_composer_sends_nothing() {
    let _guard = serial();
    let (_ui, mut sim, sink) = open_help(fixtures::messages());
    sim.focus(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.type_text("   ");
    sim.app_mut().dispatch_focused_input(enter(false));
    assert!(
        !sink
            .commands()
            .iter()
            .any(|c| matches!(c, Command::SendText { .. }))
    );
}

#[test]
fn shift_enter_inserts_a_newline_and_sends_nothing() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::messages());
    sim.focus(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.type_text("one");
    let result = sim.app_mut().dispatch_focused_input(enter(true));
    assert_eq!(result, FocusedInputResult::Ignored);
    // Ignored input falls through to the text area's own Enter.
    sim.key(UiKey::Enter);
    sim.type_text("two");
    ui.sync(sim.app_mut());
    assert_eq!(composer_value(&sim).as_deref(), Some("one\ntwo"));
    assert!(
        !sink
            .commands()
            .iter()
            .any(|c| matches!(c, Command::SendText { .. }))
    );
}

#[test]
fn send_button_sends_too() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::messages());
    sim.focus(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.type_text("via button");
    // The first letter puts Send where the microphone was, with the window's next update.
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Send");
    assert!(matches!(
        common::sent(&sink).last(),
        Some(Command::SendText { body, .. }) if body == "via button"
    ));
    assert_eq!(composer_value(&sim).as_deref(), Some(""));
}

#[test]
fn header_names_the_encryption_state() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_help(fixtures::messages());
    assert!(mentions(&sim, "Encrypted"));
    assert!(!mentions(&sim, "Not encrypted"));

    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "general");
    assert!(mentions(&sim, "Not encrypted"));
}

#[test]
fn failed_own_item_offers_retry_and_delete() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::sending_messages());
    assert!(mentions(&sim, "Sending"));
    assert!(mentions(&sim, "Not sent"));
    // The transport's words wait behind Details.
    let reason = "connection refused";
    assert!(!mentions(&sim, reason));
    click(&ui, &mut sim, Role::Button, "Details");
    assert!(mentions(&sim, reason));
    click(&ui, &mut sim, Role::Button, "Details");
    assert!(!mentions(&sim, reason));
    click(&ui, &mut sim, Role::Button, "Retry");
    let failed = fixtures::sending_messages()
        .into_iter()
        .find(|i| matches!(i.send_state, gacast_core::SendState::Failed(_)))
        .expect("a failed fixture");
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::RetrySend {
            room: fixtures::room_id("help"),
            item: failed.id.clone()
        })
    );
    // A message the user no longer wants is dropped, not sent.
    click(&ui, &mut sim, Role::Button, "Delete");
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::DiscardSend {
            room: fixtures::room_id("help"),
            item: failed.id.clone()
        })
    );
    let _: TimelineId = failed.id;
}

#[test]
fn trust_markers_say_it_in_words() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_help(fixtures::trust_messages());
    let texts: Vec<String> = flatten(&sim.tree())
        .into_iter()
        .filter_map(|n| n.name.clone().or_else(|| n.value.clone()))
        .collect();
    for word in ["Unverified", "Warning", "Not encrypted"] {
        assert!(
            texts.iter().any(|t| t.contains(word)),
            "no text with {word:?}: {texts:?}"
        );
    }
    // The plain encrypted message gets no marker of its own.
    let plain = texts
        .iter()
        .filter(|t| t.starts_with("Unverified") || t.starts_with("Warning"))
        .count();
    assert_eq!(plain, 2);
}

/// "The sender is not verified" only shows while verification with other people is on: off,
/// nobody can be verified, so it would sit under every message.
#[test]
fn an_unverified_sender_is_marked_only_while_verification_is_on() {
    let _guard = serial();
    let mut item = fixtures::trust_messages().remove(0);
    item.trust = gacast_core::MessageTrust::Unverified(gacast_core::Message::new(
        "trust.shield.unverified_identity",
    ));
    let (ui, mut sim, _sink) = open_help(vec![item]);
    let marked = |sim: &Simulator| {
        flatten(&sim.tree())
            .into_iter()
            .filter_map(|n| n.name.clone().or_else(|| n.value.clone()))
            .any(|t| t.contains("The sender is not verified"))
    };
    // The fixture has it on.
    assert!(marked(&sim));
    ui.dispatch(Command::SetPeerVerification(false));
    settle(&ui, &mut sim);
    assert!(!marked(&sim));
    ui.dispatch(Command::SetPeerVerification(true));
    settle(&ui, &mut sim);
    assert!(marked(&sim));
}

/// A name finds the people the account knows, and Enter starts the chat with the first.
#[test]
fn new_message_dialog_finds_a_known_person_by_name() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "New message");
    type_into(&ui, &mut sim, "Name or user ID", "bo");
    assert!(sim.find(Role::Button, Some("Bob")).is_ok());
    click(&ui, &mut sim, Role::Button, "Start");
    assert_eq!(
        common::sent(&sink),
        vec![Command::CreateDm {
            user: fixtures::user_id("bob")
        }]
    );
}

#[test]
fn new_message_dialog_creates_a_dm_with_pending_then_error() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "New message");
    assert!(sim.find(Role::Dialog, Some("New direct message")).is_ok());

    // Not a user id, and nobody the account knows: refused locally.
    type_into(&ui, &mut sim, "Name or user ID", "zed");
    click(&ui, &mut sim, Role::Button, "Start");
    assert!(mentions(&sim, "looks like @name:server"));
    assert!(common::sent(&sink).is_empty());

    type_into(&ui, &mut sim, "Name or user ID", "@bob:synapse.test");
    sim.click(Role::Button, Some("Start")).expect("Start");
    assert_eq!(
        common::sent(&sink),
        vec![Command::CreateDm {
            user: fixtures::user_id("bob")
        }]
    );
    assert!(mentions(&sim, "Creating chat…"));
    assert!(sim.has_state(Role::Button, Some("Start"), "disabled"));

    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateDm,
        error: Some(common::raw("User not found")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "User not found"));
    assert!(sim.find(Role::Dialog, Some("New direct message")).is_ok());
    assert!(!sim.has_state(Role::Button, Some("Start"), "disabled"));

    click(&ui, &mut sim, Role::Button, "Start");
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateDm,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Dialog, Some("New direct message")).is_err());
}

#[test]
fn new_room_dialog_creates_a_room_in_the_open_space() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "New room");
    click(&ui, &mut sim, Role::Button, "Create");
    assert!(mentions(&sim, "Enter a name"));
    assert!(common::sent(&sink).is_empty());

    type_into(&ui, &mut sim, "Room name", "release-notes");
    click(&ui, &mut sim, Role::Button, "Create");
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::CreateRoom(NewRoom::room(
            "release-notes",
            Some(fixtures::room_id("rust"))
        )))
    );
    assert!(mentions(&sim, "Creating room…"));
    ui.apply_event(Event::RoomCreated {
        room: fixtures::room_id("new"),
        space: false,
    });
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Dialog, Some("New room")).is_err());
}

#[test]
fn composer_is_disabled_with_a_reason_when_the_room_is_gone() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::messages());
    sim.focus(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.type_text("draft");
    settle(&ui, &mut sim);
    // Send is off only while there is nothing to send.
    assert!(!sim.has_state(Role::Button, Some("Send"), "disabled"));
    let index = fixtures::rooms()
        .iter()
        .position(|r| r.id == fixtures::room_id("help"))
        .expect("help room");
    ui.apply_event(Event::RoomsChanged(ListDiff::Remove { index }));
    settle(&ui, &mut sim);

    assert!(sim.has_state(Role::Button, Some("Send"), "disabled"));
    assert!(sim.has_state(Role::MultilineTextInput, Some("Message"), "disabled"));
    assert!(mentions(&sim, "You are no longer in this room."));

    let before = common::sent(&sink).len();
    let _ = sim.focus(Role::MultilineTextInput, Some("Message"));
    let _ = sim.app_mut().dispatch_focused_input(enter(false));
    ui.sync(sim.app_mut());
    sim.frame();
    assert!(
        !common::sent(&sink)[before..]
            .iter()
            .any(|c| matches!(c, Command::SendText { .. })),
        "no SendText while blocked"
    );
    assert_eq!(composer_value(&sim).as_deref(), Some("draft"));
}

#[test]
fn a_just_created_room_that_is_not_listed_yet_can_be_sent_to() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::messages());
    ui.dispatch(Command::CreateRoom(NewRoom::room("brand new", None)));
    ui.apply_event(Event::RoomCreated {
        room: fixtures::room_id("brand-new"),
        space: false,
    });
    settle(&ui, &mut sim);

    assert!(!mentions(&sim, "You are no longer in this room."));
    assert!(!sim.has_state(Role::MultilineTextInput, Some("Message"), "disabled"));

    sim.focus(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.type_text("hello");
    settle(&ui, &mut sim);
    assert!(!sim.has_state(Role::Button, Some("Send"), "disabled"));
    let _ = sim.app_mut().dispatch_focused_input(enter(false));
    ui.sync(sim.app_mut());
    sim.frame();
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::SendText {
            room: fixtures::room_id("brand-new"),
            body: "hello".to_owned()
        })
    );
}

#[test]
fn a_created_room_opens_through_select_room() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    ui.dispatch(Command::CreateDm {
        user: fixtures::user_id("bob"),
    });
    ui.apply_event(Event::RoomCreated {
        room: fixtures::room_id("fresh"),
        space: false,
    });
    settle(&ui, &mut sim);
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::SelectRoom(fixtures::room_id("fresh")))
    );
}

#[test]
fn a_click_between_create_and_created_wins() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    ui.dispatch(Command::CreateDm {
        user: fixtures::user_id("bob"),
    });
    click(&ui, &mut sim, Role::Button, "Carol");
    ui.apply_event(Event::RoomCreated {
        room: fixtures::room_id("fresh"),
        space: false,
    });
    settle(&ui, &mut sim);
    assert!(
        !sink
            .commands()
            .contains(&Command::SelectRoom(fixtures::room_id("fresh")))
    );
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::SelectRoom(fixtures::room_id("dm-carol")))
    );
}

#[test]
fn a_header_change_keeps_the_composer_focused_and_its_draft() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::messages());
    sim.focus(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.type_text("half a thought");
    let header = |name: &str, encrypted: bool| Event::RoomHeaderChanged {
        room: fixtures::room_id("help"),
        header: gacast_core::RoomHeader {
            name: name.to_owned(),
            topic: None,
            encrypted,
            members: 3,
        },
    };
    ui.apply_event(header("help", true));
    settle(&ui, &mut sim);
    ui.apply_event(header("help-desk", false));
    settle(&ui, &mut sim);
    ui.apply_event(header("help-desk", true));
    settle(&ui, &mut sim);

    assert!(mentions(&sim, "help-desk"), "the new name shows");
    assert_eq!(composer_value(&sim).as_deref(), Some("half a thought"));
    let focused = sim.focused().expect("something is focused");
    assert_eq!(focused.role, "multiline_text_input");
    assert_eq!(focused.name.as_deref(), Some("Message"));
}

#[test]
fn a_dialog_shows_only_the_error_of_its_own_submit() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.dispatch(Command::CreateRoom(NewRoom::room("x", None)));
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: Some(common::raw("room refused")),
    });
    settle(&ui, &mut sim);

    click(&ui, &mut sim, Role::Button, "New message");
    assert!(
        !mentions(&sim, "room refused"),
        "New message shows a room error"
    );
    type_into(&ui, &mut sim, "Name or user ID", "@bob:synapse.test");
    click(&ui, &mut sim, Role::Button, "Start");
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateDm,
        error: Some(common::raw("no such user")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "no such user"));
    assert!(!mentions(&sim, "room refused"));
    click(&ui, &mut sim, Role::Button, "Cancel");

    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "New room");
    assert!(!mentions(&sim, "no such user"), "New room shows a DM error");
}

#[test]
fn invites_name_the_inviter_and_accept_or_decline() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_invites());
    // A direct message's invite comes from the person it is with: the line under their name
    // is their user id, not "Invited by" the same person.
    assert!(mentions(&sim, "@erin:synapse.test"));
    assert!(mentions(&sim, "@frank:synapse.test"));
    assert!(!mentions(&sim, "Invited by @erin:synapse.test"));
    // An invited row is not a room to open.
    let buttons = common::button_names(&sim);
    assert_eq!(buttons.iter().filter(|b| *b == "Accept").count(), 2);
    assert_eq!(buttons.iter().filter(|b| *b == "Decline").count(), 2);

    click(&ui, &mut sim, Role::Button, "Accept");
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::AcceptInvite {
            room: fixtures::room_id("dm-erin")
        })
    );
    ui.apply_event(Event::InviteAnswered {
        room: fixtures::room_id("dm-erin"),
        error: None,
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Decline");
    assert!(matches!(
        common::sent(&sink).last(),
        Some(Command::DeclineInvite { .. })
    ));
}

#[test]
fn accepting_turns_the_invite_row_into_a_room_row() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_invites());
    let index = fixtures::rooms().len();
    ui.apply_event(Event::RoomsChanged(ListDiff::Set {
        index,
        value: fixtures::room("dm-erin", "Erin", true, 0, &[]),
    }));
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "@erin:synapse.test"));
    assert!(mentions(&sim, "@frank:synapse.test"));
    assert!(common::button_names(&sim).contains(&"Erin".to_owned()));
}

#[test]
fn accept_disables_both_buttons_in_the_same_frame() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_invites());
    click(&ui, &mut sim, Role::Button, "Accept");
    assert!(mentions(&sim, "Joining\u{2026}"));
    assert!(matches!(
        common::sent(&sink).last(),
        Some(Command::AcceptInvite { .. })
    ));
    let room = fixtures::room_id("dm-erin");
    ui.apply_event(Event::InviteAnswered {
        room,
        error: Some("room is gone".into()),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "room is gone"));
}

#[test]
fn an_invite_to_a_room_in_a_space_shows_in_that_space_with_accept_and_decline() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_invites());
    // Not in the DM list.
    assert!(!mentions(&sim, "rust-newcomers"));
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    assert!(mentions(&sim, "rust-newcomers"));
    assert!(mentions(&sim, "Invited by Dana Scully"));
    let buttons = common::button_names(&sim);
    assert_eq!(buttons.iter().filter(|b| *b == "Accept").count(), 1);
    assert_eq!(buttons.iter().filter(|b| *b == "Decline").count(), 1);
    click(&ui, &mut sim, Role::Button, "Decline");
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::DeclineInvite {
            room: fixtures::room_id("newcomers")
        })
    );
}

fn enter_sends_in(live_switch: bool) {
    let (ui, mut sim, sink) = open_help(fixtures::messages());
    ui.set_language(gacast_ui::Language::De, None);
    if live_switch {
        settle(&ui, &mut sim);
    }
    sim.focus(Role::MultilineTextInput, Some("Nachricht"))
        .expect("composer");
    sim.type_text("hallo");
    let result = sim.app_mut().dispatch_focused_input(enter(false));
    assert_eq!(result, FocusedInputResult::Handled);
    ui.sync(sim.app_mut());
    sim.frame();
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::SendText {
            room: fixtures::room_id("help"),
            body: "hallo".to_owned()
        })
    );
}

#[test]
fn enter_sends_after_a_live_switch_to_german() {
    let _guard = serial();
    enter_sends_in(true);
}

#[test]
fn the_first_unread_message_has_a_line_above_it() {
    let _guard = serial();
    // The fixture room has four unread messages when it is opened.
    let items = fixtures::conversation();
    let first_unread = items[items.len() - 4].id.clone();
    let (ui, mut sim, _sink) = open_help(items.clone());
    assert!(mentions(&sim, "New messages"));
    assert!(ui.unread_starts_at(&first_unread));

    // A message that arrives later leaves the line where it was.
    let mut more = items;
    more.push(fixtures::message("bob", "Bob", "One more.", 59));
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(more),
    });
    settle(&ui, &mut sim);
    assert!(ui.unread_starts_at(&first_unread));

    // A room with nothing unread has no line.
    click(&ui, &mut sim, Role::Button, "async-wg");
    assert!(!mentions(&sim, "New messages"));
}
