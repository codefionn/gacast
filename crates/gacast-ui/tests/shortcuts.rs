//! The keyboard's ways through the everyday steps: Alt+Up and Alt+Down between rooms, with
//! Shift to the next room with something new, Go to (Ctrl+K), Up to change the own last
//! message, Ctrl+F to search the room, Ctrl+Shift+M for the call's microphone, and a picture
//! pasted into the composer.

mod common;

use common::{click, serial, settle, start, type_into};
use gacast_core::{Command, Event, ListDiff, Selection, SidePanel};
use gacast_ui::{ClipboardPicture, MemoryClipboard, Ui, fixtures, names};
use schnellui::a11y::Role;
use schnellui::raw_keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey};
use schnellui::testing::Simulator;
use schnellui::{
    FocusedInputEvent, FocusedInputResult, RawInputState, RawKeyEvent, RawModifiers, Shortcut,
    ShortcutKey, UiKey,
};

fn alt(key: ShortcutKey, shift: bool) -> Shortcut {
    Shortcut::key(key, false, shift, true)
}

fn press(ui: &Ui, sim: &mut Simulator, shortcut: Shortcut) -> bool {
    let took = sim.app_mut().dispatch_shortcut(shortcut);
    settle(ui, sim);
    took
}

fn open(ui: &Ui) -> Option<gacast_core::RoomId> {
    ui.with_state(|s| match &s.selection {
        Selection::Room(room) => Some(room.clone()),
        _ => None,
    })
}

fn in_rust(room: &str) -> (Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, room);
    (ui, sim, sink)
}

#[test]
fn alt_down_and_up_step_through_the_list_and_round_its_ends() {
    let _guard = serial();
    let (ui, mut sim, _sink) = in_rust("general");
    assert!(press(&ui, &mut sim, alt(ShortcutKey::Down, false)));
    assert_eq!(open(&ui), Some(fixtures::room_id("help")));
    assert!(press(&ui, &mut sim, alt(ShortcutKey::Up, false)));
    assert!(press(&ui, &mut sim, alt(ShortcutKey::Up, false)));
    assert_eq!(
        open(&ui),
        Some(fixtures::room_id("async")),
        "up from the first row goes to the last"
    );
}

#[test]
fn alt_shift_down_goes_to_the_next_room_with_news_and_then_to_other_lists() {
    let _guard = serial();
    let (ui, mut sim, _sink) = in_rust("general");
    assert!(press(&ui, &mut sim, alt(ShortcutKey::Down, true)));
    assert_eq!(open(&ui), Some(fixtures::room_id("help")), "help has 4 new");
    // Nothing else is new in Rust Lang: Bob's chat is, and it opens with the chats' list.
    assert!(press(&ui, &mut sim, alt(ShortcutKey::Down, true)));
    assert_eq!(open(&ui), Some(fixtures::room_id("dm-bob")));
    assert!(
        ui.with_state(|s| s.space_context.is_none() && !s.homeserver_context),
        "the direct messages' list shows"
    );
    // One step back leads to help, not to the list on the way.
    assert!(sim.app_mut().dispatch_shortcut(Shortcut::command('[')));
    settle(&ui, &mut sim);
    assert_eq!(open(&ui), Some(fixtures::room_id("help")));
}

#[test]
fn ctrl_k_finds_a_room_of_another_list_and_enter_opens_it_there() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert!(press(&ui, &mut sim, Shortcut::command('k')));
    assert!(ui.switcher_is_open());
    assert!(sim.find(Role::Dialog, Some(names::switcher::TITLE)).is_ok());
    type_into(&ui, &mut sim, names::switcher::FILTER, "book");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert!(!ui.switcher_is_open());
    assert_eq!(open(&ui), Some(fixtures::room_id("reading")));
    assert_eq!(
        ui.with_state(|s| s.space_context.clone()),
        Some(fixtures::room_id("books")),
        "the room opens with its space's list"
    );
}

