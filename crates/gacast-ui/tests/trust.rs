//! The trust screens: sessions, recovery, the verification panel, the
//! dialogs and the banners. Each test drives the UI through the simulator and
//! reads the a11y tree.

mod common;

use common::{button_names, click, flatten, mentions, open_tab, serial, settle, start, type_into};
use gacast_core::{
    Command, Event, ListDiff, PendingOp, Selection, Verification, VerificationPhase,
};
use gacast_ui::{RecordingSink, SettingsTab, Ui, fixtures, names};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn open_profile(core: gacast_core::Core) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(core);
    open_tab(&ui, &mut sim, SettingsTab::Security);
    (ui, sim, sink)
}

fn open_flow(ui: &Ui, sim: &mut Simulator, flow: Verification) {
    ui.apply_event(Event::VerificationChanged(Some(flow)));
    settle(ui, sim);
}

/// Brings `flow` to the docked panel the way the user does: accepting a request that came in,
/// or pressing a Verify button. The clicks leave no command in the sink.
fn show_flow(ui: &Ui, sim: &mut Simulator, sink: &RecordingSink, flow: Verification) {
    if flow.incoming {
        ui.apply_event(Event::VerificationChanged(Some(Verification {
            phase: VerificationPhase::Requested,
            ..flow.clone()
        })));
        ui.dispatch(Command::AcceptVerification);
    } else {
        ui.dispatch(Command::RequestSelfVerification);
        ui.apply_event(Event::OpFinished {
            op: PendingOp::RequestVerification,
            error: None,
        });
    }
    ui.apply_event(Event::VerificationChanged(Some(flow)));
    sink.clear();
    settle(ui, sim);
}

fn panel(sim: &Simulator) -> bool {
    sim.find(Role::Group, Some(names::trust::PANEL)).is_ok()
}

fn incoming() -> Verification {
    fixtures::self_flow(true, VerificationPhase::Requested)
}

fn emoji_phase() -> VerificationPhase {
    VerificationPhase::Sas {
        emoji: fixtures::emoji(),
    }
}

#[test]
fn incoming_request_is_a_notice_and_opens_nothing() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    assert!(
        sim.find(Role::Dialog, Some(names::trust::VERIFICATION))
            .is_err()
    );
    let focus_before = sim.focused().map(|n| n.name);
    open_flow(&ui, &mut sim, incoming());

    // No dialog of any kind and no panel, no moved screen, no stolen focus. The list the user
    // is on says who asks, so the request does not wait on the home page alone.
    assert!(sim.find(Role::Dialog, None).is_err());
    assert!(!panel(&sim));
    assert!(mentions(&sim, "Verify your other session"));
    assert!(ui.with_state(|s| s.selection == Selection::Dms));
    assert_eq!(sim.focused().map(|n| n.name), focus_before);
    // The home entry carries the notice.
    let entry = fixtures::homeserver_button_with(1);
    assert!(
        sim.find(Role::Button, Some(&entry)).is_ok(),
        "{:?}",
        button_names(&sim)
    );

    // The card is on the home page with Accept and Decline.
    click(&ui, &mut sim, Role::Button, &entry);
    assert!(mentions(&sim, "Verify your other session"));
    assert!(sim.find(Role::Dialog, None).is_err());
    click(&ui, &mut sim, Role::Button, names::trust::ACCEPT);
    assert_eq!(sink.commands(), vec![Command::AcceptVerification]);
}

#[test]
fn a_request_the_other_side_cancels_leaves_a_notice_and_no_dialog() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_sessions());
    open_flow(&ui, &mut sim, incoming());
    open_flow(
        &ui,
        &mut sim,
        fixtures::self_flow(true, VerificationPhase::Cancelled("They cancelled".into())),
    );
    assert!(sim.find(Role::Dialog, None).is_err());
    assert!(ui.with_state(|s| s.trust.verification.is_none()));
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(1),
    );
    assert!(mentions(&sim, names::trust::CANCELLED));
    assert!(mentions(&sim, "They cancelled"));
    assert!(sim.find(Role::Dialog, None).is_err());
}

