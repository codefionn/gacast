//! Voice calls through the simulator: the Join call button and its reasons, the call bar, the
//! participant list and Profile, Audio and calls.

mod common;

use common::{button_names, click, flatten, mentions, open_tab, serial, settle, start, type_into};
use gacast_core::{CallPhase, Command, Event, ListDiff, RoomId};
use gacast_ui::names::calls;
use gacast_ui::{Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn bob_room() -> RoomId {
    fixtures::room_id("dm-bob")
}

fn open_bob(ui: &Ui, sim: &mut Simulator) {
    click(ui, sim, Role::Button, "Bob");
}

fn has_button(sim: &Simulator, name: &str) -> bool {
    button_names(sim).iter().any(|n| n == name)
}

fn disabled(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no button {name:?}"))
        .state
        .iter()
        .any(|s| s == "disabled")
}

fn count_named(sim: &Simulator, name: &str) -> usize {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.name.as_deref() == Some(name))
        .count()
}

/// How many marks are named `name`: the words under the call's controls ("Muted" under a
/// muted microphone) are labels and do not count.
fn count_marks(sim: &Simulator, name: &str) -> usize {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role != "label" && n.name.as_deref() == Some(name))
        .count()
}

#[test]
fn join_shows_the_member_count_and_dispatches_at_once() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_call());
    open_bob(&ui, &mut sim);
    assert!(has_button(&sim, &calls::join(1)));
    assert!(!disabled(&sim, &calls::join(1)));
    assert!(
        !has_button(&sim, calls::LEAVE),
        "no call bar before joining"
    );
    sink.clear();

    click(&ui, &mut sim, Role::Button, &calls::join(1));
    // The pending state shows in the same frame: core already has the call, connecting.
    assert_eq!(
        sink.commands(),
        vec![Command::JoinCall { room: bob_room() }]
    );
    assert!(ui.with_state(|s| s.active_call.is_some()));
    assert!(mentions(&sim, "Connecting\u{2026}"));
    assert!(has_button(&sim, calls::LEAVE));
    assert!(
        !has_button(&sim, &calls::join(1)),
        "the call the user is in is not offered again"
    );

    ui.apply_event(Event::CallState {
        room: bob_room(),
        state: CallPhase::Connected,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "In call"));
    assert!(!mentions(&sim, "Connecting\u{2026}"));
}

#[test]
fn a_voice_room_row_joins_and_leaves_its_call() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_voice_rooms());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    assert!(has_button(&sim, &calls::leave_in("Standup")));
    assert!(has_button(&sim, &calls::join_in("Lounge")));
    assert!(
        !has_button(&sim, &calls::join_in("general")),
        "a room for chat has no call control"
    );
    sink.clear();

    // Joining from the row does not open the room.
    let before = ui.with_state(|s| s.selection.clone());
    click(&ui, &mut sim, Role::Button, &calls::join_in("Lounge"));
    let lounge = fixtures::room_id("lounge");
    assert_eq!(
        sink.commands(),
        vec![Command::JoinCall {
            room: lounge.clone()
        }]
    );
    assert!(ui.with_state(|s| s.active_call.as_ref().is_some_and(|c| c.room == lounge)));
    assert_eq!(ui.with_state(|s| s.selection.clone()), before);
    // The rows follow: Lounge now leaves, Standup joins again.
    assert!(has_button(&sim, &calls::leave_in("Lounge")));
    assert!(has_button(&sim, &calls::join_in("Standup")));
    sink.clear();

    click(&ui, &mut sim, Role::Button, &calls::leave_in("Lounge"));
    assert_eq!(sink.commands(), vec![Command::LeaveCall]);
    assert!(ui.with_state(|s| s.active_call.is_none()));
    assert!(has_button(&sim, &calls::join_in("Lounge")));
}

#[test]
fn a_room_without_a_call_offers_a_plain_join() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_call());
    click(&ui, &mut sim, Role::Button, "Carol");
    assert!(has_button(&sim, calls::JOIN));
    assert!(!has_button(&sim, &calls::join(1)));
}

#[test]
fn the_count_follows_the_call() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_call());
    open_bob(&ui, &mut sim);
    ui.apply_event(Event::RoomCallsChanged {
        room: bob_room(),
        members: vec![
            fixtures::call_member("bob", "Bob"),
            fixtures::call_member("carol", "Carol"),
        ],
    });
    settle(&ui, &mut sim);
    assert!(has_button(&sim, &calls::join(2)));
    ui.apply_event(Event::RoomCallsChanged {
        room: bob_room(),
        members: vec![],
    });
    settle(&ui, &mut sim);
    assert!(has_button(&sim, calls::JOIN));
}

#[test]
fn the_call_server_hint_links_to_the_audio_tab() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_call();
    core.apply(Event::CallServerAdvertised(Some(false)));
    let (ui, mut sim, _sink) = start(core);
    open_bob(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, calls::OPEN_AUDIO);
    assert!(ui.with_state(|s| s.selection == gacast_core::Selection::Profile));
    assert_eq!(ui.settings_tab(), gacast_ui::SettingsTab::Audio);
    assert!(selected(&sim, gacast_ui::SettingsTab::Audio));
    assert!(mentions(&sim, calls::SAVE_SERVER));
}

/// Whether the tab of `tab` is the selected one.
fn selected(sim: &Simulator, tab: gacast_ui::SettingsTab) -> bool {
    flatten(&sim.tree()).into_iter().any(|n| {
        n.role == "tab"
            && n.name.as_deref() == Some(tab.label())
            && n.state.iter().any(|s| s == "selected")
    })
}

#[test]
fn join_is_disabled_with_the_reason_when_there_is_no_call_server() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_call();
    core.apply(Event::CallServerAdvertised(Some(false)));
    let (ui, mut sim, sink) = start(core);
    open_bob(&ui, &mut sim);
    sink.clear();
    assert!(disabled(&sim, &calls::join(1)));
    assert!(mentions(
        &sim,
        "This homeserver has no call server configured. Set one in Settings > Audio and calls."
    ));
    // A disabled button sends nothing.
    let _ = sim.click(Role::Button, Some(&calls::join(1)));
    assert!(sink.commands().is_empty());

    // The user sets a call server in Profile: the button works again.
    ui.apply_event(Event::CallServerChanged(Some("https://call.test".into())));
    settle(&ui, &mut sim);
    assert!(!disabled(&sim, &calls::join(1)));
    assert!(!mentions(&sim, "This server has no call server."));
}

