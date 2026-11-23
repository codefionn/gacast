//! The home page: notice cards with their actions, and what the entry does.

mod common;

use common::{button_names, click, mentions, serial, settle, start};
use gacast_core::{Command, Event, Selection, VerificationPhase};
use gacast_ui::{SettingsTab, Ui, fixtures, names};
use schnellui::a11y::Role;
use schnellui::scene::Point;
use schnellui::testing::Simulator;

/// The home page of the fixture with one notice of every kind.
fn open_notices() -> (Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_notices());
    let unread = ui.with_state(|s| s.unread_notices());
    assert_eq!(unread, 6);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(unread),
    );
    (ui, sim, sink)
}

#[test]
fn an_empty_home_page_says_nothing_new() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    assert!(mentions(&sim, names::home::NOTIFICATIONS));
    assert!(mentions(&sim, names::home::NOTHING_NEW));
    assert!(mentions(&sim, names::home::ACCOUNTS));
}

#[test]
fn opening_the_page_marks_the_notices_read_and_new_ones_arrive_read() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_notices();
    assert_eq!(ui.with_state(|s| s.unread_notices()), 0);
    assert_eq!(ui.with_state(|s| s.active_notices().count()), 6);
    // A notice that comes while the page is open is read at once, and its card shows.
    ui.apply_event(gacast_core::Event::RoomsChanged(
        gacast_core::ListDiff::PushBack(fixtures::invited("late", "Latecomers", false, "Dana")),
    ));
    common::settle(&ui, &mut sim);
    assert_eq!(ui.with_state(|s| s.unread_notices()), 0);
    assert!(button_names(&sim).contains(&names::home::accept_invite("Latecomers")));
    assert!(
        sim.find(Role::Button, Some(&fixtures::homeserver_button()))
            .is_ok()
    );
}

#[test]
fn every_kind_has_a_card_with_its_actions() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_notices();
    let buttons = button_names(&sim);
    for want in [
        names::trust::ACCEPT.to_owned(),
        names::trust::DECLINE.to_owned(),
        names::home::accept_invite("rust-newcomers"),
        names::home::decline_invite("rust-newcomers"),
        names::home::withdraw("@bob:synapse.test"),
        names::home::verify_again("@bob:synapse.test"),
        names::home::verify_session().to_owned(),
        names::home::SET_UP_RECOVERY.to_owned(),
        fixtures::finished_verification_dismiss(),
    ] {
        assert!(buttons.contains(&want), "{want:?} in {buttons:?}");
    }
    // A verified user gets Withdraw, not OK.
    assert!(!buttons.contains(&names::home::ok("@bob:synapse.test")));
    assert!(mentions(&sim, "Verified your other session"));
    assert!(mentions(&sim, "rust-newcomers"));
    assert!(mentions(&sim, "Recovery is off"));
}

#[test]
fn card_actions_send_their_commands() {
    let _guard = serial();
    let room = fixtures::room_id("newcomers");
    let bob = fixtures::user_id("bob");
    for (name, want) in [
        (names::trust::ACCEPT.to_owned(), Command::AcceptVerification),
        (
            names::trust::DECLINE.to_owned(),
            Command::CancelVerification,
        ),
        (
            names::home::accept_invite("rust-newcomers"),
            Command::AcceptInvite { room: room.clone() },
        ),
        (
            names::home::withdraw("@bob:synapse.test"),
            Command::WithdrawVerification { user: bob.clone() },
        ),
        (
            names::home::verify_again("@bob:synapse.test"),
            Command::RequestUserVerification { user: bob.clone() },
        ),
        (
            names::home::verify_session().to_owned(),
            Command::RequestSelfVerification,
        ),
    ] {
        // Each press on a fresh page: a request or an answer changes what the next may do.
        let (ui, mut sim, sink) = open_notices();
        if matches!(
            want,
            Command::RequestUserVerification { .. } | Command::RequestSelfVerification
        ) {
            // One flow at a time: the incoming request would refuse a new one.
            ui.apply_event(gacast_core::Event::VerificationChanged(None));
            common::settle(&ui, &mut sim);
        }
        click(&ui, &mut sim, Role::Button, &name);
        assert_eq!(sink.commands(), vec![want], "{name}");
    }
}

#[test]
fn declining_an_invite_from_its_card_sends_decline() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_notices();
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::home::decline_invite("rust-newcomers"),
    );
    assert_eq!(
        sink.commands(),
        vec![Command::DeclineInvite {
            room: fixtures::room_id("newcomers")
        }]
    );
}

#[test]
fn ok_pins_a_new_identity_that_was_never_verified() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_spaces();
    core.dispatch(Command::SelectRoom(fixtures::room_id("dm-bob")));
    core.apply(gacast_core::Event::IdentityWarnings {
        room: fixtures::room_id("dm-bob"),
        users: vec![fixtures::user_id("bob")],
        was_verified: vec![],
    });
    let (ui, mut sim, sink) = start(core);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(1),
    );
    let ok = names::home::ok("@bob:synapse.test");
    assert!(!button_names(&sim).contains(&names::home::withdraw("@bob:synapse.test")));
    click(&ui, &mut sim, Role::Button, &ok);
    assert_eq!(
        sink.commands(),
        vec![Command::PinIdentity {
            user: fixtures::user_id("bob")
        }]
    );
}

