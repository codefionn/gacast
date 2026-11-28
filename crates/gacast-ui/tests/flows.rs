//! User flows through the simulator: what a click sends and what shows up.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{button_names, click, mentions, serial, settle, start, type_into};
use gacast_core::{Command, Core, Event, ListDiff, NewRoom, PendingOp, Protection};
use gacast_ui::{PassphraseAnswer, PassphraseMode, PassphraseRequest, fixtures, protection_text};
use schnellui::UiKey;
use schnellui::a11y::Role;

#[test]
fn signing_in_swaps_login_for_the_sidebar() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    assert!(sim.find(Role::Button, Some("Continue")).is_ok());
    assert!(sim.find(Role::Button, Some("Explore")).is_err());

    ui.apply_event(Event::SignedIn(fixtures::account()));
    settle(&ui, &mut sim);

    assert!(sim.find(Role::Button, Some("Continue")).is_err());
    for name in ["Direct messages", "Explore", "Add", "Profile"] {
        assert!(sim.find(Role::Button, Some(name)).is_ok(), "{name}");
    }
}

#[test]
fn selecting_a_space_and_a_room_sends_the_right_commands() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    assert!(
        sim.find(Role::Button, Some("general")).is_err(),
        "space rooms hidden under DMs"
    );

    click(&ui, &mut sim, Role::Button, "Rust Lang");
    assert!(sim.find(Role::Button, Some("general")).is_ok());
    assert!(
        sim.find(Role::Button, Some("Bob")).is_err(),
        "DMs are not space rooms"
    );
    assert!(common::sent(&sink).is_empty(), "selecting a space is local");

    click(&ui, &mut sim, Role::Button, "help");
    assert_eq!(
        common::sent(&sink),
        vec![Command::SelectRoom(fixtures::room_id("help"))]
    );
    assert!(
        sim.find(Role::Button, Some("general")).is_ok(),
        "list stays while a room is open"
    );

    // Clicking the open room again sends nothing and keeps the timeline.
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::messages()),
    });
    settle(&ui, &mut sim);
    // The messages arriving in the focused window are read at once.
    let sent = common::sent(&sink);
    assert!(
        matches!(sent.last(), Some(Command::MarkRead { up_to: Some(_), .. })),
        "{sent:?}"
    );
    assert_eq!(sent.len(), 2, "SelectRoom, then MarkRead: {sent:?}");
    click(&ui, &mut sim, Role::Button, "help");
    assert_eq!(common::sent(&sink).len(), 2);
    assert!(mentions(&sim, "Did the new Synapse image"));
}

#[test]
fn timeline_diffs_patch_the_open_room() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Append(fixtures::messages()),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Sliding sync works"));

    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::PushBack(fixtures::message("alice", "Alice", "A brand new line", 30)),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "A brand new line"));
    assert!(mentions(&sim, "Sliding sync works"));

    // An update for another room is ignored.
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("general"),
        diff: ListDiff::PushBack(fixtures::message("bob", "Bob", "Wrong room", 31)),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "Wrong room"));
}

#[test]
fn explore_asks_the_adapter_and_lists_public_rooms() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Explore");
    assert_eq!(common::sent(&sink), vec![Command::OpenExplore]);
    assert!(mentions(&sim, "Loading public rooms…"));

    ui.apply_event(Event::PublicRooms(fixtures::public_rooms()));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "4 public rooms"));

    click(&ui, &mut sim, Role::Button, "Join Rust Community");
    assert_eq!(
        common::sent(&sink).last(),
        Some(&Command::Join {
            address: "#rust-community:synapse.test".to_owned()
        })
    );
    assert!(mentions(&sim, "Joining"));
    assert!(sim.has_state(Role::Button, Some("Join Rust Community"), "disabled"));
    ui.apply_event(Event::OpFinished {
        op: PendingOp::Join,
        error: Some(common::raw("no such room")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "no such room"));
    assert!(!sim.has_state(Role::Button, Some("Join Rust Community"), "disabled"));
    // A room without a name or alias joins by id.
    click(&ui, &mut sim, Role::Button, "Join !pub-quiet:synapse.test");
    // A room the account is in already opens.
    assert!(sim.find(Role::Button, Some("Join general")).is_err());
    click(&ui, &mut sim, Role::Button, "Open general");
    assert!(matches!(
        common::sent(&sink).last(),
        Some(Command::SelectRoom(_))
    ));
}