#[test]
fn an_unknown_call_server_state_does_not_disable_join() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_call();
    // The question failed (network error or 5xx): nothing is known, so Join stays usable.
    core.apply(Event::CallServerAdvertised(None));
    let (ui, mut sim, _) = start(core);
    open_bob(&ui, &mut sim);
    assert!(!disabled(&sim, &calls::join(1)));
    assert!(!mentions(&sim, "This server has no call server."));
    ui.apply_event(Event::CallServerAdvertised(None));
    settle(&ui, &mut sim);
    assert!(!disabled(&sim, &calls::join(1)));
}

#[test]
fn join_is_disabled_after_the_server_refused_for_lack_of_power() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_call());
    open_bob(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, &calls::join(1));
    ui.apply_event(Event::CallState {
        room: bob_room(),
        state: CallPhase::Failed(
            "You are not allowed to do that".into(),
            gacast_core::CallFailure::Forbidden,
        ),
    });
    settle(&ui, &mut sim);
    // The failed call stays until the user leaves it, and says why.
    assert!(mentions(&sim, "Call failed"));
    click(&ui, &mut sim, Role::Button, calls::LEAVE);
    assert!(disabled(&sim, &calls::join(1)));
    assert!(mentions(
        &sim,
        "You don't have permission to start calls in this room."
    ));
}

#[test]
fn the_call_bar_mutes_deafens_and_leaves() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_in_call());
    open_bob(&ui, &mut sim);
    // The fixture call has Alice muted.
    assert!(has_button(&sim, calls::UNMUTE));
    assert!(has_button(&sim, calls::DEAFEN));
    sink.clear();

    click(&ui, &mut sim, Role::Button, calls::UNMUTE);
    assert_eq!(sink.commands(), vec![Command::SetMuted(false)]);
    assert!(
        has_button(&sim, calls::MUTE),
        "the button flips in the same frame"
    );
    // Alice's own row follows the button at once.
    assert_eq!(count_marks(&sim, calls::MUTED), 0);

    sink.clear();
    click(&ui, &mut sim, Role::Button, calls::MUTE);
    assert_eq!(sink.commands(), vec![Command::SetMuted(true)]);
    assert_eq!(count_marks(&sim, calls::MUTED), 1);

    sink.clear();
    click(&ui, &mut sim, Role::Button, calls::DEAFEN);
    assert_eq!(sink.commands(), vec![Command::SetDeafened(true)]);
    assert!(has_button(&sim, calls::UNDEAFEN));
    click(&ui, &mut sim, Role::Button, calls::UNDEAFEN);
    assert_eq!(sink.commands().last(), Some(&Command::SetDeafened(false)));
    assert!(has_button(&sim, calls::DEAFEN));

    sink.clear();
    click(&ui, &mut sim, Role::Button, calls::LEAVE);
    assert_eq!(sink.commands(), vec![Command::LeaveCall]);
    assert!(ui.with_state(|s| s.active_call.is_none()));
    assert!(!has_button(&sim, calls::LEAVE));
    assert!(!has_button(&sim, calls::MUTE) && !has_button(&sim, calls::UNMUTE));
    assert!(!mentions(&sim, calls::PARTICIPANTS), "the list is gone");
    // The room offers the call again.
    assert!(has_button(&sim, &calls::join(3)));
}

#[test]
fn participants_show_speaking_muted_and_encryption() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_in_call());
    open_bob(&ui, &mut sim);
    for name in ["Alice", "Bob", "Carol"] {
        assert!(mentions(&sim, name), "{name}");
    }
    assert_eq!(count_named(&sim, calls::SPEAKING), 1);
    assert_eq!(count_named(&sim, calls::NOT_ENCRYPTED), 1);

    // Carol starts speaking and Bob stops: the list patches.
    ui.apply_event(Event::CallParticipants {
        room: bob_room(),
        participants: vec![
            fixtures::participant("alice", "Alice", false, true, true),
            fixtures::participant("bob", "Bob", false, true, true),
            fixtures::participant("carol", "Carol", true, false, true),
        ],
    });
    settle(&ui, &mut sim);
    assert_eq!(count_named(&sim, calls::SPEAKING), 1);
    assert_eq!(count_marks(&sim, calls::MUTED), 2);
    assert_eq!(count_named(&sim, calls::NOT_ENCRYPTED), 0);

    // Somebody leaves. Carol is also a row of the DM list, which stays.
    let carols = count_named(&sim, "Carol");
    ui.apply_event(Event::CallParticipants {
        room: bob_room(),
        participants: vec![fixtures::participant("alice", "Alice", false, true, true)],
    });
    settle(&ui, &mut sim);
    assert_eq!(count_named(&sim, "Carol"), carols - 1);
    assert_eq!(count_named(&sim, calls::SPEAKING), 0);
}

#[test]
fn the_list_belongs_to_the_room_of_the_call() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_in_call());
    open_bob(&ui, &mut sim);
    assert!(mentions(&sim, calls::PARTICIPANTS));
    click(&ui, &mut sim, Role::Button, "Carol");
    assert!(!mentions(&sim, calls::PARTICIPANTS));
    // The bar stays wherever the user goes, and this room offers a join that replaces the call.
    assert!(has_button(&sim, calls::LEAVE));
    assert!(has_button(&sim, calls::JOIN));
}

/// Whether a radio with this name exists.
fn has_radio(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .any(|n| n.role == "radio" && n.name.as_deref() == Some(name))
}

/// Whether the radio with this name is checked.
fn radio_checked(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "radio" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no radio {name:?}"))
        .state
        .iter()
        .any(|s| s == "checked")
}

