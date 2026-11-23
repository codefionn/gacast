//! The app lock: the lock screen replaces the window, and the Lock card of App lock.

mod common;

use common::{click, flatten, mentions, open_tab, serial, settle, start, type_into};
use gacast_core::{Command, Core, Event, ListDiff, LockSettings};
use gacast_ui::{RecordingSink, SettingsTab, Ui, fixtures, names};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;
use schnellui::{Shortcut, UiKey};
use zeroize::Zeroizing;

use names::lock;

/// Enter in the field `name`: the form says what is missing even while its button waits.
fn enter_in(ui: &Ui, sim: &mut Simulator, name: &str) {
    sim.click(Role::PasswordInput, Some(name)).unwrap();
    sim.key(UiKey::Enter);
    settle(ui, sim);
}

fn disabled(sim: &Simulator, name: &str) -> bool {
    sim.has_state(Role::Button, Some(name), "disabled")
}

fn pass(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.to_owned())
}

fn settings(enabled: bool, method: Option<&'static str>, has_passphrase: bool) -> Event {
    Event::LockSettings(LockSettings {
        enabled,
        idle_minutes: 15,
        method: method.map(gacast_core::Message::new),
        has_passphrase,
    })
}

fn core_with(event: Event) -> Core {
    let mut core = fixtures::signed_in_with_sessions();
    core.apply(event);
    core
}

fn lock_down(ui: &Ui, sim: &mut Simulator) {
    ui.apply_event(Event::Locked);
    settle(ui, sim);
}

fn locked(core: Core) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(core);
    lock_down(&ui, &mut sim);
    (ui, sim, sink)
}

fn button_enabled(sim: &Simulator, name: &str) -> bool {
    let node = flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no button {name:?}"))
        .clone();
    !node.state.iter().any(|s| s == "disabled")
}

fn has_button(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .any(|n| n.role == "button" && n.name.as_deref() == Some(name))
}

fn radio_checked(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "radio" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no radio {name:?}"))
        .state
        .iter()
        .any(|s| s == "checked")
}

// ---- the lock screen ----

#[test]
fn the_tree_while_locked_holds_only_the_lock_screen() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_lock());
    // A room is open with its messages, and a dialog too: all of it must go.
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::messages()),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Did the new Synapse image"));
    assert!(mentions(&sim, "Rust Lang"));
    ui.open_new_room();
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "New room"));

    lock_down(&ui, &mut sim);

    // No room, space, message, member or account name, and no dialog.
    for secret in [
        "Bob",
        "Carol",
        "Dave",
        "Rust Lang",
        "Book Club",
        "Matrix HQ",
        "general",
        "async-wg",
        "this-months-book",
        "Did the new Synapse image",
        "Sliding sync works",
        "Alice",
        "@alice:synapse.test",
        "New room",
    ] {
        assert!(!mentions(&sim, secret), "{secret:?} is in the tree");
    }
    // Every named node is part of the lock screen.
    let allowed = [
        lock::TITLE,
        "Unlocks with your fingerprint.",
        lock::UNLOCK,
        lock::USE_PASSPHRASE,
    ];
    for node in flatten(&sim.tree()) {
        for text in [&node.name, &node.value].into_iter().flatten() {
            assert!(
                text.is_empty() || allowed.contains(&text.as_str()),
                "{text:?} ({}) is not part of the lock screen",
                node.role
            );
        }
    }
    assert!(!has_button(&sim, names::sidebar::PROFILE));
    assert!(!has_button(&sim, names::sidebar::ADD));
}

#[test]
fn unlocking_brings_the_account_back() {
    let _guard = serial();
    let (ui, mut sim, _sink) = locked(fixtures::signed_in_with_lock());
    assert!(!mentions(&sim, "Rust Lang"));
    ui.apply_event(Event::Unlocked);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Bob"));
    assert!(!mentions(&sim, lock::TITLE));
}

#[test]
fn the_lock_screen_hides_the_sign_in_screen_too() {
    let _guard = serial();
    let mut core = Core::new();
    core.apply(settings(true, Some("lock.method.fingerprint"), false));
    let (ui, mut sim, _sink) = locked(core);
    assert!(mentions(&sim, lock::TITLE));
    assert!(!has_button(&sim, "Continue"));
    ui.apply_event(Event::Unlocked);
    settle(&ui, &mut sim);
    assert!(has_button(&sim, "Continue"));
}

