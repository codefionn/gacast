//! The verification panel: a docked region on the right. It covers nothing, traps nothing, and
//! closing it cancels the flow.

mod common;

use common::{button_names, click, mentions, serial, settle, start};
use gacast_core::{
    Command, Event, ListDiff, PendingOp, Selection, Verification, VerificationPhase,
};
use gacast_ui::theme::size;
use gacast_ui::{RecordingSink, SettingsTab, Ui, fixtures, names};
use schnellui::UiKey;
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

const MESSAGE: &str = "Did the new Synapse image come up";

fn emoji_flow() -> Verification {
    fixtures::self_flow(
        true,
        VerificationPhase::Sas {
            emoji: fixtures::emoji(),
        },
    )
}

/// The room `help` is open with its messages.
fn open_room() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::messages()),
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

/// Accepts an incoming request, which opens the panel, then the other side's answer arrives.
fn accept(ui: &Ui, sim: &mut Simulator, sink: &RecordingSink, flow: Verification) {
    ui.apply_event(Event::VerificationChanged(Some(Verification {
        phase: VerificationPhase::Requested,
        ..flow.clone()
    })));
    ui.dispatch(Command::AcceptVerification);
    ui.apply_event(Event::VerificationChanged(Some(flow)));
    sink.clear();
    settle(ui, sim);
}

fn panel(sim: &Simulator) -> bool {
    sim.find(Role::Group, Some(names::trust::PANEL)).is_ok()
}

fn focused_name(sim: &Simulator) -> Option<String> {
    sim.focused().and_then(|n| n.name)
}

/// The names of the controls in the panel while the emoji show.
fn panel_controls() -> [&'static str; 4] {
    [
        names::trust::CLOSE_PANEL,
        names::trust::MISMATCH,
        names::trust::MATCH,
        names::trust::CANCEL_FLOW,
    ]
}

fn press(ui: &Ui, sim: &mut Simulator, key: UiKey<'_>) {
    sim.key(key);
    settle(ui, sim);
}

#[test]
fn the_flow_adds_no_overlay_and_the_room_stays_usable() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    // Wide enough for the list, the room and the panel side by side.
    sim.resize(1280.0, 700.0);
    settle(&ui, &mut sim);
    accept(&ui, &mut sim, &sink, emoji_flow());
    assert!(panel(&sim));
    // Nothing covers the window: no dialog, and the timeline and the lists are in the tree.
    assert!(sim.find(Role::Dialog, None).is_err());
    assert!(mentions(&sim, MESSAGE));
    for room in ["general", "help", "async-wg"] {
        assert!(button_names(&sim).contains(&room.to_owned()), "{room}");
    }

    // The pointer works on the room list while the flow runs.
    click(&ui, &mut sim, Role::Button, "general");
    assert!(
        sink.commands()
            .contains(&Command::SelectRoom(fixtures::room_id("general")))
    );
    assert!(ui.with_state(|s| s.selection == Selection::Room(fixtures::room_id("general"))));
    // The flow and its panel are still there.
    assert!(panel(&sim));
    assert!(sim.find(Role::Dialog, None).is_err());
    click(&ui, &mut sim, Role::Button, "help");

    // The keyboard works in the composer.
    sim.focus(Role::MultilineTextInput, Some(names::composer::INPUT))
        .expect("the composer takes focus");
    assert_eq!(focused_name(&sim).as_deref(), Some(names::composer::INPUT));
    sim.type_text("hello");
    settle(&ui, &mut sim);
    assert_eq!(
        sim.value(Role::MultilineTextInput, Some(names::composer::INPUT))
            .as_deref(),
        Some("hello"),
        "typing reaches the composer"
    );
    assert!(panel(&sim));
}