fn open_audio(ui: &Ui, sim: &mut Simulator) {
    open_tab(ui, sim, gacast_ui::SettingsTab::Audio);
}

/// What the dropdown named `name` reads.
fn dropdown_value(sim: &Simulator, name: &str) -> Option<String> {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "combo_box" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no dropdown {name:?}"))
        .value
        .clone()
}

/// Opens the dropdown named `name` and picks `option`.
fn pick(ui: &Ui, sim: &mut Simulator, name: &str, option: &str) {
    click(ui, sim, Role::ComboBox, name);
    click(ui, sim, Role::ListBoxOption, option);
}

#[test]
fn device_dropdowns_select_the_input_and_the_output() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_audio());
    open_audio(&ui, &mut sim);
    sink.clear();
    // USB Headset is the input in use, and no output is chosen.
    assert_eq!(
        dropdown_value(&sim, calls::MICROPHONE).as_deref(),
        Some("USB Headset")
    );
    assert_eq!(
        dropdown_value(&sim, calls::SPEAKERS).as_deref(),
        Some(calls::SYSTEM_DEFAULT)
    );
    // A closed dropdown has no options in the tree.
    assert_eq!(count_named(&sim, "Built-in Microphone"), 0);

    pick(&ui, &mut sim, calls::MICROPHONE, "Built-in Microphone");
    assert_eq!(
        sink.commands(),
        vec![Command::SelectAudioInput("Built-in Microphone".into())]
    );
    assert_eq!(
        ui.with_state(|s| s.audio.input.clone()),
        Some("Built-in Microphone".to_owned())
    );
    // The pick closes the list.
    assert_eq!(count_named(&sim, "USB Headset"), 0);

    pick(&ui, &mut sim, calls::SPEAKERS, "USB Headset");
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SelectAudioOutput("USB Headset".into()))
    );
    assert_eq!(
        dropdown_value(&sim, calls::MICROPHONE).as_deref(),
        Some("Built-in Microphone")
    );
    assert_eq!(
        dropdown_value(&sim, calls::SPEAKERS).as_deref(),
        Some("USB Headset")
    );

    // Picking what is already picked sends nothing.
    sink.clear();
    pick(&ui, &mut sim, calls::SPEAKERS, "USB Headset");
    assert!(sink.commands().is_empty());
}

#[test]
fn only_one_device_dropdown_is_open_and_the_trigger_closes_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_audio(&ui, &mut sim);
    let options = |sim: &Simulator| {
        flatten(&sim.tree())
            .into_iter()
            .filter(|n| n.role == "list_box_option")
            .filter_map(|n| n.name.clone())
            .collect::<Vec<_>>()
    };
    click(&ui, &mut sim, Role::ComboBox, calls::MICROPHONE);
    assert_eq!(options(&sim), ["Built-in Microphone", "USB Headset"]);
    // Opening the other one closes the first.
    click(&ui, &mut sim, Role::ComboBox, calls::SPEAKERS);
    assert_eq!(options(&sim), ["Built-in Speakers", "USB Headset"]);
    click(&ui, &mut sim, Role::ComboBox, calls::SPEAKERS);
    assert!(options(&sim).is_empty());
}

#[test]
fn the_device_cards_stack_with_their_dropdowns_lined_up() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_audio(&ui, &mut sim);
    let rect = |sim: &Simulator, name: &str| {
        let id = sim.find(Role::ComboBox, Some(name)).expect("the dropdown");
        sim.app().scene().layout(id).expect("a layout").rect
    };
    // One card under the other, as every card of the page is: side by side, a running
    // microphone test left a hole beside the speakers card. The dropdowns share a left edge.
    let (mic, out) = (rect(&sim, calls::MICROPHONE), rect(&sim, calls::SPEAKERS));
    assert!(out.y > mic.y + mic.height, "{mic:?} {out:?}");
    assert!((mic.x - out.x).abs() < 1.0, "{mic:?} {out:?}");
}

#[test]
fn the_call_server_field_saves_and_clears() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_audio());
    open_audio(&ui, &mut sim);
    let field = |sim: &Simulator| {
        flatten(&sim.tree())
            .into_iter()
            .find(|n| n.role == "text_input" && n.name.as_deref() == Some(calls::CALL_SERVER))
            .and_then(|n| n.value.clone())
    };
    // The field starts with what core has.
    assert_eq!(field(&sim).as_deref(), Some("https://call.example.org"));
    sink.clear();

    type_into(&ui, &mut sim, calls::CALL_SERVER, "  https://sfu.test  ");
    click(&ui, &mut sim, Role::Button, calls::SAVE_SERVER);
    assert_eq!(
        sink.commands(),
        vec![Command::SetCallServer(Some("https://sfu.test".into()))]
    );
    assert_eq!(
        ui.with_state(|s| s.call_server.clone()),
        Some("https://sfu.test".to_owned())
    );

    sink.clear();
    type_into(&ui, &mut sim, calls::CALL_SERVER, "");
    click(&ui, &mut sim, Role::Button, calls::SAVE_SERVER);
    assert_eq!(sink.commands(), vec![Command::SetCallServer(None)]);
    assert_eq!(ui.with_state(|s| s.call_server.clone()), None);
}

#[test]
fn the_note_says_whether_the_homeserver_advertises_a_call_server() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_audio());
    open_audio(&ui, &mut sim);
    assert!(mentions(
        &sim,
        "does not provide a call server, so calls use this address"
    ));
    ui.apply_event(Event::CallServerAdvertised(Some(true)));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Your homeserver provides a call server."));
}

fn row_value(sim: &Simulator, name: &str) -> Option<String> {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no row {name:?}"))
        .value
        .clone()
}

