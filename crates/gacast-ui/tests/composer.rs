//! The composer: sending, answering a message, changing one, attaching a file and the emoji
//! picker.

mod common;

use common::{click, flatten, mentions, serial, settle, start, type_into};
use gacast_core::{Command, Event, EventId, ListDiff, TimelineId};
use gacast_ui::names::composer as names;
use gacast_ui::{Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::raw_keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey};
use schnellui::testing::Simulator;
use schnellui::{
    FocusedInputEvent, FocusedInputResult, RawInputState, RawKeyEvent, RawModifiers, UiKey,
};

/// Bob's message of `fixtures::reaction_messages`, which the server has.
const BOBS: &str = "fixture-bob-30";
/// The user's own message of `fixtures::reaction_messages`.
const OWN: &str = "fixture-alice-32";
const OWN_TEXT: &str = "Changelog is up, with the fix for the sync loop.";

fn open_help() -> (Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::reaction_messages()),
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

fn value(sim: &Simulator) -> Option<String> {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "multiline_text_input" && n.name.as_deref() == Some(names::INPUT))
        .map(|n| n.value.clone().unwrap_or_default())
}

/// Types into the composer by replacing its value.
fn write(ui: &Ui, sim: &mut Simulator, text: &str) {
    let id = sim
        .find(Role::MultilineTextInput, Some(names::INPUT))
        .expect("composer");
    sim.app_mut().set_text_value(id, text);
    settle(ui, sim);
}

fn press(ui: &Ui, sim: &mut Simulator, key: UiKey<'_>) {
    sim.key(key);
    settle(ui, sim);
}

fn has_button(sim: &Simulator, name: &str) -> bool {
    sim.find(Role::Button, Some(name)).is_ok()
}

fn help() -> gacast_core::RoomId {
    fixtures::room_id("help")
}

/// Where the button `name` is.
fn rect(sim: &Simulator, name: &str) -> schnellui::scene::Rect {
    let id = sim.find(Role::Button, Some(name)).expect(name);
    sim.app().scene().layout(id).expect("layout").rect
}

#[test]
fn enter_sends_and_clears() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    sim.focus(Role::MultilineTextInput, Some(names::INPUT))
        .expect("composer");
    sim.type_text("on it");
    let result = sim.app_mut().dispatch_focused_input(enter(false));
    assert_eq!(result, FocusedInputResult::Handled);
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SendText {
            room: help(),
            body: "on it".to_owned()
        })
    );
    assert_eq!(value(&sim).as_deref(), Some(""));
}

#[test]
fn shift_enter_does_not_send() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    sim.focus(Role::MultilineTextInput, Some(names::INPUT))
        .expect("composer");
    sim.type_text("first line");
    let before = sink.commands().len();
    sim.app_mut().dispatch_focused_input(enter(true));
    settle(&ui, &mut sim);
    assert_eq!(sink.commands().len(), before, "Shift+Enter sent");
    assert!(
        value(&sim).is_some_and(|v| v.starts_with("first line")),
        "the text is gone"
    );
}

/// The name of the microphone button, as the recording bar's tests know it.
const RECORD: &str = gacast_ui::names::recording::RECORD;

#[test]
fn the_microphone_stands_in_sends_place_while_the_field_is_empty() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    // Nothing to send: the microphone, and no Send switched off beside it.
    assert!(has_button(&sim, RECORD));
    assert!(!has_button(&sim, names::SEND));
    let slot = rect(&sim, RECORD);
    write(&ui, &mut sim, "   ");
    assert!(has_button(&sim, RECORD));
    assert!(!has_button(&sim, names::SEND));
    // Words: Send in the same square, and no microphone switched off beside it.
    write(&ui, &mut sim, "hello");
    assert!(!has_button(&sim, RECORD));
    assert!(!sim.has_state(Role::Button, Some(names::SEND), "disabled"));
    assert_eq!(rect(&sim, names::SEND), slot);
    click(&ui, &mut sim, Role::Button, names::SEND);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SendText {
            room: help(),
            body: "hello".to_owned()
        })
    );
    // Sent and empty again.
    assert!(has_button(&sim, RECORD));
    assert!(!has_button(&sim, names::SEND));
}