#[test]
fn the_panel_is_a_labelled_region_tab_reaches_and_escape_leaves() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    // Wide enough for the list to stay beside the room and the panel.
    sim.resize(1280.0, 700.0);
    settle(&ui, &mut sim);
    sim.focus(Role::Button, Some("general")).unwrap();
    accept(&ui, &mut sim, &sink, emoji_flow());
    // A group with a name: a region a screen reader announces.
    let tree = sim.tree();
    let region = common::flatten(&tree)
        .into_iter()
        .find(|n| n.role == "group" && n.name.as_deref() == Some(names::trust::PANEL))
        .expect("the panel is a labelled group");
    assert!(!region.children.is_empty());
    // It took the keyboard when it appeared.
    let name = focused_name(&sim).expect("something has focus");
    assert!(panel_controls().contains(&name.as_str()), "{name}");

    // Escape inside it goes back to where the keyboard was, and the panel stays.
    press(&ui, &mut sim, UiKey::Escape);
    assert_eq!(focused_name(&sim).as_deref(), Some("general"));
    assert!(panel(&sim));
    assert!(ui.with_state(|s| s.side_panel.is_some() && s.trust.verification.is_some()));
    // Escape outside it does nothing to the flow.
    press(&ui, &mut sim, UiKey::Escape);
    assert!(panel(&sim));

    // Tab reaches it from the composer: nothing traps the keyboard in the room.
    sim.focus(Role::MultilineTextInput, Some(names::composer::INPUT))
        .unwrap();
    let mut reached = false;
    for _ in 0..60 {
        press(&ui, &mut sim, UiKey::Tab { shift: false });
        if focused_name(&sim).is_some_and(|n| panel_controls().contains(&n.as_str())) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached the panel");
    // And Tab goes on out of it again.
    let mut left = false;
    for _ in 0..60 {
        press(&ui, &mut sim, UiKey::Tab { shift: false });
        if focused_name(&sim).is_some_and(|n| !panel_controls().contains(&n.as_str())) {
            left = true;
            break;
        }
    }
    assert!(left, "Tab stayed in the panel");
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());
}

#[test]
fn closing_the_panel_cancels_the_flow() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    accept(&ui, &mut sim, &sink, emoji_flow());
    click(&ui, &mut sim, Role::Button, names::trust::CLOSE_PANEL);
    assert_eq!(sink.commands(), vec![Command::CancelVerification]);
    assert!(!panel(&sim));
    assert!(ui.with_state(|s| s.side_panel.is_none()));
    // The room is as it was, and the end the adapter reports leaves nothing on screen.
    assert!(mentions(&sim, MESSAGE));
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        true,
        VerificationPhase::Cancelled(common::raw("You cancelled")),
    ))));
    settle(&ui, &mut sim);
    assert!(!panel(&sim));
    assert!(sim.find(Role::Dialog, None).is_err());
    assert!(ui.with_state(|s| s.trust.verification.is_none()));
    assert_eq!(
        sink.commands(),
        vec![Command::CancelVerification, Command::DismissVerification]
    );
}

#[test]
fn cancel_verification_keeps_the_panel_to_say_how_it_ended() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    accept(&ui, &mut sim, &sink, emoji_flow());
    click(&ui, &mut sim, Role::Button, names::trust::CANCEL_FLOW);
    assert_eq!(sink.commands(), vec![Command::CancelVerification]);
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        true,
        VerificationPhase::Cancelled(common::raw("You cancelled")),
    ))));
    settle(&ui, &mut sim);
    assert!(panel(&sim));
    assert!(mentions(&sim, "You cancelled"));
    click(&ui, &mut sim, Role::Button, names::trust::CLOSE_FLOW);
    assert!(!panel(&sim));
}

#[test]
fn done_closes_a_finished_flow() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    accept(&ui, &mut sim, &sink, emoji_flow());
    click(&ui, &mut sim, Role::Button, names::trust::MATCH);
    assert_eq!(sink.commands(), vec![Command::ConfirmSas]);
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        true,
        VerificationPhase::Done,
    ))));
    settle(&ui, &mut sim);
    assert!(panel(&sim));
    click(&ui, &mut sim, Role::Button, names::trust::DONE);
    assert!(!panel(&sim));
    assert!(ui.with_state(|s| s.trust.verification.is_none() && s.side_panel.is_none()));
    // Focus has somewhere to go: the room is there and usable.
    assert!(mentions(&sim, MESSAGE));
}