#[test]
fn the_row_marker_is_in_the_accessible_value_and_follows_the_call() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_call());
    assert_eq!(
        row_value(&sim, "Bob").as_deref(),
        Some("2 unread, in a call, 1 person")
    );
    // A row without a call says what was said last, and when.
    let at = |minutes: u64| ui.preview_time(fixtures::NOW_MS - minutes * 60_000);
    assert_eq!(
        row_value(&sim, "Carol"),
        Some(format!("1 unread, See you at the review., {}", at(185)))
    );

    ui.apply_event(Event::RoomCallsChanged {
        room: bob_room(),
        members: vec![
            fixtures::call_member("bob", "Bob"),
            fixtures::call_member("carol", "Carol"),
        ],
    });
    settle(&ui, &mut sim);
    assert_eq!(
        row_value(&sim, "Bob").as_deref(),
        Some("2 unread, in a call, 2 people")
    );

    ui.apply_event(Event::RoomCallsChanged {
        room: bob_room(),
        members: vec![],
    });
    settle(&ui, &mut sim);
    // Without a call the line under the name is the last message again.
    assert_eq!(
        row_value(&sim, "Bob"),
        Some(format!(
            "2 unread, Can you push the fix today?, {}",
            at(166)
        ))
    );
}

#[test]
fn a_denied_room_can_be_joined_again_after_its_summary_changes() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_call());
    open_bob(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, &calls::join(1));
    ui.apply_event(Event::CallState {
        room: bob_room(),
        state: CallPhase::Failed(
            "You are not allowed to do that".into(),
            gacast_core::CallFailure::Forbidden,
        ),
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, calls::LEAVE);
    assert!(disabled(&sim, &calls::join(1)));

    let rooms = ui.with_state(|s| s.rooms.clone());
    ui.apply_event(Event::RoomsChanged(ListDiff::Reset(rooms)));
    settle(&ui, &mut sim);
    assert!(!disabled(&sim, &calls::join(1)));
}

#[test]
fn a_room_where_the_user_lacks_power_starts_disabled_and_stays_so() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_call());
    let mut rooms = ui.with_state(|s| s.rooms.clone());
    for r in &mut rooms {
        if r.id == bob_room() {
            r.can_join_call = false;
        }
    }
    ui.apply_event(Event::RoomsChanged(ListDiff::Reset(rooms.clone())));
    open_bob(&ui, &mut sim);
    assert!(disabled(&sim, &calls::join(1)));
    assert!(mentions(
        &sim,
        "You don't have permission to start calls in this room."
    ));
    // A new summary of the room (an unread count, say) does not unlock it.
    ui.apply_event(Event::RoomsChanged(ListDiff::Reset(rooms)));
    settle(&ui, &mut sim);
    assert!(disabled(&sim, &calls::join(1)));
}

/// Where a button sits, in window coordinates.
fn rect_of(sim: &Simulator, name: &str) -> schnellui::scene::Rect {
    let id = sim.find(Role::Button, Some(name)).expect("the button");
    sim.app().scene().layout(id).expect("a layout").rect
}

#[test]
fn the_call_bar_sits_at_the_bottom_of_the_list_column_at_its_full_width() {
    use gacast_ui::theme::size;
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_in_call());
    open_bob(&ui, &mut sim);
    // With the call's room open its card has the controls, and the dock keeps the microphone
    // and Leave: the window has two Leaves, the card's and the dock's.
    let leaves = button_names(&sim)
        .iter()
        .filter(|n| *n == calls::LEAVE)
        .count();
    assert_eq!(leaves, 2, "{:?}", button_names(&sim));
    // In another room the bar has them.
    click(&ui, &mut sim, Role::Button, "Carol");
    // The bar is a named group, so its own rect is what is measured, not the constants.
    let bar_id = sim
        .find(Role::Group, Some(calls::BAR))
        .expect("the call bar");
    let bar = sim.app().scene().layout(bar_id).expect("a layout").rect;
    let leave = rect_of(&sim, calls::LEAVE);
    let mute = rect_of(&sim, calls::UNMUTE);
    let row = rect_of(&sim, "Bob");
    // Not in the rail: right of it, inside the list column, as wide as the column's content and
    // starting where a room row does. The rows are narrower by the strip the list keeps for
    // its scrollbar.
    assert!(bar.x >= size::sidebar(), "{bar:?}");
    assert!(
        bar.x + bar.width <= size::sidebar() + size::room_list(),
        "{bar:?}"
    );
    assert!(
        (bar.width - gacast_ui::theme::room_row()).abs() < 1.0,
        "{bar:?}"
    );
    assert!(
        (row.width - gacast_ui::theme::room_list_row()).abs() < 1.0,
        "{row:?}"
    );
    assert!((bar.x - row.x).abs() < 1.0, "{bar:?} next to {row:?}");
    // The buttons sit inside the bar. Leave ends the state line, a row over the toggles, so a
    // slip off Share does not end the call.
    for button in [leave, mute] {
        assert!(button.x >= bar.x, "{button:?} in {bar:?}");
        assert!(
            button.x + button.width <= bar.x + bar.width,
            "{button:?} in {bar:?}"
        );
        assert!(button.y >= bar.y && button.y + button.height <= bar.y + bar.height);
    }
    assert!(leave.y + leave.height <= mute.y, "{mute:?} {leave:?}");
    assert!(leave.x > mute.x);
    // Below the rooms, at the bottom of the column.
    assert!(bar.y > row.y + row.height, "{bar:?} under {row:?}");
    // The room's row says three people are in its call.
    let row_value = flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some("Bob"))
        .and_then(|n| n.value.clone());
    assert!(row_value.is_some_and(|v| v.to_lowercase().contains("in a call, 3 people")));
}