#[test]
fn unlock_sends_the_command_and_waits_for_the_answer() {
    let _guard = serial();
    let (ui, mut sim, sink) = locked(fixtures::signed_in_with_lock());
    click(&ui, &mut sim, Role::Button, lock::UNLOCK);
    assert_eq!(sink.commands(), vec![Command::Unlock]);
    assert!(mentions(&sim, lock::CHECKING));
    assert!(!button_enabled(&sim, lock::UNLOCK), "one check at a time");

    ui.apply_event(Event::UnlockFailed(
        gacast_core::Message::new("lock.mismatch").with(
            "method",
            gacast_core::Message::new("lock.method.fingerprint"),
        ),
    ));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Fingerprint did not match"));
    assert!(!mentions(&sim, lock::CHECKING));
    assert!(button_enabled(&sim, lock::UNLOCK));

    // Try again: the line clears while the check runs.
    sink.clear();
    click(&ui, &mut sim, Role::Button, lock::UNLOCK);
    assert_eq!(sink.commands(), vec![Command::Unlock]);
    assert!(!mentions(&sim, "Fingerprint did not match"));
}

#[test]
fn the_passphrase_fallback_shows_only_when_one_is_set() {
    let _guard = serial();
    // A method and no passphrase: Unlock only.
    let (_ui, sim, _sink) = locked(core_with(settings(
        true,
        Some("lock.method.fingerprint"),
        false,
    )));
    assert!(has_button(&sim, lock::UNLOCK));
    assert!(!has_button(&sim, lock::USE_PASSPHRASE));
    assert!(
        sim.find(Role::PasswordInput, Some(lock::PASSPHRASE))
            .is_err()
    );

    // A method and a passphrase: a button opens the field.
    let (ui, mut sim, _sink) = locked(core_with(settings(
        true,
        Some("lock.method.fingerprint"),
        true,
    )));
    assert!(
        sim.find(Role::PasswordInput, Some(lock::PASSPHRASE))
            .is_err()
    );
    click(&ui, &mut sim, Role::Button, lock::USE_PASSPHRASE);
    assert!(
        sim.find(Role::PasswordInput, Some(lock::PASSPHRASE))
            .is_ok()
    );
    assert!(!has_button(&sim, lock::USE_PASSPHRASE));
    // The check stays offered, named as the action it is.
    assert!(has_button(&sim, lock::USE_FINGERPRINT));

    // A passphrase and no method: the field shows at once and there is no Unlock button.
    let (_ui, sim, _sink) = locked(core_with(settings(true, None, true)));
    assert!(
        sim.find(Role::PasswordInput, Some(lock::PASSPHRASE))
            .is_ok()
    );
    assert!(!has_button(&sim, lock::UNLOCK));
    assert!(mentions(&sim, lock::PASSPHRASE_ONLY));
}

#[test]
fn the_passphrase_goes_to_the_command_and_not_into_the_screen() {
    let _guard = serial();
    let (ui, mut sim, sink) = locked(core_with(settings(true, None, true)));
    // An empty field sends nothing.
    click(&ui, &mut sim, Role::Button, lock::UNLOCK_PASSPHRASE);
    assert!(sink.commands().is_empty());

    type_into(&ui, &mut sim, lock::PASSPHRASE, "open sesame");
    click(&ui, &mut sim, Role::Button, lock::UNLOCK_PASSPHRASE);
    assert_eq!(
        sink.commands(),
        vec![Command::UnlockWithPassphrase(pass("open sesame"))]
    );
    assert!(!mentions(&sim, "open sesame"));

    // A wrong one: the reason shows and the field is empty again.
    ui.apply_event(Event::UnlockFailed("Wrong lock passphrase".into()));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Wrong lock passphrase"));
    sink.clear();
    click(&ui, &mut sim, Role::Button, lock::UNLOCK_PASSPHRASE);
    assert!(sink.commands().is_empty(), "the old text is gone");
}

#[test]
fn keyboard_unlock_with_enter() {
    let _guard = serial();
    let (ui, mut sim, sink) = locked(fixtures::signed_in_with_lock());
    sim.focus(Role::Button, Some(lock::UNLOCK)).expect("focus");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(sink.commands(), vec![Command::Unlock]);
}

#[test]
fn keyboard_walks_the_lock_screen_and_enter_submits_the_passphrase() {
    let _guard = serial();
    let (ui, mut sim, sink) = locked(fixtures::signed_in_with_lock());
    // Tab order: Unlock, then the fallback.
    sim.focus(Role::Button, Some(lock::UNLOCK)).expect("focus");
    sim.key(UiKey::Tab { shift: false });
    let focused = sim.focused().expect("focus moved");
    assert_eq!(focused.name.as_deref(), Some(lock::USE_PASSPHRASE));
    sim.key(UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    // The field takes the keyboard when it appears.
    let focused = sim.focused().expect("the field has focus");
    assert_eq!(
        focused.name.as_deref(),
        Some(lock::PASSPHRASE),
        "{focused:?}"
    );
    sim.type_text("hunter22");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::UnlockWithPassphrase(pass("hunter22"))]
    );
}