#[test]
fn a_verify_button_opens_the_panel_before_the_flow_exists() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_unverified());
    click(
        &ui,
        &mut sim,
        Role::Button,
        gacast_ui::names::sidebar::PROFILE,
    );
    click(&ui, &mut sim, Role::Tab, SettingsTab::Security.label());
    click(
        &ui,
        &mut sim,
        Role::Button,
        names::trust::VERIFY_WITH_SESSION,
    );
    assert_eq!(sink.commands(), vec![Command::RequestSelfVerification]);
    assert!(panel(&sim));
    assert!(sim.find(Role::Dialog, None).is_err());
    assert!(mentions(&sim, "Sending verification request"));
    // A request that fails takes its panel with it.
    ui.apply_event(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: Some(common::raw("No other session")),
    });
    settle(&ui, &mut sim);
    assert!(!panel(&sim));
}

#[test]
fn an_incoming_request_opens_no_panel_until_it_is_accepted() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        true,
        VerificationPhase::Requested,
    ))));
    settle(&ui, &mut sim);
    assert!(!panel(&sim));
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(1),
    );
    click(&ui, &mut sim, Role::Button, names::trust::ACCEPT);
    assert_eq!(sink.commands(), vec![Command::AcceptVerification]);
    assert!(panel(&sim));
    assert!(sim.find(Role::Dialog, None).is_err());
}

#[test]
fn below_720_px_the_panel_replaces_the_room_and_the_rail_stays() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    // Wide: the room and the panel side by side.
    accept(&ui, &mut sim, &sink, emoji_flow());
    assert!(mentions(&sim, MESSAGE));
    assert!(panel(&sim));

    sim.resize(640.0, 700.0);
    settle(&ui, &mut sim);
    assert!(panel(&sim));
    // The room is gone from the tree, the rail is not.
    assert!(!mentions(&sim, MESSAGE));
    assert!(
        sim.find(Role::MultilineTextInput, Some(names::composer::INPUT))
            .is_err()
    );
    for rail in [names::sidebar::PROFILE, "Rust Lang"] {
        assert!(button_names(&sim).contains(&rail.to_owned()), "{rail}");
    }
    let rail = rect(&sim, Role::Button, names::sidebar::PROFILE);
    let region = rect(&sim, Role::Group, names::trust::PANEL);
    assert!(region.x >= rail.x + rail.width, "{region:?} {rail:?}");
    assert!(region.x + region.width <= 640.5, "{region:?}");

    // Closing the panel gives the room back.
    click(&ui, &mut sim, Role::Button, names::trust::CLOSE_PANEL);
    assert!(!panel(&sim));
    assert!(mentions(&sim, MESSAGE));
    // And back to wide with a panel: both show again.
    sim.resize(1100.0, 700.0);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, MESSAGE));
}

fn rect(sim: &Simulator, role: Role, name: &str) -> schnellui::scene::Rect {
    let id = sim.find(role, Some(name)).unwrap();
    sim.app().scene().layout(id).unwrap().rect
}

#[test]
fn a_new_incoming_request_does_not_reuse_the_open_panel() {
    let _g = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_sessions());
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        false,
        VerificationPhase::Done,
    ))));
    ui.dispatch(Command::RequestSelfVerification);
    settle(&ui, &mut sim);
    assert!(panel(&sim));
    let mut other = fixtures::self_flow(true, VerificationPhase::Requested);
    other.id = "another-flow".into();
    ui.apply_event(Event::VerificationChanged(Some(other)));
    settle(&ui, &mut sim);
    assert!(!panel(&sim));
    assert!(!mentions(&sim, "Accepting the request"));
}