#[test]
fn an_edit_offers_save_in_the_same_square_and_greys_the_tools() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    let slot = rect(&sim, RECORD);
    ui.begin_edit(&TimelineId::new(OWN));
    settle(&ui, &mut sim);
    assert_eq!(rect(&sim, names::SAVE), slot);
    // An edit takes no file: Attach stays in its place, greyed, so the field does not move
    // when the edit starts. Save takes the voice message's square.
    assert!(sim.has_state(Role::Button, Some(names::ATTACH), "disabled"));
    assert!(!has_button(&sim, RECORD));
    // With the words gone there is nothing to save.
    write(&ui, &mut sim, "");
    assert!(sim.has_state(Role::Button, Some(names::SAVE), "disabled"));
    assert!(!has_button(&sim, RECORD));
    press(&ui, &mut sim, UiKey::Escape);
    assert!(!sim.has_state(Role::Button, Some(names::ATTACH), "disabled"));
    assert!(has_button(&sim, RECORD));
}

#[test]
fn a_recording_without_a_microphone_says_so_and_switches_the_button_off() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    click(&ui, &mut sim, Role::Button, RECORD);
    ui.apply_event(Event::RecordingFailed {
        error: gacast_core::Message::with_error("err.no_microphone", "no input device"),
    });
    settle(&ui, &mut sim);
    assert!(mentions(
        &sim,
        "No microphone found. Connect one, then try again."
    ));
    assert!(!mentions(&sim, "no input device"));
    assert!(sim.has_state(Role::Button, Some(RECORD), "disabled"));
    // Dismiss drops the notice, and the microphone can be tried again.
    click(&ui, &mut sim, Role::Button, "Dismiss");
    assert!(!mentions(&sim, "No microphone found"));
    assert!(!sim.has_state(Role::Button, Some(RECORD), "disabled"));
}

#[test]
fn the_typing_line_names_two_people_and_moves_nothing() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    let field = |sim: &Simulator| {
        let id = sim
            .find(Role::MultilineTextInput, Some(names::INPUT))
            .expect("composer");
        sim.app().scene().layout(id).expect("layout").rect
    };
    let before = field(&sim);
    let typer = |local: &str, name: &str| gacast_core::Typer {
        user: fixtures::user_id(local),
        name: name.to_owned(),
    };
    ui.apply_event(Event::TypingChanged {
        room: help(),
        typers: vec![
            typer("bob", "Bob"),
            typer("carol", "Carol"),
            typer("dave", "Dave"),
            typer("erin", "Erin"),
        ],
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Bob, Carol and 2 others are typing…"));
    // The line lies over the rule above the composer: the field stays where it was.
    assert_eq!(field(&sim), before);
    ui.apply_event(Event::TypingChanged {
        room: help(),
        typers: vec![
            typer("bob", "Bob"),
            typer("carol", "Carol"),
            typer("dave", "Dave"),
        ],
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Bob, Carol and 1 other are typing…"));
    assert_eq!(field(&sim), before);
}

#[test]
fn a_reply_sends_the_reply_command_and_leaves_the_mode() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    ui.begin_reply(&TimelineId::new(BOBS));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, &names::replying("Bob")));
    assert!(has_button(&sim, names::CANCEL_REPLY));

    write(&ui, &mut sim, "Well done.");
    click(&ui, &mut sim, Role::Button, names::SEND);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SendReply {
            room: help(),
            to: EventId::new(format!("${BOBS}")).expect("event id"),
            body: "Well done.".to_owned()
        })
    );
    assert!(ui.composing_reply().is_none());
    assert!(!mentions(&sim, &names::replying("Bob")));
    assert_eq!(value(&sim).as_deref(), Some(""));
}