#[test]
fn add_dialog_creates_a_space_and_closes_when_it_finishes() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    assert!(sim.find(Role::Button, Some("Create space")).is_err());

    click(&ui, &mut sim, Role::Button, "Add");
    assert!(sim.find(Role::Button, Some("Create space")).is_ok());

    // Create space hands over to the New room dialog with Space chosen.
    click(&ui, &mut sim, Role::Button, "Create space");
    assert!(sim.find(Role::Dialog, Some("Add a space")).is_err());
    assert!(sim.find(Role::Dialog, Some("New room")).is_ok());
    type_into(&ui, &mut sim, "Space name", "Weekend hikers");
    click(&ui, &mut sim, Role::Button, "Create");
    assert_eq!(
        common::sent(&sink),
        vec![Command::CreateRoom(NewRoom::space("Weekend hikers"))]
    );
    assert!(ui.with_state(|s| s.pending.contains(&PendingOp::CreateRoom)));
    assert!(mentions(&sim, "Creating space…"));
    assert!(sim.has_state(Role::Button, Some("Create"), "disabled"));

    ui.apply_event(Event::RoomCreated {
        room: fixtures::room_id("hike"),
        space: true,
    });
    ui.apply_event(Event::OpFinished {
        op: PendingOp::CreateRoom,
        error: None,
    });
    ui.apply_event(Event::SpacesChanged(ListDiff::PushBack(fixtures::space(
        "hike",
        "Weekend hikers",
        None,
    ))));
    settle(&ui, &mut sim);
    assert!(
        sim.find(Role::Dialog, Some("New room")).is_err(),
        "dialog closes on success"
    );
    // A new space is listed under the homeserver and has no entry of its own in the
    // sidebar until the user pins it. Its list offers that.
    assert!(sim.find(Role::Button, Some("Weekend hikers")).is_err());
    assert!(sim.find(Role::Button, Some("Pin to sidebar")).is_ok());
    // The new space opens, as a space and not as a room.
    assert_eq!(
        ui.with_state(|s| s.selection.clone()),
        gacast_core::Selection::Space(fixtures::room_id("hike"))
    );
}

#[test]
fn add_dialog_stays_open_and_shows_a_failure() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Add");
    type_into(&ui, &mut sim, "Address or link", "#nowhere:synapse.test");
    click(&ui, &mut sim, Role::Button, "Join");
    ui.apply_event(Event::OpFinished {
        op: PendingOp::Join,
        error: Some(common::raw("Room not found")),
    });
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Join")).is_ok());
    assert!(mentions(&sim, "Room not found"));
    click(&ui, &mut sim, Role::Button, "Cancel");
    assert!(sim.find(Role::Button, Some("Join")).is_err());
}

#[test]
fn profile_shows_the_storage_protection_and_signs_out() {
    let _guard = serial();
    let mut core = Core::new();
    core.apply(Event::SignedIn(fixtures::passphrase_account()));
    let (ui, mut sim, sink) = start(core);
    click(&ui, &mut sim, Role::Button, "Profile");
    // The app has not said a storage passphrase is set.
    assert!(mentions(&sim, "No storage passphrase"));
    assert!(mentions(&sim, "Alice"));
    assert!(mentions(&sim, "https://synapse.test"));
    click(&ui, &mut sim, Role::Button, "Sign out");
    assert_eq!(common::sent(&sink), vec![Command::SignOut]);
}

#[test]
fn profile_names_the_storage_passphrase_when_one_is_set() {
    let _guard = serial();
    let mut core = Core::new();
    core.apply(Event::SignedIn(fixtures::passphrase_account()));
    core.apply(fixtures::storage_settings(true));
    let (ui, mut sim, _sink) = start(core);
    click(&ui, &mut sim, Role::Button, "Profile");
    assert!(mentions(&sim, "Protected by the storage passphrase"));
}