#[test]
fn declining_from_the_card_leaves_no_dialog_when_the_adapter_answers() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    open_flow(&ui, &mut sim, incoming());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(1),
    );
    click(&ui, &mut sim, Role::Button, names::trust::DECLINE);
    assert_eq!(sink.commands(), vec![Command::CancelVerification]);
    // The adapter reports the cancelled flow.
    open_flow(
        &ui,
        &mut sim,
        fixtures::self_flow(true, VerificationPhase::Cancelled("You cancelled".into())),
    );
    assert!(sim.find(Role::Dialog, None).is_err());
    assert!(ui.with_state(|s| s.trust.verification.is_none()));
    assert!(!mentions(&sim, "Verify your other session"));
}

#[test]
fn incoming_request_from_a_user_is_a_notice_over_a_room_too() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Bob");
    assert!(ui.with_state(|s| matches!(s.selection, Selection::Room(_))));
    open_flow(
        &ui,
        &mut sim,
        fixtures::user_flow(true, VerificationPhase::Requested),
    );
    assert!(sim.find(Role::Dialog, None).is_err());
    assert!(ui.with_state(|s| matches!(s.selection, Selection::Room(_))));
    assert_eq!(ui.with_state(|s| s.unread_notices()), 1);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(1),
    );
    // The card names the person the way their DM does, with the id below.
    assert!(mentions(&sim, "Bob wants to verify"));
    assert!(mentions(&sim, "@bob:synapse.test"));
    assert!(!mentions(&sim, "@bob:synapse.test wants to verify"));
}

#[test]
fn declining_the_notice_cancels_the_flow() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    open_flow(&ui, &mut sim, incoming());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(1),
    );
    click(&ui, &mut sim, Role::Button, names::trust::DECLINE);
    assert_eq!(sink.commands(), vec![Command::CancelVerification]);
}

#[test]
fn an_accepted_request_still_shows_the_flow_and_the_notice_goes() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    open_flow(&ui, &mut sim, incoming());
    assert!(!panel(&sim), "a request in a notice opens no panel");
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(1),
    );
    click(&ui, &mut sim, Role::Button, names::trust::ACCEPT);
    // Accepting opens the panel at once, before the adapter answers.
    assert!(panel(&sim));
    assert!(sim.find(Role::Dialog, None).is_err());
    sink.clear();
    open_flow(
        &ui,
        &mut sim,
        fixtures::self_flow(true, VerificationPhase::Ready),
    );
    assert!(panel(&sim));
    assert_eq!(ui.with_state(|s| s.active_notices().count()), 0);
}

#[test]
fn emoji_phase_shows_seven_symbols_with_names() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    show_flow(
        &ui,
        &mut sim,
        &sink,
        fixtures::self_flow(true, emoji_phase()),
    );
    assert!(mentions(&sim, names::trust::QUESTION));
    let named: Vec<String> = flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "list_item")
        .filter_map(|n| n.name.clone())
        .collect();
    let want: Vec<String> = fixtures::emoji().into_iter().map(|(_, n)| n).collect();
    assert_eq!(named, want);
}

#[test]
fn they_match_dispatches_confirm_sas() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    show_flow(
        &ui,
        &mut sim,
        &sink,
        fixtures::self_flow(true, emoji_phase()),
    );
    click(&ui, &mut sim, Role::Button, names::trust::MATCH);
    assert_eq!(sink.commands(), vec![Command::ConfirmSas]);
    // Core already shows the wait, in the same frame.
    assert!(mentions(&sim, "Waiting for"));
    assert!(sim.find(Role::Button, Some(names::trust::MATCH)).is_err());
}

#[test]
fn they_dont_match_dispatches_mismatch_sas() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    show_flow(
        &ui,
        &mut sim,
        &sink,
        fixtures::self_flow(true, emoji_phase()),
    );
    click(&ui, &mut sim, Role::Button, names::trust::MISMATCH);
    assert_eq!(sink.commands(), vec![Command::MismatchSas]);
}