#[test]
fn the_call_bar_stays_on_screens_without_a_list() {
    use gacast_ui::theme::size;
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_call());
    click(&ui, &mut sim, Role::Button, "Profile");
    assert!(!has_button(&sim, calls::LEAVE));
    // The call starts while the user is on Profile: the bar appears in the list column.
    ui.dispatch(Command::JoinCall { room: bob_room() });
    ui.apply_event(Event::CallState {
        room: bob_room(),
        state: CallPhase::Connected,
    });
    settle(&ui, &mut sim);
    assert!(has_button(&sim, calls::LEAVE));
    let leave = rect_of(&sim, calls::LEAVE);
    assert!(leave.x >= size::sidebar(), "{leave:?}");
    // One column holds the settings tabs and the bar: the tabs stand over it, and the pane
    // has no tab list of its own.
    assert_eq!(tab_lists(&sim), 1);
    let general = tab_rect(&sim, gacast_ui::SettingsTab::General.label());
    assert!(
        general.x < leave.x && general.y + general.height < leave.y,
        "{general:?} {leave:?}"
    );
    assert!(
        general.width >= gacast_ui::theme::tab_in_list() - 1.0,
        "{general:?}"
    );
    sink.clear();
    click(&ui, &mut sim, Role::Button, calls::LEAVE);
    assert_eq!(sink.commands(), vec![Command::LeaveCall]);
    // The call ends: the bar goes and the tabs go back into the pane, still one list.
    settle(&ui, &mut sim);
    assert!(!has_button(&sim, calls::LEAVE));
    assert_eq!(tab_lists(&sim), 1);
    let general = tab_rect(&sim, gacast_ui::SettingsTab::General.label());
    assert!(
        general.width < gacast_ui::theme::tab_in_list(),
        "{general:?}"
    );
}

fn tab_lists(sim: &Simulator) -> usize {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "tab_list" && n.name.as_deref() == Some("Settings"))
        .count()
}

fn tab_rect(sim: &Simulator, name: &str) -> schnellui::scene::Rect {
    let id = sim.find(Role::Tab, Some(name)).expect("the tab");
    sim.app().scene().layout(id).expect("a layout").rect
}

fn switch_on(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "switch" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no switch {name:?}"))
        .state
        .iter()
        .any(|s| s == "checked")
}

#[test]
fn the_three_microphone_switches_send_their_commands_and_show_the_backend() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_audio_probing());
    open_audio(&ui, &mut sim);
    sink.clear();
    // On by default, and the backend is not known yet.
    for name in [
        calls::NOISE_SUPPRESSION,
        calls::ECHO_CANCELLATION,
        calls::GAIN_CONTROL,
    ] {
        assert!(switch_on(&sim, name), "{name} should start on");
    }
    assert!(mentions(&sim, calls::BACKEND_UNKNOWN));

    click(&ui, &mut sim, Role::Switch, calls::NOISE_SUPPRESSION);
    click(&ui, &mut sim, Role::Switch, calls::ECHO_CANCELLATION);
    click(&ui, &mut sim, Role::Switch, calls::GAIN_CONTROL);
    assert_eq!(
        sink.commands(),
        vec![
            Command::SetNoiseSuppression(false),
            Command::SetEchoCancellation(false),
            Command::SetGainControl(false),
        ]
    );
    for name in [
        calls::NOISE_SUPPRESSION,
        calls::ECHO_CANCELLATION,
        calls::GAIN_CONTROL,
    ] {
        assert!(
            !switch_on(&sim, name),
            "{name} should be off after the click"
        );
    }

    click(&ui, &mut sim, Role::Switch, calls::NOISE_SUPPRESSION);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SetNoiseSuppression(true))
    );
    assert!(switch_on(&sim, calls::NOISE_SUPPRESSION));

    ui.apply_event(Event::DenoiseBackend("the CPU".into()));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, &calls::backend("the CPU")));
    assert!(!mentions(&sim, calls::BACKEND_UNKNOWN));
    // The backend arriving does not flip a switch.
    assert!(switch_on(&sim, calls::NOISE_SUPPRESSION));
    assert!(!switch_on(&sim, calls::GAIN_CONTROL));
}

#[test]
fn the_noise_device_picker_sends_the_choice_and_says_why_the_cpu_runs() {
    use gacast_core::{DenoiseDevice, GpuDevice, GpuKind};
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_denoise_device());
    open_audio(&ui, &mut sim);
    sink.clear();
    // The saved GPU stays chosen while the CPU runs. Its row says it is not in use, the
    // reason is in words under the list, and no second line repeats what runs.
    assert!(!mentions(&sim, &calls::backend("the CPU")));
    assert!(mentions(&sim, "(too slow, falls back to the CPU)"));
    assert!(!mentions(&sim, "(in use)"));
    assert!(mentions(
        &sim,
        "Intel UHD 770 is too slow for live noise suppression. Choose Automatic or another device."
    ));
    let nvidia = GpuDevice {
        name: "NVIDIA GeForce RTX 4070".into(),
        kind: GpuKind::Dedicated,
    };
    // The saved GPU is the checked radio.
    assert!(radio_checked(
        &sim,
        &calls::denoise_choice("Intel UHD 770 (integrated)")
    ));
    click(&ui, &mut sim, Role::Radio, &calls::denoise_choice("CPU"));
    click(
        &ui,
        &mut sim,
        Role::Radio,
        &calls::denoise_choice(&calls::gpu(&ui, &nvidia)),
    );
    click(
        &ui,
        &mut sim,
        Role::Radio,
        &calls::denoise_choice("Automatic"),
    );
    assert_eq!(
        sink.commands(),
        vec![
            Command::SetDenoiseDevice(DenoiseDevice::Cpu),
            Command::SetDenoiseDevice(DenoiseDevice::Gpu(nvidia)),
            Command::SetDenoiseDevice(DenoiseDevice::Automatic),
        ]
    );
}

#[test]
fn a_saved_gpu_that_is_missing_shows_as_chosen_and_not_found() {
    use gacast_core::{GpuDevice, GpuKind};
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_missing_denoise_device());
    open_audio(&ui, &mut sim);
    let arc = GpuDevice {
        name: "Intel Arc B580".into(),
        kind: GpuKind::Dedicated,
    };
    // The saved card is a checked radio and says it was not found. The probed card does not.
    let saved = calls::denoise_choice(&calls::gpu(&ui, &arc));
    assert!(radio_checked(&sim, &saved));
    assert_eq!(count_named(&sim, calls::NOT_FOUND), 1);
    // Choosing the CPU moves the check, and the missing card goes.
    click(&ui, &mut sim, Role::Radio, &calls::denoise_choice("CPU"));
    assert_eq!(count_named(&sim, calls::NOT_FOUND), 0);
    assert!(radio_checked(&sim, &calls::denoise_choice("CPU")));
    assert!(!has_radio(&sim, &saved));
}