#[test]
fn escape_and_the_x_cancel_a_reply_and_keep_the_draft() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    write(&ui, &mut sim, "half a thought");
    ui.begin_reply(&TimelineId::new(BOBS));
    settle(&ui, &mut sim);
    assert!(has_button(&sim, names::CANCEL_REPLY));

    press(&ui, &mut sim, UiKey::Escape);
    assert!(ui.composing_reply().is_none());
    assert!(!has_button(&sim, names::CANCEL_REPLY));
    assert_eq!(value(&sim).as_deref(), Some("half a thought"));

    ui.begin_reply(&TimelineId::new(BOBS));
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::CANCEL_REPLY);
    assert!(ui.composing_reply().is_none());

    // The next send is a plain message.
    click(&ui, &mut sim, Role::Button, names::SEND);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SendText {
            room: help(),
            body: "half a thought".to_owned()
        })
    );
}

#[test]
fn an_edit_loads_the_text_and_save_dispatches_it() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    ui.begin_edit(&TimelineId::new(OWN));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, names::EDITING));
    assert_eq!(value(&sim).as_deref(), Some(OWN_TEXT));
    assert!(has_button(&sim, names::SAVE));
    assert!(!has_button(&sim, names::SEND));

    // The same text is no edit.
    let before = sink.commands().len();
    click(&ui, &mut sim, Role::Button, names::SAVE);
    assert_eq!(sink.commands().len(), before, "an unchanged text was sent");
    assert!(ui.composing_edit().is_some());

    // Neither is an empty one.
    write(&ui, &mut sim, "");
    assert!(sim.has_state(Role::Button, Some(names::SAVE), "disabled"));
    ui.send_composer();
    assert_eq!(sink.commands().len(), before, "an empty edit was sent");

    write(&ui, &mut sim, "Changelog is up.");
    click(&ui, &mut sim, Role::Button, names::SAVE);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::EditMessage {
            room: help(),
            item: TimelineId::new(OWN),
            body: "Changelog is up.".to_owned()
        })
    );
    assert!(ui.composing_edit().is_none());
    // The draft is empty again: the microphone is back in Save's place.
    assert!(has_button(&sim, RECORD));
    assert_eq!(value(&sim).as_deref(), Some(""));
}

#[test]
fn cancelling_an_edit_restores_the_draft() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    write(&ui, &mut sim, "my draft");
    ui.begin_edit(&TimelineId::new(OWN));
    settle(&ui, &mut sim);
    assert_eq!(value(&sim).as_deref(), Some(OWN_TEXT));

    let before = sink.commands().len();
    press(&ui, &mut sim, UiKey::Escape);
    assert!(ui.composing_edit().is_none());
    assert_eq!(value(&sim).as_deref(), Some("my draft"));

    ui.begin_edit(&TimelineId::new(OWN));
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::CANCEL_EDIT);
    assert_eq!(value(&sim).as_deref(), Some("my draft"));
    assert_eq!(
        sink.commands().len(),
        before,
        "a cancelled edit sent something"
    );
}

#[test]
fn only_an_own_message_can_be_edited_and_only_a_sent_one_answered() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    ui.begin_edit(&TimelineId::new(BOBS));
    ui.begin_reply(&TimelineId::new("no-such-message"));
    settle(&ui, &mut sim);
    assert!(ui.composing_edit().is_none());
    assert!(ui.composing_reply().is_none());
}

#[test]
fn attach_asks_the_app_for_a_file() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    click(&ui, &mut sim, Role::Button, names::ATTACH);
    assert!(matches!(
        sink.commands().last(),
        Some(Command::AttachFile { room, .. }) if *room == help()
    ));
}