#[test]
fn set_up_recovery_opens_the_security_tab() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_notices();
    click(&ui, &mut sim, Role::Button, names::home::SET_UP_RECOVERY);
    assert!(!ui.home_is_open());
    assert_eq!(ui.with_state(|s| s.selection.clone()), Selection::Profile);
    assert_eq!(ui.settings_tab(), SettingsTab::Security);
}

#[test]
fn dismiss_removes_only_the_finished_verification_and_keeps_the_flow() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_notices();
    let before = ui.with_state(|s| s.active_notices().count());
    let flow_before = ui.with_state(|s| s.trust.verification.clone());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::finished_verification_dismiss(),
    );
    assert_eq!(ui.with_state(|s| s.active_notices().count()), before - 1);
    assert!(!mentions(&sim, "Verified your other session"));
    assert_eq!(ui.with_state(|s| s.trust.verification.clone()), flow_before);
}

#[test]
fn a_notice_goes_when_its_action_is_no_longer_possible() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_notices();
    ui.apply_event(gacast_core::Event::VerificationChanged(None));
    ui.apply_event(gacast_core::Event::RoomsChanged(
        gacast_core::ListDiff::Clear,
    ));
    common::settle(&ui, &mut sim);
    let buttons = button_names(&sim);
    assert!(!buttons.contains(&names::trust::ACCEPT.to_owned()));
    assert!(!buttons.contains(&names::home::accept_invite("rust-newcomers")));
}

#[test]
fn a_pointer_press_on_the_entry_opens_the_page() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_two_notices());
    let name = fixtures::homeserver_button_with(2);
    let id = sim.find(Role::Button, Some(&name)).expect("entry");
    let rect = sim.app().scene().layout(id).expect("layout").rect;
    let centre = Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    };
    assert!(sim.click_at(centre));
    common::settle(&ui, &mut sim);
    assert!(ui.home_is_open());
    assert_eq!(ui.with_state(|s| s.unread_notices()), 0);
}

#[test]
fn the_rail_has_an_entry_for_every_other_account_and_a_click_switches() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_two_accounts());
    let other = names::sidebar::other_account("@carol:other.test", "other.test");
    let home = sim
        .find(Role::Button, Some(&fixtures::homeserver_button()))
        .expect("the home entry");
    let entry = sim.find(Role::Button, Some(&other)).expect("carol's entry");
    let dms = sim
        .find(Role::Button, Some(names::sidebar::DIRECT_MESSAGES))
        .expect("dms");
    let top = |id| sim.app().scene().layout(id).expect("layout").rect.y;
    // Under the home entry, above Direct messages.
    assert!(top(home) < top(entry) && top(entry) < top(dms));
    click(&ui, &mut sim, Role::Button, &other);
    match sink.commands().as_slice() {
        [Command::SwitchAccount(id)] => assert_eq!(id.as_str(), "@carol:other.test"),
        other => panic!("expected one SwitchAccount, got {other:?}"),
    }
    // Now alice is the other one.
    let alice = names::sidebar::other_account("@alice:synapse.test", "synapse.test");
    assert!(
        button_names(&sim).contains(&alice),
        "{:?}",
        button_names(&sim)
    );
}

#[test]
fn one_account_adds_no_entry_to_the_rail() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert!(
        !button_names(&sim)
            .iter()
            .any(|n| n.starts_with("Switch to ")),
        "{:?}",
        button_names(&sim)
    );
}

#[test]
fn the_home_page_takes_the_room_lists_place() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert!(button_names(&sim).contains(&names::new_dm::TITLE.to_owned()));
    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    assert!(!button_names(&sim).contains(&names::new_dm::TITLE.to_owned()));
    // Direct messages brings the list back.
    click(&ui, &mut sim, Role::Button, names::sidebar::DIRECT_MESSAGES);
    assert!(button_names(&sim).contains(&names::new_dm::TITLE.to_owned()));
}

#[test]
fn two_finished_verifications_with_one_user_have_distinct_dismiss_buttons() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    for id in ["first", "second"] {
        let mut flow = fixtures::user_flow(false, VerificationPhase::WaitingForOther);
        flow.id = id.to_owned();
        ui.apply_event(Event::VerificationChanged(Some(flow.clone())));
        flow.phase = VerificationPhase::Done;
        ui.apply_event(Event::VerificationChanged(Some(flow)));
    }
    settle(&ui, &mut sim);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(2),
    );
    let dismiss: Vec<String> = button_names(&sim)
        .into_iter()
        .filter(|n| n.starts_with(names::home::DISMISS))
        .collect();
    assert_eq!(dismiss.len(), 2, "{dismiss:?}");
    assert_ne!(dismiss[0], dismiss[1]);
}