#[test]
fn protection_text_names_the_backend() {
    assert_eq!(
        protection_text(&Protection::SecretStore {
            backend: "macOS Keychain".to_owned()
        }),
        "Protected by macOS Keychain"
    );
    assert_eq!(
        protection_text(&Protection::Passphrase),
        "Protected by the storage passphrase"
    );
}

/// What a dialog answer was, as one word and the passphrase if any.
fn describe(answer: PassphraseAnswer) -> String {
    match answer {
        PassphraseAnswer::Passphrase(p) => format!("passphrase {}", p.as_str()),
        PassphraseAnswer::Skip => "skip".to_owned(),
        PassphraseAnswer::StartOver => "start over".to_owned(),
        PassphraseAnswer::Cancel => "cancel".to_owned(),
    }
}

fn ask(
    ui: &gacast_ui::Ui,
    mode: PassphraseMode,
    account: Option<gacast_core::Message>,
) -> Rc<RefCell<Option<String>>> {
    let answer: Rc<RefCell<Option<String>>> = Rc::default();
    let sink = Rc::clone(&answer);
    ui.prompt_passphrase(PassphraseRequest { account, mode }, move |value| {
        *sink.borrow_mut() = Some(describe(value));
    });
    answer
}

#[test]
fn the_create_dialog_names_no_account_says_what_skip_means_and_skip_answers() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    let answer = ask(&ui, PassphraseMode::Create, None);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Storage passphrase"));
    assert!(mentions(&sim, "Protects every account on this computer."));
    assert!(mentions(
        &sim,
        "Without a passphrase, anyone who can read this computer's files can read your messages."
    ));
    assert!(!mentions(&sim, "@alice"));
    // The first click says what goes, the second answers.
    click(&ui, &mut sim, Role::Button, "Use no passphrase");
    assert!(answer.borrow().is_none(), "one click does not skip yet");
    click(&ui, &mut sim, Role::Button, "Use no passphrase");
    assert_eq!(answer.borrow().as_deref(), Some("skip"));
    assert!(
        sim.find(Role::Button, Some("Use no passphrase")).is_err(),
        "dialog closed"
    );
}

#[test]
fn skip_is_reached_by_keyboard_from_the_confirm_field() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    let answer = ask(&ui, PassphraseMode::Create, None);
    settle(&ui, &mut sim);
    sim.focus(Role::PasswordInput, Some("Confirm passphrase"))
        .expect("focus");
    // The show box follows the confirm field, and Skip is the next stop: Set waits for text.
    sim.key(UiKey::Tab { shift: false });
    assert_eq!(
        sim.focused().expect("focus moved").name.as_deref(),
        Some("Show passphrase")
    );
    sim.key(UiKey::Tab { shift: false });
    assert_eq!(
        sim.focused().expect("focus moved").name.as_deref(),
        Some("Use no passphrase")
    );
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert!(answer.borrow().is_none(), "one press does not skip yet");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(answer.borrow().as_deref(), Some("skip"));
}

#[test]
fn only_the_create_dialog_has_skip_and_a_legacy_prompt_names_its_account() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    let _answer = ask(&ui, PassphraseMode::Unlock, None);
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Use no passphrase")).is_err());
    let answer = ask(
        &ui,
        PassphraseMode::Legacy,
        Some(gacast_core::Message::new("passphrase.legacy").with("user", "@alice:synapse.test")),
    );
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Use no passphrase")).is_err());
    assert!(mentions(
        &sim,
        "@alice:synapse.test still uses its own passphrase"
    ));
    // The earlier unanswered request was replaced and cancelled; this one is still open.
    assert!(answer.borrow().is_none());
    // Unlocking is put off, not cancelled.
    click(&ui, &mut sim, Role::Button, "Not now");
    assert_eq!(answer.borrow().as_deref(), Some("cancel"));
}