#[test]
fn mark_as_spoiler_hides_the_next_message_and_then_turns_off() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    assert!(!has_button(&sim, names::SPOILER_CANCEL), "off by default");
    click(&ui, &mut sim, Role::Button, names::SPOILER);
    assert!(
        has_button(&sim, names::SPOILER_ON),
        "the toggle says it is on"
    );
    assert!(
        has_button(&sim, names::SPOILER_CANCEL),
        "a bar says what it does"
    );
    write(&ui, &mut sim, "the butler did it");
    sim.focus(Role::MultilineTextInput, Some(names::INPUT))
        .expect("composer");
    sim.app_mut().dispatch_focused_input(enter(false));
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SendMentions {
            room: help(),
            body: "the butler did it".to_owned(),
            mentions: Vec::new(),
            reply_to: None,
            spoiler: true,
        })
    );
    // For one message only: the toggle is off again and the next one goes as it is.
    assert!(has_button(&sim, names::SPOILER));
    assert!(!has_button(&sim, names::SPOILER_CANCEL));
    write(&ui, &mut sim, "open words");
    sim.focus(Role::MultilineTextInput, Some(names::INPUT))
        .expect("composer");
    sim.app_mut().dispatch_focused_input(enter(false));
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SendText {
            room: help(),
            body: "open words".to_owned()
        })
    );
}

#[test]
fn the_spoiler_bar_turns_it_off_and_an_attached_file_takes_the_mark() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    click(&ui, &mut sim, Role::Button, names::SPOILER);
    click(&ui, &mut sim, Role::Button, names::SPOILER_CANCEL);
    assert!(
        has_button(&sim, names::SPOILER),
        "the bar's X turned it off"
    );
    assert!(!has_button(&sim, names::SPOILER_CANCEL));
    click(&ui, &mut sim, Role::Button, names::ATTACH);
    assert!(matches!(
        sink.commands().last(),
        Some(Command::AttachFile { spoiler: false, .. })
    ));
    click(&ui, &mut sim, Role::Button, names::SPOILER);
    click(&ui, &mut sim, Role::Button, names::ATTACH);
    assert!(matches!(
        sink.commands().last(),
        Some(Command::AttachFile { room, spoiler: true, .. }) if *room == help()
    ));
    assert!(
        has_button(&sim, names::SPOILER),
        "the file took the mark along"
    );
}

#[test]
fn another_room_drops_the_spoiler_mark() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    click(&ui, &mut sim, Role::Button, names::SPOILER);
    assert!(ui.composer_spoiler());
    click(&ui, &mut sim, Role::Button, "general");
    assert!(
        !ui.composer_spoiler(),
        "the mark followed into another room"
    );
}

#[test]
fn the_emoji_picker_searches_and_inserts() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    write(&ui, &mut sim, "nice ");
    click(&ui, &mut sim, Role::Button, names::EMOJI);
    assert!(sim.find(Role::Group, Some(names::PICKER)).is_ok());

    type_into(&ui, &mut sim, names::SEARCH, "zzzz");
    assert!(mentions(&sim, names::NO_MATCH));

    type_into(&ui, &mut sim, names::SEARCH, "rocket");
    click(&ui, &mut sim, Role::Button, "\u{1F680}");
    assert!(!ui.emoji_open());
    assert!(sim.find(Role::Group, Some(names::PICKER)).is_err());
    assert_eq!(value(&sim).as_deref(), Some("nice \u{1F680}"));
    assert!(!sim.has_state(Role::Button, Some(names::SEND), "disabled"));
}

/// A picked emoji goes where the caret was, not to the end of the draft.
#[test]
fn a_picked_emoji_goes_where_the_caret_was() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    write(&ui, &mut sim, "nice day");
    sim.focus(Role::MultilineTextInput, Some(names::INPUT))
        .expect("composer");
    settle(&ui, &mut sim);
    press(
        &ui,
        &mut sim,
        UiKey::Home {
            shift: false,
            ctrl: true,
        },
    );
    for _ in 0.."nice".len() {
        press(
            &ui,
            &mut sim,
            UiKey::Right {
                shift: false,
                ctrl: false,
            },
        );
    }
    click(&ui, &mut sim, Role::Button, names::EMOJI);
    type_into(&ui, &mut sim, names::SEARCH, "rocket");
    click(&ui, &mut sim, Role::Button, "\u{1F680}");
    assert_eq!(value(&sim).as_deref(), Some("nice\u{1F680} day"));
}