/// A window that cannot hold the rail, the list, the room and the panel side by side keeps the
/// list and the room as they are, and the panel lies over the room's right side. Below 720 px
/// the list and the room both give their place to the panel. The panel is never squeezed.
#[test]
fn the_list_steps_aside_first_and_then_the_room() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    accept(&ui, &mut sim, &sink, emoji_flow());
    let right_edge = |sim: &Simulator, width: f32| {
        let region = rect(sim, Role::Group, names::trust::PANEL);
        assert!(
            (region.x + region.width - width).abs() < 1.0,
            "{width}: {region:?} does not reach the right edge"
        );
        region
    };
    let controls_fit = |sim: &Simulator, width: f32| {
        for name in panel_controls() {
            let r = rect(sim, Role::Button, name);
            assert!(
                r.x >= 0.0 && r.x + r.width <= width + 0.5,
                "{width}: {name} {r:?}"
            );
        }
    };

    // From dock_beside everything fits: the rail, the list, a room of main_comfortable and
    // the panel (320).
    let all = size::dock_beside().ceil();
    let room_beside = gacast_ui::theme::room_beside().ceil();
    for width in [all, 1280.0] {
        sim.resize(width, 700.0);
        settle(&ui, &mut sim);
        assert!(mentions(&sim, MESSAGE), "{width}");
        let list = rect(&sim, Role::Button, "help");
        let composer = rect(&sim, Role::MultilineTextInput, names::composer::INPUT);
        let region = right_edge(&sim, width);
        assert!(composer.x >= list.x + list.width, "{width}: {composer:?}");
        assert!(
            composer.x + composer.width <= region.x + 0.5,
            "{width}: {composer:?} runs under {region:?}"
        );
        let dock = gacast_ui::theme::dock_for(width);
        assert!((region.width - dock).abs() < 1.0, "{width}: {region:?}");
    }

    // Under that the list steps aside, so the room keeps its width beside the panel.
    for width in [all - 1.0, 967.0, 848.0, room_beside] {
        sim.resize(width, 700.0);
        settle(&ui, &mut sim);
        assert!(mentions(&sim, MESSAGE), "{width}");
        assert!(sim.find(Role::Button, Some("help")).is_err(), "{width}");
        let rail = rect(&sim, Role::Button, names::sidebar::PROFILE);
        let composer = rect(&sim, Role::MultilineTextInput, names::composer::INPUT);
        let region = right_edge(&sim, width);
        assert!(composer.x >= rail.x + rail.width, "{width}: {composer:?}");
        assert!(
            composer.x + composer.width <= region.x + 0.5,
            "{width}: {composer:?} runs under {region:?}"
        );
        assert!(region.width >= 320.0 - 0.5, "{width}: {region:?}");
        controls_fit(&sim, width);
    }

    // Under room_beside the room goes too: the rail and the panel.
    for width in [room_beside - 1.0, 719.0, 644.0, 560.0, 480.0, 400.0] {
        sim.resize(width, 700.0);
        settle(&ui, &mut sim);
        assert!(!mentions(&sim, MESSAGE), "{width}");
        assert!(sim.find(Role::Button, Some("help")).is_err(), "{width}");
        let rail = rect(&sim, Role::Button, names::sidebar::PROFILE);
        let region = right_edge(&sim, width);
        assert!(region.x >= rail.x + rail.width, "{width}: {region:?}");
        assert!(region.width >= 300.0 - 0.5, "{width}: {region:?}");
        controls_fit(&sim, width);
    }

    // Everything comes back when the window grows.
    sim.resize(1280.0, 700.0);
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("help")).is_ok());
    assert!(mentions(&sim, MESSAGE));

    // The list beside the panel still takes the pointer.
    sim.resize(1280.0, 700.0);
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "general");
    assert!(ui.with_state(|s| s.selection == Selection::Room(fixtures::room_id("general"))));
    assert!(panel(&sim));
}