#[test]
fn only_the_start_over_dialogs_have_start_over_and_it_answers() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    for mode in [
        PassphraseMode::Create,
        PassphraseMode::Unlock,
        PassphraseMode::Retry,
    ] {
        let _answer = ask(&ui, mode, None);
        settle(&ui, &mut sim);
        assert!(
            sim.find(Role::Button, Some("Start over")).is_err(),
            "{mode:?}"
        );
    }
    let answer = ask(&ui, PassphraseMode::RetryStartOver, None);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Incorrect passphrase. Please try again."));
    assert!(mentions(
        &sim,
        "No signed-in account uses the storage passphrase"
    ));
    click(&ui, &mut sim, Role::Button, "Start over");
    assert_eq!(answer.borrow().as_deref(), Some("start over"));
}

#[test]
fn passphrase_dialog_validates_and_answers() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    let answer: Rc<RefCell<Option<String>>> = Rc::default();
    let sink = Rc::clone(&answer);
    ui.prompt_passphrase(
        PassphraseRequest {
            account: None,
            mode: PassphraseMode::Create,
        },
        move |value| *sink.borrow_mut() = Some(describe(value)),
    );
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Set passphrase")).is_ok());

    type_into(&ui, &mut sim, "Passphrase", "short");
    type_into(&ui, &mut sim, "Confirm passphrase", "short");
    click(&ui, &mut sim, Role::Button, "Set passphrase");
    assert!(mentions(&sim, "at least"));
    assert!(answer.borrow().is_none());

    type_into(&ui, &mut sim, "Passphrase", "long enough one");
    type_into(&ui, &mut sim, "Confirm passphrase", "long enough two");
    click(&ui, &mut sim, Role::Button, "Set passphrase");
    assert!(mentions(&sim, "do not match"));

    type_into(&ui, &mut sim, "Confirm passphrase", "long enough one");
    click(&ui, &mut sim, Role::Button, "Set passphrase");
    assert_eq!(
        answer.borrow().as_deref(),
        Some("passphrase long enough one")
    );
    assert!(
        sim.find(Role::Button, Some("Set passphrase")).is_err(),
        "dialog closed"
    );
}

#[test]
fn passphrase_dialog_unlock_retry_and_cancel() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    let answer: Rc<RefCell<Option<String>>> = Rc::default();
    let sink = Rc::clone(&answer);
    ui.prompt_passphrase(
        PassphraseRequest {
            account: None,
            mode: PassphraseMode::Retry,
        },
        move |value| *sink.borrow_mut() = Some(describe(value)),
    );
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Incorrect passphrase"));
    assert!(
        sim.find(Role::PasswordInput, Some("Confirm passphrase"))
            .is_err(),
        "unlock asks once"
    );
    click(&ui, &mut sim, Role::Button, "Not now");
    assert_eq!(answer.borrow().as_deref(), Some("cancel"));
}

#[test]
fn enter_in_the_passphrase_field_submits_the_dialog() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    let answer: Rc<RefCell<Option<String>>> = Rc::default();
    let sink = Rc::clone(&answer);
    ui.prompt_passphrase(
        PassphraseRequest {
            account: None,
            mode: PassphraseMode::Unlock,
        },
        move |value| *sink.borrow_mut() = Some(describe(value)),
    );
    settle(&ui, &mut sim);
    sim.focus(Role::PasswordInput, Some("Passphrase"))
        .expect("focus");
    sim.type_text("hunter22");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(answer.borrow().as_deref(), Some("passphrase hunter22"));
}

#[test]
fn room_set_diff_updates_the_visible_row() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    let (index, mut room) = ui.with_state(|s| {
        let i = s
            .rooms
            .iter()
            .position(|r| r.id == fixtures::room_id("help"))
            .expect("help room");
        (i, s.rooms[i].clone())
    });
    room.unread = 37;
    ui.apply_event(Event::RoomsChanged(ListDiff::Set { index, value: room }));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "37"), "unread badge updates");

    let (index, mut room) = ui.with_state(|s| {
        let i = s
            .rooms
            .iter()
            .position(|r| r.id == fixtures::room_id("general"))
            .expect("general room");
        (i, s.rooms[i].clone())
    });
    room.name = "general-renamed".to_owned();
    ui.apply_event(Event::RoomsChanged(ListDiff::Set { index, value: room }));
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("general-renamed")).is_ok());
    assert!(sim.find(Role::Button, Some("general")).is_err());
}