#[test]
fn the_arrows_move_over_the_grid_and_enter_picks() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    click(&ui, &mut sim, Role::Button, names::EMOJI);
    sim.focus(Role::TextInput, Some(names::SEARCH))
        .expect("emoji search");
    let all = gacast_ui::emoji::search("");
    press(&ui, &mut sim, UiKey::Down { shift: false });
    press(
        &ui,
        &mut sim,
        UiKey::Right {
            shift: false,
            ctrl: false,
        },
    );
    press(&ui, &mut sim, UiKey::Enter);
    assert!(!ui.emoji_open());
    assert_eq!(value(&sim).as_deref(), Some(all[1].glyph));
}

#[test]
fn escape_closes_the_picker_before_it_leaves_a_reply() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    ui.begin_reply(&TimelineId::new(BOBS));
    click(&ui, &mut sim, Role::Button, names::EMOJI);
    assert!(ui.emoji_open());
    press(&ui, &mut sim, UiKey::Escape);
    assert!(!ui.emoji_open());
    assert!(ui.composing_reply().is_some());
    press(&ui, &mut sim, UiKey::Escape);
    assert!(ui.composing_reply().is_none());
}

#[test]
fn the_tabs_show_one_group_and_picked_emoji_come_back_as_recent() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    click(&ui, &mut sim, Role::Button, names::EMOJI);
    // The first group shows, and nothing was used yet.
    assert!(has_button(&sim, "\u{1F600}"));
    assert!(sim.find(Role::Group, Some(names::RECENT)).is_err());

    click(&ui, &mut sim, Role::Button, "Food and drink");
    assert_eq!(ui.emoji_group(), 3);
    assert!(has_button(&sim, "\u{1F34E}"));
    assert!(!has_button(&sim, "\u{1F600}"));

    click(&ui, &mut sim, Role::Button, "\u{1F34E}");
    assert!(!ui.emoji_open());
    click(&ui, &mut sim, Role::Button, names::EMOJI);
    assert!(sim.find(Role::Group, Some(names::RECENT)).is_ok());
    let recent: Vec<_> = ui.emoji_recent().iter().map(|e| e.glyph).collect();
    assert_eq!(recent, ["\u{1F34E}"]);
}

#[test]
fn down_past_a_group_goes_on_in_the_next_and_up_comes_back() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help();
    click(&ui, &mut sim, Role::Button, names::EMOJI);
    sim.focus(Role::TextInput, Some(names::SEARCH))
        .expect("emoji search");
    let groups = gacast_ui::emoji::GROUPS;
    let rows = groups[0].emoji.len().div_ceil(8);
    // Into the grid, down to its last row, and one more.
    for _ in 0..=rows {
        press(&ui, &mut sim, UiKey::Down { shift: false });
    }
    assert_eq!(ui.emoji_group(), 1);
    assert!(has_button(&sim, groups[1].emoji[0].glyph));

    press(&ui, &mut sim, UiKey::Up { shift: false });
    assert_eq!(ui.emoji_group(), 0);
    // Enter takes the cell the keys are on: one of the last row of the first group.
    press(&ui, &mut sim, UiKey::Enter);
    let picked = value(&sim).unwrap_or_default();
    let last_row = &groups[0].emoji[(rows - 1) * 8..];
    assert!(
        last_row.iter().any(|e| e.glyph == picked),
        "{picked:?} is not in the last row"
    );
}