/// With a list selected and no room open, the list is what the user works in. It stays beside
/// the panel and the empty pane goes, so a click in the rail still shows its rooms.
#[test]
fn with_no_room_open_the_list_stays_beside_the_panel() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    accept(&ui, &mut sim, &sink, emoji_flow());

    for width in [967.0_f32, 848.0, 720.0, 644.0] {
        sim.resize(width, 700.0);
        settle(&ui, &mut sim);
        assert!(!mentions(&sim, "Welcome to gacast"), "{width}");
        let list = rect(&sim, Role::Button, "help");
        let region = rect(&sim, Role::Group, names::trust::PANEL);
        // The panel starts where the list column ends and reaches the right edge.
        assert!(region.x >= list.x + list.width, "{width}: {region:?}");
        assert!(
            region.x - (list.x + list.width) < 100.0,
            "{width}: {region:?}"
        );
        assert!(
            (region.x + region.width - width).abs() < 1.0,
            "{width}: {region:?}"
        );
        assert!(region.width >= 300.0 - 0.5, "{width}: {region:?}");
    }

    // Another server in the rail shows its rooms beside the panel.
    sim.resize(848.0, 700.0);
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Book Club");
    assert!(sim.find(Role::Button, Some("this-months-book")).is_ok());
    assert!(panel(&sim));

    // Under 644 the list cannot keep the panel at its minimum and goes too.
    sim.resize(600.0, 700.0);
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("this-months-book")).is_err());
    let region = rect(&sim, Role::Group, names::trust::PANEL);
    assert!(region.width >= 300.0 - 0.5, "{region:?}");

    // From 968 the main pane fits as well: the rooms of the space to pick from.
    sim.resize(968.0, 700.0);
    settle(&ui, &mut sim);
    assert!(
        sim.find(Role::ScrollView, Some("Rooms of Book Club"))
            .is_ok()
    );
    assert!(sim.find(Role::Button, Some("this-months-book")).is_ok());
}

// The message this device cannot read says so in its body, with no warning line under it.
const MESSAGE_TEXTS: [&str; 4] = [
    "Morning. Did the new Synapse image come up for you?",
    "Yes, pulled it an hour ago. Sliding sync works.",
    "Encrypted message. This device cannot read it yet.",
    "Pushed the fix. Tagging the release after lunch.",
];

#[test]
fn messages_wrap_inside_the_timeline_beside_the_panel() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    accept(&ui, &mut sim, &sink, emoji_flow());
    for width in [1048.0_f32, 1100.0, 1280.0] {
        sim.resize(width, 700.0);
        settle(&ui, &mut sim);
        let list = rect(&sim, Role::ScrollView, "Timeline");
        for text in MESSAGE_TEXTS {
            let r = rect(&sim, Role::Label, text);
            assert!(
                r.x + r.width <= list.x + list.width + 0.5,
                "{width}: {text:?} {r:?} runs past the list {list:?}"
            );
        }
    }
}

/// Accepting a notice by keyboard removes its card, and with it the control that had focus.
/// Escape in the panel still leaves it: it goes to the homeserver entry.
#[test]
fn escape_leaves_a_panel_opened_from_a_notice() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_notices());
    let unread = ui.with_state(|s| s.unread_notices());
    let entry = fixtures::homeserver_button_with(unread);
    sim.focus(Role::Button, Some(&entry)).unwrap();
    press(&ui, &mut sim, UiKey::Enter);
    sim.focus(Role::Button, Some(names::trust::ACCEPT)).unwrap();
    press(&ui, &mut sim, UiKey::Enter);
    assert!(panel(&sim));
    // The other side answers: the request is answered, so its card goes.
    ui.apply_event(Event::VerificationChanged(Some(emoji_flow())));
    settle(&ui, &mut sim);
    // The card is gone, and the keyboard is in the panel.
    assert!(sim.find(Role::Button, Some(names::trust::ACCEPT)).is_err());
    let name = focused_name(&sim).expect("something has focus");
    assert!(
        name == names::trust::CLOSE_PANEL || name == names::trust::CANCEL_FLOW,
        "{name}"
    );
    press(&ui, &mut sim, UiKey::Escape);
    let after = focused_name(&sim).expect("focus left the panel somewhere");
    assert!(
        !panel_controls().contains(&after.as_str()),
        "Escape left focus on {after}"
    );
    assert!(after.starts_with(&fixtures::homeserver_button()), "{after}");
    assert!(panel(&sim));
}