#[test]
fn a_saved_gpu_shows_as_not_found_before_the_first_probe() {
    use gacast_core::{AudioSettings, DenoiseDevice, GpuDevice, GpuKind};
    let _guard = serial();
    let mut core = fixtures::signed_in_with_audio();
    core.apply(Event::AudioDevices(AudioSettings {
        denoise_device: DenoiseDevice::Gpu(GpuDevice {
            name: "Intel Arc B580".into(),
            kind: GpuKind::Dedicated,
        }),
        ..AudioSettings::default()
    }));
    let (ui, mut sim, _) = start(core);
    open_audio(&ui, &mut sim);
    assert_eq!(count_named(&sim, calls::NOT_FOUND), 1);
    let saved = calls::denoise_choice("Intel Arc B580 (dedicated)");
    assert!(radio_checked(&sim, &saved));
    // The probe lists it: the note goes, the radio stays checked.
    ui.apply_event(Event::DenoiseDevices(vec![GpuDevice {
        name: "Intel Arc B580".into(),
        kind: GpuKind::Dedicated,
    }]));
    settle(&ui, &mut sim);
    assert_eq!(count_named(&sim, calls::NOT_FOUND), 0);
    assert!(radio_checked(&sim, &saved));
}

/// Our other device is a participant like any other: the Mute button marks this device's row,
/// not the row of Alice's phone.
#[test]
fn muting_marks_this_device_and_not_our_other_device() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_in_call());
    ui.apply_event(Event::SessionsChanged(vec![gacast_core::Session {
        device_id: "DEVICE".to_owned(),
        display_name: None,
        this_session: true,
        verified: true,
        last_seen_ts: None,
    }]));
    let phone = gacast_core::CallParticipant {
        device: "PHONE".to_owned(),
        ..fixtures::participant("alice", "Alice", false, false, true)
    };
    ui.apply_event(Event::CallParticipants {
        room: bob_room(),
        participants: vec![
            fixtures::participant("alice", "Alice", false, true, true),
            phone,
            fixtures::participant("bob", "Bob", false, false, true),
        ],
    });
    open_bob(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, calls::UNMUTE);
    assert_eq!(count_marks(&sim, calls::MUTED), 0);
    click(&ui, &mut sim, Role::Button, calls::MUTE);
    assert_eq!(count_marks(&sim, calls::MUTED), 1, "this device only");
}

/// The tints of the icons on the microphone control, in paint order: the microphone glyph,
/// one fill per step of the level, then the green glyph that lies on the plain one.
fn mic_icon_tints(sim: &Simulator, control: &str) -> Vec<schnellui::scene::Color> {
    let mute = rect_of(sim, control);
    let scene = sim.app().scene();
    scene
        .preorder()
        .filter(|id| {
            scene.layout(*id).is_some_and(|l| {
                let r = l.rect;
                r.x >= mute.x
                    && r.x + r.width <= mute.x + mute.width
                    && r.y >= mute.y
                    && r.y + r.height <= mute.y + mute.height
            })
        })
        .filter_map(|id| scene.paint(id))
        .flat_map(|p| p.primitives.iter())
        .filter_map(|p| match p {
            schnellui::scene::Primitive::ImageQuad { tint, .. } => Some(*tint),
            _ => None,
        })
        .collect()
}

/// The step the microphone glyph is filled to, and the fill's color. None when it is empty.
fn mic_fill(sim: &Simulator) -> Option<(u8, schnellui::scene::Color)> {
    let tints = mic_icon_tints(sim, calls::MUTE);
    let steps = usize::from(gacast_ui::theme::MIC_FILL_STEPS);
    assert_eq!(
        tints.len(),
        2 + steps,
        "the glyph, one fill per step and the speaking glyph"
    );
    let lit: Vec<_> = tints[1..=steps]
        .iter()
        .enumerate()
        .filter(|(_, c)| c.a > 0)
        .collect();
    assert!(lit.len() <= 1, "one fill at a time: {lit:?}");
    lit.first().map(|(i, c)| (*i as u8 + 1, **c))
}

/// Whether the green glyph on the microphone control shows: only while the user speaks.
fn mic_glyph_speaks(sim: &Simulator) -> bool {
    let tints = mic_icon_tints(sim, calls::MUTE);
    tints.last().is_some_and(|c| c.a > 0)
}

#[test]
fn the_microphone_control_fills_with_the_level_and_empties_when_muted() {
    use gacast_ui::theme::MIC_FILL_STEPS;
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_in_call());
    open_bob(&ui, &mut sim);
    // The fixture call has Alice muted: no level shows.
    assert!(!ui.shows_mic_level());
    assert_eq!(
        mic_icon_tints(&sim, calls::UNMUTE).len(),
        1,
        "a muted microphone has no fill"
    );
    click(&ui, &mut sim, Role::Button, calls::UNMUTE);
    settle(&ui, &mut sim);
    assert!(ui.shows_mic_level());
    assert_eq!(mic_fill(&sim), None, "silence fills nothing");

    // Half the level fills the microphone's head half way. Nothing is sent and the control
    // is the same button.
    sink.clear();
    let before = sim.find(Role::Button, Some(calls::MUTE)).expect("mute");
    ui.set_mic_level(50, true);
    settle(&ui, &mut sim);
    let (step, speech) = mic_fill(&sim).expect("a fill");
    assert_eq!(step, MIC_FILL_STEPS / 2);
    assert!(mic_glyph_speaks(&sim), "speech turns the glyph green");
    // Sound under the speaking threshold fills in another color than speech.
    ui.set_mic_level(50, false);
    settle(&ui, &mut sim);
    let (_, sound) = mic_fill(&sim).expect("a fill");
    assert_ne!(sound, speech);
    assert!(!mic_glyph_speaks(&sim), "sound alone keeps the glyph plain");
    ui.set_mic_level(100, true);
    settle(&ui, &mut sim);
    assert_eq!(mic_fill(&sim), Some((MIC_FILL_STEPS, speech)));
    assert_eq!(sim.find(Role::Button, Some(calls::MUTE)).ok(), Some(before));
    assert!(sink.commands().is_empty());

    ui.set_mic_level(0, false);
    settle(&ui, &mut sim);
    assert_eq!(mic_fill(&sim), None);
}