fn typing_commands(sink: &gacast_ui::RecordingSink) -> Vec<Command> {
    sink.commands()
        .into_iter()
        .filter(|c| matches!(c, Command::ComposerTyping { .. } | Command::StopTyping))
        .collect()
}

#[test]
fn typing_tells_the_adapter_and_send_and_clear_stop_it() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    write(&ui, &mut sim, "Hel");
    write(&ui, &mut sim, "");
    write(&ui, &mut sim, "Hello");
    click(&ui, &mut sim, Role::Button, names::SEND);
    let typing = |empty| Command::ComposerTyping {
        room: help(),
        empty,
    };
    assert_eq!(
        typing_commands(&sink),
        vec![
            typing(false),
            typing(true),
            typing(false),
            Command::StopTyping
        ]
    );
}

#[test]
fn with_the_setting_off_typing_sends_nothing() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help();
    ui.dispatch(Command::SetSendTyping(false));
    write(&ui, &mut sim, "Hello");
    assert!(
        !sink
            .commands()
            .iter()
            .any(|c| matches!(c, Command::ComposerTyping { .. }))
    );
}

// ---- mentions ----

fn arrow(key: NamedKey, code: KeyCode) -> FocusedInputEvent {
    FocusedInputEvent::Key(RawKeyEvent {
        logical_key: Key::Named(key),
        physical_key: PhysicalKey::Code(code),
        key_without_modifiers: Key::Named(key),
        location: KeyLocation::Standard,
        modifiers: RawModifiers::default(),
        state: RawInputState::Pressed,
        repeat: false,
        text: None,
        text_with_all_modifiers: None,
    })
}

fn with_members() -> (Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = open_help();
    ui.apply_event(Event::MembersChanged {
        room: help(),
        members: fixtures::mention_members(),
    });
    settle(&ui, &mut sim);
    sim.focus(Role::MultilineTextInput, Some(names::INPUT))
        .expect("composer");
    (ui, sim, sink)
}

fn rows(ui: &Ui) -> Vec<String> {
    ui.mention_key()
        .map(|(rows, _)| rows.into_iter().map(|r| r.label).collect())
        .unwrap_or_default()
}

#[test]
fn at_lists_members_and_the_keys_pick_one_into_a_mention_send() {
    let _guard = serial();
    let (ui, mut sim, sink) = with_members();
    write(&ui, &mut sim, "Hi @");
    assert_eq!(rows(&ui), ["@room", "Bob", "Carol"], "the user is left out");
    assert!(sim.find(Role::List, Some(names::MENTIONS)).is_ok());
    let down = arrow(NamedKey::ArrowDown, KeyCode::ArrowDown);
    let up = arrow(NamedKey::ArrowUp, KeyCode::ArrowUp);
    for key in [down.clone(), down.clone(), up] {
        assert_eq!(
            sim.app_mut().dispatch_focused_input(key),
            FocusedInputResult::Handled
        );
        settle(&ui, &mut sim);
    }
    assert_eq!(ui.mention_key().map(|(_, at)| at), Some(1));
    // Enter takes the row and does not send.
    sim.app_mut().dispatch_focused_input(enter(false));
    settle(&ui, &mut sim);
    assert_eq!(value(&sim).as_deref(), Some("Hi Bob "));
    assert!(!ui.mention_open());
    assert!(
        !sink
            .commands()
            .iter()
            .any(|c| matches!(c, Command::SendText { .. } | Command::SendMentions { .. }))
    );
    sim.app_mut().dispatch_focused_input(enter(false));
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SendMentions {
            room: help(),
            body: "Hi Bob".to_owned(),
            mentions: vec![gacast_core::Mention {
                start: 3,
                end: 6,
                target: gacast_core::MentionTarget::User(fixtures::user_id("bob")),
            }],
            reply_to: None,
            spoiler: false,
        })
    );
}