#[test]
fn done_and_cancelled_say_so_and_can_be_dismissed() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    show_flow(
        &ui,
        &mut sim,
        &sink,
        fixtures::self_flow(false, VerificationPhase::Done),
    );
    assert!(mentions(&sim, names::trust::VERIFIED));
    // The finished flow stays until Done, and Done closes the panel and clears the flow.
    assert!(panel(&sim));
    click(&ui, &mut sim, Role::Button, names::trust::DONE);
    assert_eq!(sink.commands(), vec![Command::DismissVerification]);
    assert!(!panel(&sim));
    assert!(ui.with_state(|s| s.trust.verification.is_none() && s.side_panel.is_none()));
    sink.clear();

    show_flow(
        &ui,
        &mut sim,
        &sink,
        fixtures::user_flow(
            false,
            VerificationPhase::Cancelled(common::raw("They said no.")),
        ),
    );
    assert!(mentions(&sim, names::trust::CANCELLED));
    assert!(mentions(&sim, "They said no."));
    click(&ui, &mut sim, Role::Button, names::trust::CLOSE_FLOW);
    assert!(!panel(&sim));
    assert_eq!(sink.commands(), vec![Command::DismissVerification]);
}

#[test]
fn a_ready_flow_waits_for_the_user_to_choose_a_method() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    // Neither side starts the emoji on its own: the other methods stay possible.
    for incoming in [false, true] {
        show_flow(
            &ui,
            &mut sim,
            &sink,
            fixtures::self_flow(incoming, VerificationPhase::Ready),
        );
        assert!(sink.commands().is_empty(), "{:?}", sink.commands());
        assert!(button_names(&sim).contains(&names::trust::SCAN_THEIRS.to_owned()));
        assert!(button_names(&sim).contains(&names::trust::COMPARE_EMOJI.to_owned()));
        // Without a code of our own there is nothing to show.
        assert!(!button_names(&sim).contains(&names::trust::SHOW_QR.to_owned()));
    }
    click(&ui, &mut sim, Role::Button, names::trust::COMPARE_EMOJI);
    assert_eq!(sink.commands(), vec![Command::StartSas]);
}

#[test]
fn sessions_say_their_state_in_words() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_profile(fixtures::signed_in_with_sessions());
    let tree = sim.tree();
    let nodes = flatten(&tree);
    let count = |word: &str| {
        nodes
            .iter()
            .filter(|n| n.name.as_deref() == Some(word))
            .count()
    };
    assert_eq!(count(names::trust::VERIFIED), 2);
    assert_eq!(count(names::trust::NOT_VERIFIED), 1);
    assert_eq!(count(names::trust::THIS_SESSION), 1);
    assert!(mentions(&sim, "Last seen "));
    assert!(
        mentions(&sim, " 2026, "),
        "the date reads as day month year, time"
    );
    // The unverified other session has Verify, the verified one does not.
    assert!(sim.find(Role::Button, Some("Verify OLDLAP03")).is_ok());
    assert!(sim.find(Role::Button, Some("Verify PHONE002")).is_err());
    // This session has no Sign out of its own.
    assert!(sim.find(Role::Button, Some("Sign out GACAST01")).is_err());
}

#[test]
fn a_session_row_verify_asks_that_device() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_profile(fixtures::signed_in_with_sessions());
    click(&ui, &mut sim, Role::Button, "Verify OLDLAP03");
    assert_eq!(
        sink.commands(),
        vec![Command::RequestDeviceVerification {
            device: "OLDLAP03".to_owned()
        }]
    );
    // Waiting shows in the same frame.
    assert!(mentions(&sim, "Sending request…"));
}

#[test]
fn an_unverified_session_gets_the_card_and_the_banner() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_unverified());
    // The DM list shows the banner in words.
    assert!(mentions(&sim, names::trust::BANNER));
    click(&ui, &mut sim, Role::Button, names::trust::VERIFY);
    assert!(ui.with_state(|s| s.selection == Selection::Profile));
    assert!(mentions(&sim, names::trust::CARD_TITLE));
    // Not verified, in words, on this session's row.
    assert!(mentions(&sim, names::trust::NOT_VERIFIED));

    click(
        &ui,
        &mut sim,
        Role::Button,
        names::trust::VERIFY_WITH_SESSION,
    );
    assert_eq!(sink.commands(), vec![Command::RequestSelfVerification]);
}

#[test]
fn a_verified_session_has_neither_card_nor_banner() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_sessions());
    assert!(!mentions(&sim, names::trust::BANNER));
    open_tab(&ui, &mut sim, SettingsTab::Security);
    assert!(!mentions(&sim, names::trust::CARD_TITLE));
}