#[test]
fn go_to_lists_the_rooms_with_news_first_and_the_arrows_move_the_pick() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    press(&ui, &mut sim, Shortcut::command('k'));
    for name in ["Bob", "Carol", "help", "general"] {
        assert!(
            sim.find(Role::Button, Some(name)).is_ok(),
            "{name} is offered"
        );
    }
    sim.key(UiKey::Down { shift: false });
    sim.key(UiKey::Down { shift: false });
    settle(&ui, &mut sim);
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(
        open(&ui),
        Some(fixtures::room_id("help")),
        "the third room with news"
    );
    // Ctrl+K again and Escape: nothing opens.
    press(&ui, &mut sim, Shortcut::command('k'));
    sim.key(UiKey::Escape);
    settle(&ui, &mut sim);
    assert!(!ui.switcher_is_open());
    assert_eq!(open(&ui), Some(fixtures::room_id("help")));
}

fn key(named: NamedKey, code: KeyCode, modifiers: RawModifiers) -> FocusedInputEvent {
    let logical = Key::Named(named);
    FocusedInputEvent::Key(RawKeyEvent {
        logical_key: logical.clone(),
        physical_key: PhysicalKey::Code(code),
        key_without_modifiers: logical,
        location: KeyLocation::Standard,
        modifiers,
        state: RawInputState::Pressed,
        repeat: false,
        text: None,
        text_with_all_modifiers: None,
    })
}

fn ctrl_v() -> FocusedInputEvent {
    let logical = Key::Character("v".into());
    FocusedInputEvent::Key(RawKeyEvent {
        logical_key: logical.clone(),
        physical_key: PhysicalKey::Code(KeyCode::KeyV),
        key_without_modifiers: logical,
        location: KeyLocation::Standard,
        modifiers: RawModifiers {
            control: true,
            ..RawModifiers::default()
        },
        state: RawInputState::Pressed,
        repeat: false,
        text: None,
        text_with_all_modifiers: None,
    })
}

fn help_with_messages() -> (Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = in_rust("help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::reaction_messages()),
    });
    settle(&ui, &mut sim);
    sim.focus(Role::MultilineTextInput, Some(names::composer::INPUT))
        .expect("composer");
    (ui, sim, sink)
}

#[test]
fn up_in_the_empty_composer_changes_the_own_last_message() {
    let _guard = serial();
    let (ui, mut sim, _sink) = help_with_messages();
    let up = key(NamedKey::ArrowUp, KeyCode::ArrowUp, RawModifiers::default());
    assert_eq!(
        sim.app_mut().dispatch_focused_input(up.clone()),
        FocusedInputResult::Handled
    );
    settle(&ui, &mut sim);
    assert_eq!(
        ui.composing_edit()
            .map(|id| id.as_str().to_owned())
            .as_deref(),
        Some("fixture-alice-32")
    );
    // While a message is being changed, Up moves in its text again.
    assert_eq!(
        sim.app_mut().dispatch_focused_input(up),
        FocusedInputResult::Ignored
    );
}

#[test]
fn up_in_a_composer_with_text_moves_the_caret() {
    let _guard = serial();
    let (ui, mut sim, _sink) = help_with_messages();
    let id = sim
        .find(Role::MultilineTextInput, Some(names::composer::INPUT))
        .expect("composer");
    sim.app_mut().set_text_value(id, "a draft");
    settle(&ui, &mut sim);
    let up = key(NamedKey::ArrowUp, KeyCode::ArrowUp, RawModifiers::default());
    assert_eq!(
        sim.app_mut().dispatch_focused_input(up),
        FocusedInputResult::Ignored
    );
    assert!(ui.composing_edit().is_none());
}

#[test]
fn ctrl_f_opens_the_search_of_the_open_room_and_keeps_it_open() {
    let _guard = serial();
    let (ui, mut sim, _sink) = in_rust("help");
    assert!(press(&ui, &mut sim, Shortcut::command('f')));
    assert_eq!(
        ui.with_state(|s| s.side_panel.clone()),
        Some(SidePanel::Search)
    );
    assert!(press(&ui, &mut sim, Shortcut::command('f')));
    assert_eq!(
        ui.with_state(|s| s.side_panel.clone()),
        Some(SidePanel::Search)
    );
}

#[test]
fn ctrl_f_without_an_open_room_leaves_the_chord_alone() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert!(!press(&ui, &mut sim, Shortcut::command('f')));
}