#[test]
fn the_noise_device_picker_names_the_gpu_kind_in_german() {
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_with_denoise_device());
    // Open the tab by its English name, then switch the language live.
    open_audio(&ui, &mut sim);
    ui.set_language(gacast_ui::Language::De, None);
    settle(&ui, &mut sim);
    assert!(has_radio(
        &sim,
        "Rauschunterdrückung auf Intel UHD 770 (integriert) ausführen"
    ));
    // The chosen GPU does not run: its row says so in place of its kind.
    assert!(mentions(&sim, "(zu langsam, weicht auf die CPU aus)"));
    assert!(mentions(&sim, "Dedizierte GPU"));
    let tree = sim.tree();
    let nodes = flatten(&tree);
    let english = nodes.iter().find(|n| {
        [n.name.as_deref(), n.value.as_deref()]
            .into_iter()
            .flatten()
            .any(|t| t.contains("integrated") || t.contains("dedicated"))
    });
    assert!(english.is_none(), "English GPU kind in {english:?}");
}

fn radio_on(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "radio" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no radio {name:?}"))
        .state
        .iter()
        .any(|s| s == "checked")
}

fn has_slider(sim: &Simulator, name: &str) -> bool {
    sim.find(Role::Slider, Some(name)).is_ok()
}

/// The voice gate starts off with no sliders. Manual shows both, Automatic only the release,
/// and the arrow keys move a slider by one step.
#[test]
fn the_voice_gate_picks_a_mode_and_its_sliders_follow() {
    use gacast_core::{VoiceGate, VoiceGateMode};
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_audio_probing());
    open_audio(&ui, &mut sim);
    sink.clear();
    let (off, auto, manual) = (
        calls::gate_choice("Off"),
        calls::gate_choice("Automatic"),
        calls::gate_choice("Manual"),
    );
    assert!(radio_on(&sim, &off));
    assert!(!has_slider(&sim, calls::GATE_THRESHOLD));
    assert!(!has_slider(&sim, calls::GATE_RELEASE));

    click(&ui, &mut sim, Role::Radio, &manual);
    let manual_gate = VoiceGate {
        mode: VoiceGateMode::Manual,
        ..VoiceGate::default()
    };
    assert_eq!(sink.commands(), vec![Command::SetVoiceGate(manual_gate)]);
    assert!(radio_on(&sim, &manual));
    assert!(has_slider(&sim, calls::GATE_THRESHOLD));
    assert!(has_slider(&sim, calls::GATE_RELEASE));
    assert!(mentions(&sim, "\u{2212}40 dB"));
    assert!(mentions(&sim, "250 ms"));

    sink.clear();
    sim.focus(Role::Slider, Some(calls::GATE_THRESHOLD))
        .expect("focus the threshold");
    sim.key(schnellui::UiKey::Right {
        shift: false,
        ctrl: false,
    });
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::SetVoiceGate(VoiceGate {
            threshold_db: -39,
            ..manual_gate
        })]
    );
    assert!(mentions(&sim, "\u{2212}39 dB"));

    sink.clear();
    click(&ui, &mut sim, Role::Radio, &auto);
    assert_eq!(
        sink.commands(),
        vec![Command::SetVoiceGate(VoiceGate {
            mode: VoiceGateMode::Automatic,
            threshold_db: -39,
            ..VoiceGate::default()
        })]
    );
    assert!(!has_slider(&sim, calls::GATE_THRESHOLD));
    assert!(has_slider(&sim, calls::GATE_RELEASE));
}

#[test]
fn the_microphone_test_shows_the_meter_until_the_page_closes() {
    use gacast_core::{MicMeter, MicTestPhase};
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_audio());
    open_audio(&ui, &mut sim);
    assert!(has_button(&sim, calls::TEST_MIC));
    assert!(
        !mentions(&sim, calls::METER_INPUT),
        "no meter before the test"
    );
    assert!(!ui.shows_mic_meter());
    sink.clear();

    click(&ui, &mut sim, Role::Button, calls::TEST_MIC);
    assert_eq!(sink.commands(), vec![Command::TestMicrophone(true)]);
    assert!(has_button(&sim, calls::STOP_TEST));
    assert!(mentions(&sim, calls::METER_INPUT));
    assert!(mentions(&sim, calls::METER_OUTPUT));
    assert!(ui.shows_mic_meter(), "the host draws while the meter shows");
    assert!(
        mentions(&sim, "Say something"),
        "the replay waits for speech"
    );

    // The levels move the bars without a rebuild, and nothing is sent.
    sink.clear();
    let stop = sim
        .find(Role::Button, Some(calls::STOP_TEST))
        .expect("stop");
    ui.set_mic_meter(MicMeter {
        input: 70,
        voice: 60,
        output: 55,
        open: true,
        opens_at: None,
        replay: Some(MicTestPhase::Recording),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Stop talking to hear yourself played back"));
    assert_eq!(
        sim.find(Role::Button, Some(calls::STOP_TEST)).ok(),
        Some(stop)
    );
    assert!(sink.commands().is_empty());

    // Leaving the tab ends the test: nothing shows the meter any more.
    open_tab(&ui, &mut sim, gacast_ui::SettingsTab::General);
    assert_eq!(sink.commands(), vec![Command::TestMicrophone(false)]);
    assert!(!ui.shows_mic_meter());
}

#[test]
fn the_gate_meter_says_whether_the_voice_goes_out() {
    use gacast_core::{MicMeter, VoiceGate, VoiceGateMode};
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_audio());
    open_audio(&ui, &mut sim);
    ui.dispatch(Command::SetVoiceGate(VoiceGate {
        mode: VoiceGateMode::Manual,
        ..VoiceGate::default()
    }));
    settle(&ui, &mut sim);
    // Without a test there is nothing to show yet, only how to get it.
    assert!(!mentions(&sim, calls::METER_GATE));
    assert!(mentions(&sim, "Test your microphone above"));

    click(&ui, &mut sim, Role::Button, calls::TEST_MIC);
    assert!(mentions(&sim, calls::METER_GATE));
    let meter = |open| MicMeter {
        input: 50,
        voice: 40,
        output: if open { 40 } else { 0 },
        open,
        opens_at: Some(42),
        replay: None,
    };
    ui.set_mic_meter(meter(false));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Closed"));
    ui.set_mic_meter(meter(true));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Open"));
    assert!(!mentions(&sim, "Closed"));

    // Off, the gate has no meter of its own.
    click(&ui, &mut sim, Role::Radio, &calls::gate_choice("Off"));
    assert!(!mentions(&sim, calls::METER_GATE));
}