#[test]
fn the_banner_appears_when_the_trust_state_changes() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_sessions());
    assert!(!mentions(&sim, names::trust::BANNER));
    ui.apply_event(Event::TrustChanged(
        gacast_core::TrustPart::SessionVerified(false),
    ));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, names::trust::BANNER));
    ui.apply_event(Event::TrustChanged(
        gacast_core::TrustPart::SessionVerified(true),
    ));
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, names::trust::BANNER));
}

#[test]
fn sign_out_dialog_dispatches_the_command_and_shows_the_error() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_profile(fixtures::signed_in_with_sessions());
    click(&ui, &mut sim, Role::Button, "Sign out PHONE002");
    assert!(
        sim.find(Role::Dialog, Some(names::trust::SIGN_OUT_TITLE))
            .is_ok()
    );

    // No password: refused here, nothing sent.
    click(&ui, &mut sim, Role::Button, names::trust::SIGN_OUT_SESSION);
    assert!(mentions(&sim, "Enter your password."));
    assert!(sink.commands().is_empty());

    type_into(&ui, &mut sim, names::trust::PASSWORD, "hunter2");
    click(&ui, &mut sim, Role::Button, names::trust::SIGN_OUT_SESSION);
    match sink.commands().as_slice() {
        [Command::SignOutSession { device, password }] => {
            assert_eq!(device, "PHONE002");
            assert_eq!(password.as_str(), "hunter2");
        }
        other => panic!("expected SignOutSession, got {other:?}"),
    }
    assert!(mentions(&sim, "Signing out session…"));

    ui.apply_event(Event::OpFinished {
        op: PendingOp::SignOutSession,
        error: Some(common::raw("Invalid password")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Invalid password"));
    assert!(
        sim.find(Role::Dialog, Some(names::trust::SIGN_OUT_TITLE))
            .is_ok()
    );

    // A second try that works closes the dialog and the password is gone.
    type_into(&ui, &mut sim, names::trust::PASSWORD, "correct");
    click(&ui, &mut sim, Role::Button, names::trust::SIGN_OUT_SESSION);
    ui.apply_event(Event::OpFinished {
        op: PendingOp::SignOutSession,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(
        sim.find(Role::Dialog, Some(names::trust::SIGN_OUT_TITLE))
            .is_err()
    );
    assert!(!ui.sign_out_is_open());
}

#[test]
fn recovery_key_dialog_shows_the_key_and_drops_it_on_i_saved_it() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_profile(fixtures::signed_in_without_recovery());
    assert!(mentions(&sim, "Recovery is off"));
    click(&ui, &mut sim, Role::Button, names::trust::SET_UP_RECOVERY);
    assert_eq!(sink.commands(), vec![Command::SetupRecovery]);
    assert!(mentions(&sim, "Setting up recovery…"));

    ui.apply_event(Event::RecoveryKey(fixtures::RECOVERY_KEY.to_owned().into()));
    ui.apply_event(Event::OpFinished {
        op: PendingOp::SetupRecovery,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(
        sim.find(Role::Dialog, Some(names::trust::KEY_TITLE))
            .is_ok()
    );
    assert!(mentions(&sim, fixtures::RECOVERY_KEY));
    assert!(ui.with_state(|s| s.trust.recovery_key.is_some()));

    // Copy puts the key on the clipboard and says so.
    let clip = gacast_ui::MemoryClipboard::new();
    ui.set_clipboard(clip.clone());
    click(&ui, &mut sim, Role::Button, names::trust::COPY);
    assert_eq!(clip.text().as_deref(), Some(fixtures::RECOVERY_KEY));
    assert!(mentions(&sim, "Copied."));
    // A clipboard that refuses is an error in words, and the key stays.
    clip.fail_with("no display");
    click(&ui, &mut sim, Role::Button, names::trust::COPY);
    assert!(mentions(&sim, "Could not copy: no display"));
    assert!(ui.with_state(|s| s.trust.recovery_key.is_some()));

    click(&ui, &mut sim, Role::Button, names::trust::SAVED);
    assert!(ui.with_state(|s| s.trust.recovery_key.is_none()));
    assert!(
        sim.find(Role::Dialog, Some(names::trust::KEY_TITLE))
            .is_err()
    );
    // The key is gone from the tree too, not only from state.
    assert!(!mentions(&sim, "EsTc LW2u"));
}

#[test]
fn recovery_actions_follow_the_recovery_state() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_profile(fixtures::signed_in_with_sessions());
    assert!(mentions(&sim, "Recovery is on."));
    assert!(
        sim.find(Role::Button, Some(names::trust::SET_UP_RECOVERY))
            .is_err()
    );
    click(&ui, &mut sim, Role::Button, names::trust::CHANGE_KEY);
    assert_eq!(sink.commands(), vec![Command::ResetRecoveryKey]);
    ui.apply_event(Event::OpFinished {
        op: PendingOp::ResetRecoveryKey,
        error: Some(common::raw("Server said no")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Server said no"));
}

#[test]
fn entering_a_recovery_key_sends_it_and_shows_its_own_error() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_profile(fixtures::signed_in_unverified());
    click(&ui, &mut sim, Role::Button, names::trust::ENTER_KEY);
    assert!(
        sim.find(Role::Dialog, Some(names::trust::ENTER_KEY))
            .is_ok()
    );

    click(&ui, &mut sim, Role::Button, names::trust::RECOVER);
    assert!(mentions(&sim, "Enter your recovery key."));
    assert!(sink.commands().is_empty());

    type_into(&ui, &mut sim, names::trust::KEY_FIELD, " EsTc LW2u ");
    click(&ui, &mut sim, Role::Button, names::trust::RECOVER);
    match sink.commands().as_slice() {
        [Command::EnterRecoveryKey { key }] => assert_eq!(key.as_str(), "EsTc LW2u"),
        other => panic!("expected EnterRecoveryKey, got {other:?}"),
    }
    ui.apply_event(Event::OpFinished {
        op: PendingOp::RecoverKey,
        error: Some(common::raw("That key is wrong")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "That key is wrong"));

    click(&ui, &mut sim, Role::Button, names::trust::RECOVER);
    ui.apply_event(Event::OpFinished {
        op: PendingOp::RecoverKey,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(
        sim.find(Role::Dialog, Some(names::trust::ENTER_KEY))
            .is_err()
    );
}

fn open_dm_with_bob() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Bob");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("dm-bob"),
        diff: ListDiff::Reset(fixtures::messages()),
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

#[test]
fn the_dm_header_opens_the_user_panel_to_verify_the_other_person() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_dm_with_bob();
    // The header has no Verify button of its own any more.
    assert!(!button_names(&sim).contains(&"Verify Bob".to_owned()));
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    // Verify wakes once the identity is known.
    ui.apply_event(Event::IdentityChanged {
        user: fixtures::user_id("bob"),
        identity: Some(fixtures::identity(false, false, Vec::new())),
    });
    settle(&ui, &mut sim);
    sink.clear();
    click(&ui, &mut sim, Role::Button, &names::people::verify("Bob"));
    assert_eq!(
        sink.commands(),
        [Command::RequestUserVerification {
            user: fixtures::user_id("bob")
        }]
    );
    // The request takes the panel: it shows the wait, then the error.
    assert!(mentions(&sim, "Sending verification request"));
    ui.apply_event(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: Some(common::raw("Bob has no cross-signing identity")),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "Sending request…"));
    // The panel the request came from is back and shows the error under Verify.
    assert!(mentions(&sim, "Bob has no cross-signing identity"));
}

#[test]
fn identity_warning_banner_offers_only_the_answer_that_works() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_dm_with_bob();
    assert!(!mentions(&sim, "dentity changed"));
    let bob = fixtures::user_id("bob");
    // Never verified: OK only.
    ui.apply_event(Event::IdentityWarnings {
        room: fixtures::room_id("dm-bob"),
        users: vec![bob.clone()],
        was_verified: Vec::new(),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Bob's identity changed"));
    assert!(!button_names(&sim).contains(&names::trust::IDENTITY_WITHDRAW.to_owned()));
    click(&ui, &mut sim, Role::Button, names::trust::IDENTITY_OK);
    // Verified before: Withdraw only.
    ui.apply_event(Event::IdentityWarnings {
        room: fixtures::room_id("dm-bob"),
        users: vec![bob.clone()],
        was_verified: vec![bob.clone()],
    });
    settle(&ui, &mut sim);
    assert!(!button_names(&sim).contains(&names::trust::IDENTITY_OK.to_owned()));
    // The banner sends to the person's panel, where Withdraw is.
    assert!(!button_names(&sim).contains(&names::trust::IDENTITY_WITHDRAW.to_owned()));
    click(&ui, &mut sim, Role::Button, names::trust::IDENTITY_REVIEW);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::home::withdraw(bob.as_str()),
    );
    let answered: Vec<_> = sink.commands()[1..]
        .iter()
        .filter(|c| !matches!(c, Command::MarkRead { .. } | Command::LoadOlder { .. }))
        .cloned()
        .collect();
    assert_eq!(
        answered,
        [
            Command::PinIdentity { user: bob.clone() },
            Command::OpenUserPanel(bob.clone()),
            Command::WithdrawVerification { user: bob },
        ]
    );
    // The adapter clears the warning once it is answered.
    ui.apply_event(Event::IdentityWarnings {
        room: fixtures::room_id("dm-bob"),
        users: Vec::new(),
        was_verified: Vec::new(),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "dentity changed"));
}

#[test]
fn a_last_seen_update_keeps_focus_in_the_recovery_section() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_profile(fixtures::signed_in_with_sessions());
    sim.focus(Role::Button, Some(names::trust::CHANGE_KEY))
        .unwrap();
    let mut changed = fixtures::sessions();
    changed[1].last_seen_ts = changed[1].last_seen_ts.map(|t| t + 60_000);
    ui.apply_event(Event::SessionsChanged(changed));
    settle(&ui, &mut sim);
    let focused = sim.focused().expect("focus survives the sessions update");
    assert_eq!(focused.name.as_deref(), Some(names::trust::CHANGE_KEY));
    assert!(
        sim.find(Role::Button, Some(names::trust::CHANGE_KEY))
            .is_ok()
    );
}

#[test]
fn the_identity_banner_is_a_red_panel_with_words() {
    let theme = gacast_ui::theme::light();
    let tint = gacast_ui::theme::attention_surface(&theme);
    assert_ne!(tint, theme.surface_muted);
    assert!(tint.r > tint.b, "the identity panel leans red");
}

/// How many nodes say `needle`.
fn count_mentions(sim: &Simulator, needle: &str) -> usize {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| {
            n.name.as_deref().is_some_and(|s| s.contains(needle))
                || n.value.as_deref().is_some_and(|s| s.contains(needle))
        })
        .count()
}

#[test]
fn a_verification_error_shows_only_next_to_the_button_that_asked() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_profile(fixtures::signed_in_unverified());
    // The card's own button and a device row both offer a request.
    let (ui2, mut sim2, _s) = open_profile(fixtures::signed_in_with_sessions());
    click(&ui2, &mut sim2, Role::Button, "Verify OLDLAP03");
    ui2.apply_event(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: Some(common::raw("Device is offline")),
    });
    settle(&ui2, &mut sim2);
    assert_eq!(count_mentions(&sim2, "Device is offline"), 1);
    assert!(!mentions(&sim2, "Sending request…"));

    click(
        &ui,
        &mut sim,
        Role::Button,
        names::trust::VERIFY_WITH_SESSION,
    );
    ui.apply_event(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: Some(common::raw("No other session")),
    });
    settle(&ui, &mut sim);
    // Once, under the card's button, not under the device rows too.
    assert_eq!(count_mentions(&sim, "No other session"), 1);
}

#[test]
fn recovery_errors_stay_with_their_action() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_profile(fixtures::signed_in_with_sessions());
    click(&ui, &mut sim, Role::Button, names::trust::CHANGE_KEY);
    assert!(mentions(&sim, "Generating a new recovery key…"));
    ui.apply_event(Event::OpFinished {
        op: PendingOp::ResetRecoveryKey,
        error: Some(common::raw("Server said no")),
    });
    settle(&ui, &mut sim);
    assert_eq!(count_mentions(&sim, "Server said no"), 1);
    // A verification request elsewhere shows none of it.
    click(&ui, &mut sim, Role::Button, "Verify OLDLAP03");
    assert_eq!(count_mentions(&sim, "Generating a new recovery key…"), 0);
}

#[test]
fn an_unknown_session_state_does_not_flash_the_banner() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_sessions());
    ui.apply_event(Event::TrustChanged(gacast_core::TrustPart::SessionUnknown));
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, names::trust::BANNER));
    open_tab(&ui, &mut sim, SettingsTab::Security);
    assert!(!mentions(&sim, names::trust::CARD_TITLE));
    ui.apply_event(Event::TrustChanged(
        gacast_core::TrustPart::SessionVerified(false),
    ));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, names::trust::CARD_TITLE));
}