#[test]
fn ctrl_shift_m_turns_the_calls_microphone_on_and_off() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_in_call());
    sink.clear();
    assert!(press(&ui, &mut sim, Shortcut::new('m', true, true, false)));
    assert_eq!(sink.commands(), vec![Command::SetMuted(false)]);
    let (ui2, mut sim2, _sink2) = start(fixtures::signed_in_with_spaces());
    assert!(
        !press(&ui2, &mut sim2, Shortcut::new('m', true, true, false)),
        "no call, nothing to mute"
    );
}

fn shot() -> ClipboardPicture {
    ClipboardPicture {
        width: 2,
        height: 1,
        rgba: vec![255, 0, 0, 255, 0, 0, 255, 255],
    }
}

#[test]
fn a_pasted_picture_asks_first_and_send_sends_it_to_the_room() {
    let _guard = serial();
    let (ui, mut sim, sink) = help_with_messages();
    let clipboard = MemoryClipboard::new();
    clipboard.set_picture(shot());
    ui.set_clipboard(clipboard);
    sink.clear();
    assert_eq!(
        sim.app_mut().dispatch_focused_input(ctrl_v()),
        FocusedInputResult::Handled
    );
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Dialog, Some(names::paste::TITLE)).is_ok());
    assert!(
        sink.commands().is_empty(),
        "nothing goes before Send: {:?}",
        sink.commands()
    );
    click(&ui, &mut sim, Role::Button, names::paste::SEND);
    assert_eq!(
        sink.commands(),
        vec![Command::SendPicture {
            room: fixtures::room_id("help"),
            name: "picture.png".to_owned(),
            width: 2,
            height: 1,
            rgba: shot().rgba,
            thread: None,
            spoiler: false,
        }]
    );
    assert!(sim.find(Role::Dialog, Some(names::paste::TITLE)).is_err());
}

#[test]
fn a_pasted_picture_can_go_as_a_spoiler_and_follows_the_composers_toggle() {
    let _guard = serial();
    let (ui, mut sim, sink) = help_with_messages();
    let clipboard = MemoryClipboard::new();
    clipboard.set_picture(shot());
    ui.set_clipboard(clipboard.clone());
    // Off unless asked for: ticking the box sends the picture as a spoiler.
    sim.app_mut().dispatch_focused_input(ctrl_v());
    settle(&ui, &mut sim);
    assert!(!ui.paste_spoiler());
    click(&ui, &mut sim, Role::CheckBox, names::paste::SPOILER);
    assert!(ui.paste_spoiler());
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::paste::SEND);
    assert!(matches!(
        sink.commands().as_slice(),
        [Command::SendPicture { spoiler: true, .. }]
    ));
    // With the composer's toggle on, the box starts ticked, and the send turns the toggle off.
    ui.toggle_spoiler();
    settle(&ui, &mut sim);
    sim.focus(Role::MultilineTextInput, Some(names::composer::INPUT))
        .expect("composer");
    sim.app_mut().dispatch_focused_input(ctrl_v());
    settle(&ui, &mut sim);
    assert!(ui.paste_spoiler());
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::paste::SEND);
    assert!(matches!(
        sink.commands().as_slice(),
        [Command::SendPicture { spoiler: true, .. }]
    ));
    assert!(!ui.composer_spoiler());
}

#[test]
fn escape_drops_a_pasted_picture_and_text_on_the_clipboard_pastes_as_text() {
    let _guard = serial();
    let (ui, mut sim, sink) = help_with_messages();
    let clipboard = MemoryClipboard::new();
    clipboard.set_picture(shot());
    ui.set_clipboard(clipboard.clone());
    sim.app_mut().dispatch_focused_input(ctrl_v());
    settle(&ui, &mut sim);
    sink.clear();
    sim.key(UiKey::Escape);
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Dialog, Some(names::paste::TITLE)).is_err());
    assert!(sink.commands().is_empty());
    // Text on the clipboard: the field pastes it, no dialog.
    use gacast_ui::Clipboard as _;
    clipboard.write_text("words").unwrap();
    assert_eq!(
        sim.app_mut().dispatch_focused_input(ctrl_v()),
        FocusedInputResult::Ignored
    );
}