#[test]
fn a_failed_check_gives_the_keyboard_back_to_the_screen() {
    let _guard = serial();
    let (ui, mut sim, sink) = locked(fixtures::signed_in_with_lock());
    click(&ui, &mut sim, Role::Button, lock::UNLOCK);
    ui.apply_event(Event::UnlockFailed(
        gacast_core::Message::new("lock.mismatch").with(
            "method",
            gacast_core::Message::new("lock.method.fingerprint"),
        ),
    ));
    settle(&ui, &mut sim);
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(sink.commands(), vec![Command::Unlock, Command::Unlock]);
}

#[test]
fn in_a_call_the_screen_offers_mute_and_hang_up() {
    let _guard = serial();
    let (ui, mut sim, sink) = locked(fixtures::signed_in_in_call_with_lock());
    assert!(mentions(&sim, lock::IN_CALL));
    // Nothing of the call but the word: no room, no people.
    assert!(!mentions(&sim, "Bob"));
    assert!(!mentions(&sim, "Carol"));
    // The fixture call has us muted.
    assert!(has_button(&sim, lock::UNMUTE));
    click(&ui, &mut sim, Role::Button, lock::UNMUTE);
    assert_eq!(sink.commands(), vec![Command::SetMuted(false)]);
    assert!(has_button(&sim, lock::MUTE), "the button follows the state");
    sink.clear();
    click(&ui, &mut sim, Role::Button, lock::HANG_UP);
    assert_eq!(sink.commands(), vec![Command::LeaveCall]);
    assert!(!mentions(&sim, lock::IN_CALL), "the call is over");
    assert!(mentions(&sim, lock::TITLE), "still locked");
}

#[test]
fn toggling_mute_by_keyboard_keeps_the_keyboard_on_mute() {
    let _guard = serial();
    let (ui, mut sim, sink) = locked(fixtures::signed_in_in_call_with_lock());
    sim.focus(Role::Button, Some(lock::UNMUTE)).expect("focus");
    sim.key(UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    let focused = sim.focused().expect("focus stays");
    assert_eq!(focused.name.as_deref(), Some(lock::MUTE), "{focused:?}");
    sim.key(UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::SetMuted(false), Command::SetMuted(true)]
    );
}

#[test]
fn without_a_call_there_are_no_call_controls() {
    let _guard = serial();
    let (_ui, sim, _sink) = locked(fixtures::signed_in_with_lock());
    assert!(!mentions(&sim, lock::IN_CALL));
    assert!(!has_button(&sim, lock::HANG_UP));
}

#[test]
fn ctrl_l_locks_at_once_when_the_lock_is_on() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_lock());
    assert!(sim.app_mut().dispatch_shortcut(Shortcut::command('l')));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, lock::TITLE));
    assert!(!mentions(&sim, "Rust Lang"));
    assert_eq!(sink.commands(), vec![Command::Lock]);
}

#[test]
fn ctrl_l_does_nothing_while_the_lock_is_off() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    assert!(sim.app_mut().dispatch_shortcut(Shortcut::command('l')));
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, lock::TITLE));
    assert!(sink.commands().is_empty());
}

// ---- the Lock card ----

fn open_card(core: Core) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(core);
    open_tab(&ui, &mut sim, SettingsTab::Lock);
    (ui, sim, sink)
}

#[test]
fn the_card_shows_the_method_and_the_idle_choice() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_card(fixtures::signed_in_with_lock());
    assert!(mentions(
        &sim,
        &lock::method_line(Some("Fingerprint"), true)
    ));
    assert!(sim.has_state(Role::Switch, Some(lock::SWITCH), "checked"));
    for minutes in gacast_core::IDLE_CHOICES {
        let name = lock::idle_label(minutes);
        assert_eq!(radio_checked(&sim, &name), minutes == 15, "{name}");
    }
}

#[test]
fn the_method_line_names_what_is_missing() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_card(core_with(settings(false, None, false)));
    assert!(mentions(&sim, lock::NO_METHOD));
    assert!(mentions(&sim, lock::NO_PASSPHRASE));
    assert!(!has_button(&sim, lock::REMOVE_PASSPHRASE));
    assert!(has_button(&sim, lock::SET_PASSPHRASE));
    let (_ui, sim, _sink) = open_card(core_with(settings(false, None, true)));
    assert!(mentions(&sim, lock::PASSPHRASE_ONLY));
    assert!(mentions(&sim, lock::HAS_PASSPHRASE));
    assert!(has_button(&sim, lock::CHANGE_PASSPHRASE));
}