#[test]
fn identity_action_errors_reach_the_banner() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_dm_with_bob();
    let bob = fixtures::user_id("bob");
    ui.apply_event(Event::IdentityWarnings {
        room: fixtures::room_id("dm-bob"),
        users: vec![bob.clone()],
        was_verified: vec![bob.clone()],
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::trust::IDENTITY_REVIEW);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::home::withdraw(bob.as_str()),
    );
    ui.apply_event(Event::OpFinished {
        op: PendingOp::WithdrawVerification,
        error: Some(common::raw("Could not withdraw")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Could not withdraw"));
}

#[test]
fn the_dm_peer_comes_from_the_room_summary_not_the_timeline() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Bob");
    // No timeline items are loaded, yet the header opens the panel of the person.
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    assert_eq!(
        sink.commands().last(),
        Some(&Command::OpenUserPanel(fixtures::user_id("bob")))
    );
}

#[test]
fn self_verification_notice_says_another_session_with_a_capital() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_sessions());
    open_flow(&ui, &mut sim, incoming());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(1),
    );
    assert!(mentions(&sim, "Verify your other session"));
    assert!(!mentions(&sim, "another session wants"));
}

#[test]
fn the_dehydration_switch_asks_for_the_key_to_turn_on_and_turns_off_at_once() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_sessions();
    core.apply(Event::TrustChanged(gacast_core::TrustPart::Dehydration(
        gacast_core::Dehydration::Off,
    )));
    let (ui, mut sim, sink) = open_profile(core);
    click(&ui, &mut sim, Role::Switch, names::trust::DEHYDRATION);
    // On needs the recovery key first: nothing goes out yet.
    assert!(sink.commands().is_empty());
    assert!(
        sim.find(Role::Dialog, Some(names::trust::ENTER_KEY))
            .is_ok()
    );
    type_into(&ui, &mut sim, names::trust::KEY_FIELD, " EsTc LW2u ");
    click(&ui, &mut sim, Role::Button, "Turn on");
    match sink.commands().as_slice() {
        [Command::SetDehydration { enabled: true, key }] => assert_eq!(key.as_str(), "EsTc LW2u"),
        other => panic!("expected SetDehydration, got {other:?}"),
    }
    ui.apply_event(Event::OpFinished {
        op: PendingOp::SetDehydration,
        error: None,
    });
    ui.apply_event(Event::TrustChanged(gacast_core::TrustPart::Dehydration(
        gacast_core::Dehydration::On,
    )));
    settle(&ui, &mut sim);
    assert!(!ui.recover_is_open());

    sink.clear();
    click(&ui, &mut sim, Role::Switch, names::trust::DEHYDRATION);
    assert!(matches!(
        sink.commands().as_slice(),
        [Command::SetDehydration { enabled: false, .. }]
    ));
    assert!(!ui.recover_is_open());
}

#[test]
fn the_dehydration_switch_is_hidden_without_recovery() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_profile(fixtures::signed_in_without_recovery());
    assert!(
        sim.find(Role::Switch, Some(names::trust::DEHYDRATION))
            .is_err()
    );
}

/// Whether the switch with this name is checked.
fn switch_checked(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "switch" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no switch {name:?}"))
        .state
        .iter()
        .any(|s| s == "checked")
}

#[test]
fn cancelling_the_key_dialog_puts_the_dehydration_switch_back_off() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_sessions();
    core.apply(Event::TrustChanged(gacast_core::TrustPart::Dehydration(
        gacast_core::Dehydration::Off,
    )));
    let (ui, mut sim, sink) = open_profile(core);
    assert!(!switch_checked(&sim, names::trust::DEHYDRATION));
    click(&ui, &mut sim, Role::Switch, names::trust::DEHYDRATION);
    assert!(ui.recover_is_open());
    click(&ui, &mut sim, Role::Button, names::trust::CANCEL);
    settle(&ui, &mut sim);
    assert!(!ui.recover_is_open());
    assert!(sink.commands().is_empty());
    assert!(!switch_checked(&sim, names::trust::DEHYDRATION));
}