#[test]
fn in_a_call_the_meter_shows_the_call_and_offers_no_test() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_in_call());
    open_audio(&ui, &mut sim);
    assert!(!has_button(&sim, calls::TEST_MIC));
    assert!(mentions(&sim, calls::METER_INPUT));
    assert!(mentions(
        &sim,
        "Your call is currently using the microphone"
    ));
    assert!(ui.shows_mic_meter());
}

/// Opens the volume menu of the tile named `menu`, as a right click does.
fn open_volume_menu(ui: &Ui, sim: &mut Simulator, menu: &str) {
    sim.action(
        schnellui::accesskit_action::Action::ShowContextMenu,
        Role::Group,
        Some(menu),
        None,
    )
    .unwrap_or_else(|e| panic!("menu {menu:?}: {e}"));
    settle(ui, sim);
}

/// Moves the slider named `slider` of the open volume menu to `percent`, as a screen reader
/// or a drag does.
fn slide_volume(sim: &mut Simulator, slider: &str, percent: u16) {
    sim.action(
        schnellui::accesskit_action::Action::SetValue,
        Role::Slider,
        Some(slider),
        Some(schnellui::accesskit_action::ActionData::Value(
            percent.to_string().into(),
        )),
    )
    .unwrap_or_else(|e| panic!("slider {slider:?}: {e}"));
}

#[test]
fn a_right_click_on_a_tile_sets_the_persons_volume_with_a_slider() {
    use gacast_core::{CallAudio, Volume};
    use gacast_ui::names::call_volume as volume;
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_in_call());
    open_bob(&ui, &mut sim);
    let bob = fixtures::user_id("bob");
    open_volume_menu(&ui, &mut sim, &volume::menu("Bob"));
    // One slider for Bob at 100% and his mute row. The way back shows once he is changed.
    // The heading with the level is only painted: menu headings have no accessible node.
    let sliders = sim.names(Role::Slider);
    assert_eq!(sliders, vec![volume::slider("Bob")]);
    let at = sim
        .find(Role::Slider, Some(&volume::slider("Bob")))
        .unwrap();
    assert_eq!(
        sim.app().scene().a11y(at).unwrap().value.as_deref(),
        Some("100")
    );
    let rows = sim.names(Role::MenuItem);
    assert_eq!(rows, vec![volume::MUTE.to_owned()]);
    sink.clear();
    // The slider sets Bob, and the menu stays open on it for the next move.
    slide_volume(&mut sim, &volume::slider("Bob"), 70);
    settle(&ui, &mut sim);
    let quieter = Volume {
        percent: 70,
        ..Volume::default()
    };
    assert_eq!(
        sink.commands(),
        vec![Command::SetCallVolume {
            user: bob.clone(),
            audio: CallAudio::Person,
            volume: quieter,
        }]
    );
    assert_eq!(
        ui.with_state(|s| s.call_volume(&bob, CallAudio::Person)),
        quieter
    );
    assert!(
        sim.find(Role::Menu, Some(&volume::menu("Bob"))).is_ok(),
        "the move closed the menu"
    );
    let at = sim
        .find(Role::Slider, Some(&volume::slider("Bob")))
        .unwrap();
    assert_eq!(
        sim.app().scene().a11y(at).unwrap().value.as_deref(),
        Some("70")
    );
    // The tile says so under the name.
    assert!(mentions(&sim, &volume::marker(70)));
    // A move on past the end stops there.
    slide_volume(&mut sim, &volume::slider("Bob"), 500);
    settle(&ui, &mut sim);
    let loudest = Volume {
        percent: Volume::MAX_PERCENT,
        ..Volume::default()
    };
    assert_eq!(
        ui.with_state(|s| s.call_volume(&bob, CallAudio::Person)),
        loudest
    );
    slide_volume(&mut sim, &volume::slider("Bob"), 70);
    settle(&ui, &mut sim);

    // Muting keeps the level, and the mark says muted.
    sink.clear();
    sim.click(Role::MenuItem, Some(volume::MUTE)).unwrap();
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::SetCallVolume {
            user: bob.clone(),
            audio: CallAudio::Person,
            volume: quieter.with_muted(true),
        }]
    );
    assert!(mentions(&sim, volume::MUTED));

    // Back to 100% puts him back.
    open_volume_menu(&ui, &mut sim, &volume::menu("Bob"));
    sim.click(Role::MenuItem, Some(volume::RESET)).unwrap();
    settle(&ui, &mut sim);
    assert!(ui.with_state(|s| s.call_volumes.is_empty()));
    assert!(!mentions(&sim, volume::MUTED));
}

#[test]
fn our_own_tile_has_no_volume_menu() {
    use gacast_ui::names::call_volume as volume;
    let _guard = serial();
    let (ui, mut sim, _) = start(fixtures::signed_in_in_call());
    open_bob(&ui, &mut sim);
    assert!(sim.find(Role::Group, Some(&volume::menu("Bob"))).is_ok());
    assert!(sim.find(Role::Group, Some(&volume::menu("Carol"))).is_ok());
    assert!(sim.find(Role::Group, Some(&volume::menu("Alice"))).is_err());
}