#[test]
fn the_switch_sends_set_lock() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(core_with(settings(
        false,
        Some("lock.method.fingerprint"),
        false,
    )));
    assert!(!sim.has_state(Role::Switch, Some(lock::SWITCH), "checked"));
    click(&ui, &mut sim, Role::Switch, lock::SWITCH);
    assert_eq!(
        sink.commands(),
        vec![Command::SetLock {
            enabled: true,
            idle_minutes: 15
        }]
    );
    assert!(sim.has_state(Role::Switch, Some(lock::SWITCH), "checked"));
    sink.clear();
    click(&ui, &mut sim, Role::Switch, lock::SWITCH);
    assert_eq!(
        sink.commands(),
        vec![Command::SetLock {
            enabled: false,
            idle_minutes: 15
        }]
    );
}

#[test]
fn the_switch_refuses_when_nothing_could_unlock() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(core_with(settings(false, None, false)));
    click(&ui, &mut sim, Role::Switch, lock::SWITCH);
    assert!(sink.commands().is_empty());
    assert!(mentions(&sim, lock::NEEDS_METHOD));
    assert!(
        !sim.has_state(Role::Switch, Some(lock::SWITCH), "checked"),
        "the switch shows what is true"
    );
}

#[test]
fn an_idle_choice_selects_by_click_and_not_by_arrow() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(fixtures::signed_in_with_lock());
    // Space or a click selects; arrows only move.
    sim.focus(Role::Radio, Some(&lock::idle_label(15)))
        .expect("focus");
    sim.key(UiKey::Down { shift: false });
    settle(&ui, &mut sim);
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());
    let focused = sim.focused().expect("focus");
    assert_eq!(focused.name.as_deref(), Some(lock::idle_label(60).as_str()));
    sim.key(UiKey::Space { shift: false });
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::SetLock {
            enabled: true,
            idle_minutes: 60
        }]
    );
    assert!(radio_checked(&sim, &lock::idle_label(60)));
    assert!(!radio_checked(&sim, &lock::idle_label(15)));
    // The keyboard stays on the radio through the rebuild.
    let focused = sim.focused().expect("focus kept");
    assert_eq!(focused.name.as_deref(), Some(lock::idle_label(60).as_str()));

    sink.clear();
    click(&ui, &mut sim, Role::Radio, &lock::idle_label(1));
    assert_eq!(
        sink.commands(),
        vec![Command::SetLock {
            enabled: true,
            idle_minutes: 1
        }]
    );
    // A click on the checked row sends nothing.
    sink.clear();
    click(&ui, &mut sim, Role::Radio, &lock::idle_label(1));
    assert!(sink.commands().is_empty());
}

#[test]
fn lock_now_locks_and_waits_for_the_lock_to_be_on() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(core_with(settings(
        false,
        Some("lock.method.fingerprint"),
        false,
    )));
    assert!(!button_enabled(&sim, lock::LOCK_NOW));
    ui.apply_event(settings(true, Some("lock.method.fingerprint"), false));
    settle(&ui, &mut sim);
    assert!(button_enabled(&sim, lock::LOCK_NOW));
    click(&ui, &mut sim, Role::Button, lock::LOCK_NOW);
    assert_eq!(sink.commands(), vec![Command::Lock]);
    assert!(mentions(&sim, lock::TITLE));
}

#[test]
fn setting_a_passphrase_checks_the_two_fields() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(core_with(settings(
        false,
        Some("lock.method.fingerprint"),
        false,
    )));
    assert!(disabled(&sim, lock::SET_PASSPHRASE));
    enter_in(&ui, &mut sim, lock::NEW_PASSPHRASE);
    assert!(mentions(&sim, "Enter a lock passphrase."));
    type_into(&ui, &mut sim, lock::NEW_PASSPHRASE, "short");
    type_into(&ui, &mut sim, lock::CONFIRM_PASSPHRASE, "short");
    click(&ui, &mut sim, Role::Button, lock::SET_PASSPHRASE);
    assert!(mentions(&sim, "Use at least 8 characters."));
    type_into(&ui, &mut sim, lock::NEW_PASSPHRASE, "a long phrase");
    type_into(&ui, &mut sim, lock::CONFIRM_PASSPHRASE, "another phrase");
    click(&ui, &mut sim, Role::Button, lock::SET_PASSPHRASE);
    assert!(mentions(&sim, "The passphrases do not match."));
    assert!(sink.commands().is_empty());

    type_into(&ui, &mut sim, lock::CONFIRM_PASSPHRASE, "a long phrase");
    click(&ui, &mut sim, Role::Button, lock::SET_PASSPHRASE);
    assert_eq!(
        sink.commands(),
        vec![Command::SetLockPassphrase(Some(pass("a long phrase")))]
    );
    assert!(!mentions(&sim, "The passphrases do not match."));
    // The fields are empty again: the button has nothing to send.
    sink.clear();
    assert!(disabled(&sim, lock::SET_PASSPHRASE));
    enter_in(&ui, &mut sim, lock::NEW_PASSPHRASE);
    assert!(sink.commands().is_empty());
}