#[test]
fn switching_account_drops_the_old_servers() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert!(sim.find(Role::Button, Some("Rust Lang")).is_ok());
    let mut other = fixtures::account();
    other.id = gacast_core::AccountId::new("@carol:other.test").expect("id");
    other.homeserver = "https://other.test".to_owned();
    // A second account signs in (core resets the data), then we switch back.
    ui.apply_event(Event::SignedIn(other));
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Rust Lang")).is_err());
    ui.apply_event(Event::SpacesChanged(ListDiff::Append(vec![
        fixtures::space("other", "Other Space", None),
    ])));
    settle(&ui, &mut sim);

    // The homeserver entry opens the home page; picking alice there switches
    // back and core clears the spaces silently.
    let name = button_names(&sim)
        .into_iter()
        .find(|n| n.starts_with("Homeserver"))
        .expect("homeserver button");
    click(&ui, &mut sim, Role::Button, &name);
    click(&ui, &mut sim, Role::Button, "@alice:synapse.test");
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Other Space")).is_err());
    assert!(sim.find(Role::Button, Some("Rust Lang")).is_err());

    ui.apply_event(Event::SpacesChanged(ListDiff::Append(vec![
        fixtures::space("new", "New Space", None),
    ])));
    ui.apply_event(fixtures::pinned(&[fixtures::space(
        "new",
        "New Space",
        None,
    )]));
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("New Space")).is_ok());
    assert!(sim.find(Role::Button, Some("Rust Lang")).is_err());
}

/// A window host returns `Ui::updates()` from its callback and never calls
/// `sync`. Drive a click and a SignedIn event that way.
#[test]
fn updates_alone_drive_regions_like_a_window_host() {
    use schnellui::WindowUpdate;
    let _guard = serial();
    let sink = gacast_ui::RecordingSink::new();
    let ui = gacast_ui::Ui::new(Core::new(), sink);
    ui.set_language(gacast_ui::Language::En, None);
    let mut sim = schnellui::testing::Simulator::new(ui.mount(common::WIDTH, common::HEIGHT, 1.0));
    let host = |ui: &gacast_ui::Ui, sim: &mut schnellui::testing::Simulator| {
        for _ in 0..4 {
            if let Some(WindowUpdate::Subtrees(list)) = ui.updates() {
                for r in list {
                    sim.app_mut().apply_subtree_replacement(r).expect("mounted");
                }
            }
            sim.frame();
        }
    };
    host(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Continue")).is_ok());

    ui.apply_event(Event::SignedIn(fixtures::account()));
    host(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Continue")).is_err());
    assert!(sim.find(Role::Button, Some("Add")).is_ok());

    sim.click(Role::Button, Some("Add")).expect("click Add");
    host(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Create space")).is_ok());

    sim.click(Role::Button, Some("Cancel"))
        .expect("click Cancel");
    host(&ui, &mut sim);
    sim.click(Role::Button, Some("Explore"))
        .expect("click Explore");
    host(&ui, &mut sim);
    assert!(mentions(&sim, "Loading public rooms…"));
    assert!(ui.updates().is_none());
}

#[test]
fn password_is_cleared_after_sign_in_and_sign_out() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    common::to_password_form(&ui, &mut sim);
    type_into(&ui, &mut sim, "Username", "alice");
    type_into(&ui, &mut sim, "Password", "secretpw");
    click(&ui, &mut sim, Role::Button, "Sign in");
    let account = fixtures::account();
    let id = account.id.clone();
    ui.apply_event(Event::SignedIn(account));
    settle(&ui, &mut sim);
    ui.apply_event(Event::SignedOut(id));
    settle(&ui, &mut sim);

    assert!(
        sim.find(Role::Button, Some("Continue")).is_ok(),
        "login form is back"
    );
    common::to_password_form(&ui, &mut sim);
    let value = sim
        .value(Role::PasswordInput, Some("Password"))
        .unwrap_or_default();
    assert!(value.is_empty(), "password field kept {value:?}");
}