/// The Verify button is pressed by keyboard: the step before the flow exists has controls, so
/// the keyboard stays in the panel, and Close there cancels the flow that arrives.
#[test]
fn verify_by_keyboard_keeps_focus_in_the_panel_through_the_sending_step() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_unverified());
    click(
        &ui,
        &mut sim,
        Role::Button,
        gacast_ui::names::sidebar::PROFILE,
    );
    click(&ui, &mut sim, Role::Tab, SettingsTab::Security.label());
    sim.focus(Role::Button, Some(names::trust::VERIFY_WITH_SESSION))
        .unwrap();
    press(&ui, &mut sim, UiKey::Enter);
    assert_eq!(sink.commands(), vec![Command::RequestSelfVerification]);
    assert!(mentions(&sim, "Sending verification request"));
    let name = focused_name(&sim).expect("the keyboard is somewhere");
    assert!(
        name == names::trust::CLOSE_PANEL || name == names::trust::CANCEL_FLOW,
        "{name}"
    );
    // The step has both ways out.
    assert!(button_names(&sim).contains(&names::trust::CLOSE_PANEL.to_owned()));
    assert!(button_names(&sim).contains(&names::trust::CANCEL_FLOW.to_owned()));
    // The request goes through and the flow arrives: the keyboard is still in the panel.
    ui.apply_event(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: None,
    });
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        false,
        VerificationPhase::Requested,
    ))));
    settle(&ui, &mut sim);
    let name = focused_name(&sim).expect("the keyboard is somewhere");
    assert!(
        name == names::trust::CLOSE_PANEL || name == names::trust::CANCEL_FLOW,
        "{name}"
    );
}

#[test]
fn closing_while_the_request_is_sent_cancels_the_flow_that_arrives() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_unverified());
    ui.dispatch(Command::RequestSelfVerification);
    settle(&ui, &mut sim);
    assert!(panel(&sim));
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::trust::CANCEL_FLOW);
    assert!(!panel(&sim));
    // No flow exists yet, so the adapter is told to stop the waiting request.
    assert_eq!(sink.commands(), vec![Command::CancelVerification]);
    sink.clear();
    ui.apply_event(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: None,
    });
    ui.apply_event(Event::VerificationChanged(Some(fixtures::self_flow(
        false,
        VerificationPhase::Requested,
    ))));
    settle(&ui, &mut sim);
    assert!(!panel(&sim));
    assert!(
        ui.with_state(|s| s.trust.verification.is_some()),
        "the flow is there until its end arrives"
    );
    assert_eq!(sink.commands(), vec![Command::CancelVerification]);
}

/// The request card names the person by display name, with the user id in a muted line.
#[test]
fn the_request_card_uses_the_display_name_and_shows_the_id_below() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    ui.apply_event(Event::VerificationChanged(Some(fixtures::user_flow(
        true,
        VerificationPhase::Requested,
    ))));
    settle(&ui, &mut sim);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(1),
    );
    assert!(mentions(&sim, "Bob wants to verify"));
    assert!(mentions(&sim, "@bob:synapse.test"));
    assert!(!mentions(&sim, "@bob:synapse.test wants to verify"));
}

/// Below 720 px the main pane yields to the panel, so the Escape fallback is the rail.
#[test]
fn escape_from_a_panel_opened_by_keyboard_in_a_narrow_window_leaves_the_panel() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_unverified());
    sim.resize(640.0, 700.0);
    settle(&ui, &mut sim);
    click(
        &ui,
        &mut sim,
        Role::Button,
        gacast_ui::names::sidebar::PROFILE,
    );
    click(&ui, &mut sim, Role::Tab, SettingsTab::Security.label());
    sim.focus(Role::Button, Some(names::trust::VERIFY_WITH_SESSION))
        .unwrap();
    press(&ui, &mut sim, UiKey::Enter);
    assert!(panel(&sim));
    assert_eq!(
        focused_name(&sim).as_deref(),
        Some(names::trust::CLOSE_PANEL)
    );
    press(&ui, &mut sim, UiKey::Escape);
    let after = focused_name(&sim).unwrap_or_default();
    assert_ne!(after, names::trust::CLOSE_PANEL);
    assert!(!panel_controls().contains(&after.as_str()), "{after}");
    assert!(panel(&sim));
}