#[test]
fn a_set_passphrase_can_be_changed_and_removed() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(fixtures::signed_in_with_lock());
    assert!(button_enabled(&sim, lock::REMOVE_PASSPHRASE));
    click(&ui, &mut sim, Role::Button, lock::REMOVE_PASSPHRASE);
    assert_eq!(sink.commands(), vec![Command::SetLockPassphrase(None)]);

    sink.clear();
    type_into(&ui, &mut sim, lock::NEW_PASSPHRASE, "fresh passphrase");
    type_into(&ui, &mut sim, lock::CONFIRM_PASSPHRASE, "fresh passphrase");
    click(&ui, &mut sim, Role::Button, lock::CHANGE_PASSPHRASE);
    assert_eq!(
        sink.commands(),
        vec![Command::SetLockPassphrase(Some(pass("fresh passphrase")))]
    );
}

#[test]
fn the_only_way_to_unlock_cannot_be_removed() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_card(core_with(settings(true, None, true)));
    assert!(!button_enabled(&sim, lock::REMOVE_PASSPHRASE));
}

#[test]
fn a_click_on_an_idle_label_selects_it() {
    use schnellui::scene::Point;
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(fixtures::signed_in_with_lock());
    // The Lock card is the last on the page: scroll it into view first.
    for _ in 0..20 {
        sim.app_mut()
            .dispatch_wheel_at(Point { x: 600.0, y: 350.0 }, 120.0);
        settle(&ui, &mut sim);
    }
    let scene = sim.app().scene();
    let id = scene
        .preorder()
        .find(|&id| {
            scene.a11y(id).is_some_and(|a| {
                Role::from_u16(a.role) == Role::Label
                    && a.name.as_deref() == Some(lock::idle_label(5).as_str())
            })
        })
        .expect("label");
    let r = scene.composited_rect(id);
    let at = Point {
        x: r.x + r.width / 2.0,
        y: r.y + r.height / 2.0,
    };
    assert!(sim.click_at(at));
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::SetLock {
            enabled: true,
            idle_minutes: 5
        }]
    );
}

#[test]
fn a_rebuilt_card_does_not_keep_hidden_passphrase_text() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_card(core_with(settings(
        true,
        Some("lock.method.fingerprint"),
        false,
    )));
    type_into(&ui, &mut sim, lock::NEW_PASSPHRASE, "hidden phrase");
    type_into(&ui, &mut sim, lock::CONFIRM_PASSPHRASE, "hidden phrase");
    click(&ui, &mut sim, Role::Radio, &lock::idle_label(5));
    click(&ui, &mut sim, Role::Switch, lock::SWITCH);
    sink.clear();
    assert!(disabled(&sim, lock::SET_PASSPHRASE));
    enter_in(&ui, &mut sim, lock::NEW_PASSPHRASE);
    assert!(sink.commands().is_empty());
    assert!(mentions(&sim, "Enter a lock passphrase."));

    // Same with a passphrase already set: Change sends nothing.
    let (ui, mut sim, sink) = open_card(fixtures::signed_in_with_lock());
    type_into(&ui, &mut sim, lock::NEW_PASSPHRASE, "hidden phrase");
    type_into(&ui, &mut sim, lock::CONFIRM_PASSPHRASE, "hidden phrase");
    click(&ui, &mut sim, Role::Radio, &lock::idle_label(5));
    click(&ui, &mut sim, Role::Switch, lock::SWITCH);
    sink.clear();
    assert!(disabled(&sim, lock::CHANGE_PASSPHRASE));
    enter_in(&ui, &mut sim, lock::NEW_PASSPHRASE);
    assert!(sink.commands().is_empty());
    assert!(mentions(&sim, "Enter a lock passphrase."));
}