#[test]
fn typing_narrows_the_list_and_escape_closes_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = with_members();
    write(&ui, &mut sim, "@car");
    assert_eq!(rows(&ui), ["Carol"]);
    press(&ui, &mut sim, UiKey::Escape);
    assert!(!ui.mention_open());
    assert_eq!(value(&sim).as_deref(), Some("@car"));
    // A space ends the word: no list.
    write(&ui, &mut sim, "@car ");
    assert!(!ui.mention_open());
}

#[test]
fn hash_lists_rooms_and_a_click_picks_one() {
    let _guard = serial();
    let (ui, mut sim, sink) = with_members();
    write(&ui, &mut sim, "see #gen");
    assert_eq!(rows(&ui), ["#general:synapse.test"]);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::mention_row("#general:synapse.test", "general"),
    );
    assert_eq!(value(&sim).as_deref(), Some("see #general:synapse.test "));
    click(&ui, &mut sim, Role::Button, names::SEND);
    let Some(Command::SendMentions { mentions, .. }) = sink.commands().last().cloned() else {
        panic!("no mention send");
    };
    assert_eq!(
        mentions[0].target,
        gacast_core::MentionTarget::Room("#general:synapse.test".to_owned())
    );
}

#[test]
fn at_room_is_offered_where_the_user_may_notify_and_sets_the_room_flag() {
    let _guard = serial();
    let (ui, mut sim, sink) = with_members();
    write(&ui, &mut sim, "@ro");
    assert_eq!(rows(&ui), ["@room", "Carol"]);
    sim.app_mut().dispatch_focused_input(enter(false));
    settle(&ui, &mut sim);
    write(&ui, &mut sim, "@room release is out");
    click(&ui, &mut sim, Role::Button, names::SEND);
    let Some(Command::SendMentions { mentions, .. }) = sink.commands().last().cloned() else {
        panic!("no mention send");
    };
    assert_eq!(mentions[0].target, gacast_core::MentionTarget::Everyone);
}

#[test]
fn a_mention_answer_carries_the_answered_message() {
    let _guard = serial();
    let (ui, mut sim, sink) = with_members();
    ui.begin_reply(&TimelineId::new(BOBS));
    settle(&ui, &mut sim);
    write(&ui, &mut sim, "@Ca");
    sim.app_mut().dispatch_focused_input(enter(false));
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::SEND);
    let Some(Command::SendMentions { reply_to, body, .. }) = sink.commands().last().cloned() else {
        panic!("no mention send");
    };
    assert_eq!(body, "Carol");
    assert!(reply_to.is_some());
}

#[test]
fn received_mentions_show_as_chips_and_the_users_is_lit() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Reset(fixtures::mention_messages()),
    });
    settle(&ui, &mut sim);
    let tree = sim.tree();
    let nodes = flatten(&tree);
    let names: Vec<String> = nodes.iter().filter_map(|n| n.name.clone()).collect();
    // The pills stand in the words of their message: one text holds the sentence.
    let words: Vec<String> = nodes
        .iter()
        .filter_map(|n| n.value.clone())
        .map(|v| v.replace(['\u{00A0}', '\u{202F}'], ""))
        .collect();
    for pill in ["Carol and Alice, the notes are in #general", "@room"] {
        assert!(words.iter().any(|w| w.contains(pill)), "missing {pill:?}");
    }
    // Both messages that mention the user stand out.
    assert_eq!(
        names.iter().filter(|n| *n == names::MENTIONS_YOU).count(),
        2
    );
}

#[test]
fn a_message_with_a_pill_keeps_its_lines() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Reset(fixtures::mention_messages()),
    });
    settle(&ui, &mut sim);
    // The line with the pills and the line after it are two lines of one text.
    let words: Vec<String> = flatten(&sim.tree())
        .into_iter()
        .filter_map(|n| n.value.clone())
        .map(|v| v.replace('\u{00A0}', ""))
        .collect();
    assert!(
        words.iter().any(|w| w.contains("#general\nSee you there")),
        "{words:?}"
    );
}
