//! The setup wizard's steps: what each shows and does, and that the keyboard alone gets through
//! all four.

mod common;

use common::{click, discover, mentions, serial, settle, start, type_into};
use gacast_core::{Command, Core, Event, LoginMethod, SetupStep};
use gacast_ui::{Language, LayoutId, Ui, fixtures};
use schnellui::UiKey;
use schnellui::a11y::Role;
use schnellui::testing::Simulator;
use strum::IntoEnumIterator;

/// A first run: the wizard at `step`, nobody signed in.
fn wizard(step: SetupStep) -> (Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = start(Core::new());
    ui.dispatch(Command::StartSetup { step, again: false });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

fn press(ui: &Ui, sim: &mut Simulator, key: UiKey<'_>) {
    sim.key(key);
    settle(ui, sim);
}

fn tab(ui: &Ui, sim: &mut Simulator) {
    press(ui, sim, UiKey::Tab { shift: false });
}

fn focused(sim: &Simulator) -> (String, String) {
    let node = sim.focused().expect("something has the keyboard");
    (node.role.to_string(), node.name.unwrap_or_default())
}

/// Presses Tab until the control `role` `name` has the keyboard.
fn tab_to(ui: &Ui, sim: &mut Simulator, role: &str, name: &str) {
    for _ in 0..20 {
        tab(ui, sim);
        if focused(sim) == (role.to_owned(), name.to_owned()) {
            return;
        }
    }
    panic!(
        "Tab never reached {role} {name:?}, it ends on {:?}",
        focused(sim)
    );
}

fn step_of(ui: &Ui) -> SetupStep {
    ui.with_state(|s| s.setup.expect("the wizard shows").step)
}

fn checked(sim: &Simulator, name: &str) -> bool {
    common::flatten(&sim.tree())
        .iter()
        .find(|n| n.role == "radio" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no radio {name:?}"))
        .state
        .iter()
        .any(|s| s == "checked")
}

#[test]
fn language_step_switches_at_once_and_next_keeps_the_choice() {
    let _guard = serial();
    let (ui, mut sim, sink) = wizard(SetupStep::Language);
    assert!(mentions(&sim, "Step 1 of 4"));
    assert!(checked(&sim, "English"));
    // There is nothing before the first step.
    assert!(sim.find(Role::Button, Some("Back")).is_err());
    click(&ui, &mut sim, Role::Radio, "Deutsch");
    assert_eq!(ui.language(), Language::De);
    assert!(mentions(&sim, "Schritt 1 von 4"), "the step reads German");
    assert!(checked(&sim, "Deutsch"));
    assert!(
        sink.commands()
            .contains(&Command::SetLanguage("de".to_owned())),
        "{:?}",
        sink.commands()
    );
    click(&ui, &mut sim, Role::Button, "Weiter");
    assert_eq!(step_of(&ui), SetupStep::Appearance);
    assert_eq!(ui.language(), Language::De);
}

#[test]
fn appearance_step_shows_a_preview_per_layout_and_applies_the_pick() {
    let _guard = serial();
    let (ui, mut sim, sink) = wizard(SetupStep::Appearance);
    assert!(mentions(&sim, "Step 2 of 4"));
    let follow = format!("Follow the system ({})", "Light");
    assert!(checked(&sim, &follow));
    let previews = common::flatten(&sim.tree())
        .iter()
        .filter(|n| n.name.as_deref() == Some("Join the room?"))
        .count();
    // One per layout, and one for the Standard size, which is no layout of its own.
    assert_eq!(
        previews,
        LayoutId::iter().count() + 1,
        "one preview per card"
    );
    click(&ui, &mut sim, Role::Radio, "Night");
    assert_eq!(ui.layout_id(), LayoutId::Night);
    assert!(checked(&sim, "Night"));
    assert!(
        sink.commands()
            .contains(&Command::SetLayout(LayoutId::Night.code().to_owned())),
        "{:?}",
        sink.commands()
    );
    // Back goes to Language, and the pick stays.
    click(&ui, &mut sim, Role::Button, "Back");
    assert_eq!(step_of(&ui), SetupStep::Language);
    assert_eq!(ui.layout_id(), LayoutId::Night);
}

#[test]
fn sign_in_step_embeds_the_sign_in_pages_and_moves_on_when_signed_in() {
    let _guard = serial();
    let (ui, mut sim, sink) = wizard(SetupStep::SignIn);
    assert!(mentions(&sim, "Step 3 of 4"));
    assert!(mentions(
        &sim,
        "Sign in with your Matrix account. Your homeserver is the part after the colon in @you:server."
    ));
    // The page has its own Next, so the wizard's is left out: the skip is Sign in later.
    assert!(sim.find(Role::Button, Some("Next")).is_err());
    assert!(sim.find(Role::Button, Some("Sign in later")).is_ok());
    discover(&ui, &mut sim, vec![LoginMethod::Password]);
    // The methods page sits in the wizard: its frame is still there.
    assert!(mentions(&sim, "Step 3 of 4"));
    assert!(mentions(&sim, "Username"));
    assert!(sim.find(Role::Button, Some("Sign in later")).is_ok());
    type_into(&ui, &mut sim, "Username", "alice");
    type_into(&ui, &mut sim, "Password", "correct horse");
    click(&ui, &mut sim, Role::Button, "Sign in");
    assert!(
        sink.commands()
            .iter()
            .any(|c| matches!(c, Command::Login { .. })),
        "{:?}",
        sink.commands()
    );
    ui.apply_event(Event::SignedIn(fixtures::account()));
    settle(&ui, &mut sim);
    // The account arrived: the wizard goes on to Done by itself.
    assert_eq!(step_of(&ui), SetupStep::Done);
    assert!(mentions(&sim, "Step 4 of 4"));
    // The summary names its facts in one column and gives their values in the next.
    assert!(mentions(&sim, "Account"));
    assert!(mentions(&sim, "Alice"));
}

#[test]
fn sign_in_later_lands_on_done_and_open_gacast_finishes() {
    let _guard = serial();
    let (ui, mut sim, sink) = wizard(SetupStep::SignIn);
    click(&ui, &mut sim, Role::Button, "Sign in later");
    assert_eq!(step_of(&ui), SetupStep::Done);
    assert!(mentions(
        &sim,
        "Not signed in. You can sign in from the home page."
    ));
    assert!(mentions(&sim, "Language"));
    assert!(mentions(&sim, "English"));
    assert!(mentions(&sim, "Appearance"));
    // In the words of the card that was picked.
    assert!(mentions(&sim, "System (Light)"));
    click(&ui, &mut sim, Role::Button, "Open gacast");
    assert!(ui.with_state(|s| s.setup.is_none()));
    assert!(sink.commands().contains(&Command::FinishSetup));
    // The empty home has the sign-in again.
    assert!(mentions(&sim, "Sign in to gacast"));
}

#[test]
fn signed_in_run_again_names_the_account_and_adds_another() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.dispatch(Command::StartSetup {
        step: SetupStep::SignIn,
        again: true,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Signed in as Alice"));
    // Next works: there is an account.
    // An account is signed in: there is no Sign in later.
    assert!(!mentions(&sim, "Sign in later"));
    click(&ui, &mut sim, Role::Button, "Add another account");
    assert!(mentions(&sim, "Homeserver"), "the server page shows");
    assert!(mentions(&sim, "Step 3 of 4"));
    assert!(!mentions(&sim, "Sign in later"));
    // Cancel goes back to the account.
    click(&ui, &mut sim, Role::Button, "Cancel");
    assert!(mentions(&sim, "Add another account"));
    click(&ui, &mut sim, Role::Button, "Next");
    assert_eq!(step_of(&ui), SetupStep::Done);
    click(&ui, &mut sim, Role::Button, "Close setup");
    assert!(ui.with_state(|s| s.setup.is_none()));
}

/// Back, Close setup and Escape back out of the add-account page first, so the account shows
/// again and the wizard never goes on, or closes, with the page still open. The page has its own
/// Continue, so the wizard shows no Next while it is open.
#[test]
fn leaving_the_wizard_from_the_add_account_page_cancels_it() {
    let _guard = serial();
    for button in ["Back", "Close setup", "Escape"] {
        let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
        ui.dispatch(Command::StartSetup {
            step: SetupStep::SignIn,
            again: true,
        });
        settle(&ui, &mut sim);
        click(&ui, &mut sim, Role::Button, "Add another account");
        assert!(
            mentions(&sim, "Homeserver"),
            "{button}: the server page shows"
        );
        assert!(
            sim.find(Role::Button, Some("Next")).is_err(),
            "{button}: one Next, the page's Continue"
        );
        if button == "Escape" {
            press(&ui, &mut sim, UiKey::Escape);
        } else {
            click(&ui, &mut sim, Role::Button, button);
        }
        assert_eq!(
            ui.with_state(|s| s.auth.clone()),
            gacast_core::AuthState::Ready,
            "{button}"
        );
        assert!(
            sim.find(Role::Button, Some("Cancel")).is_err(),
            "{button}: the add-account page is gone"
        );
        match button {
            "Back" => assert_eq!(step_of(&ui), SetupStep::Appearance),
            _ => {
                assert!(ui.with_state(|s| s.setup.is_none()), "{button}");
                assert!(!mentions(&sim, "Step 3 of 4"));
                // Settings is where a run again came from, not the add-account page.
                assert!(!mentions(&sim, "Sign in to gacast"));
            }
        }
    }
}

/// The embedded sign-in page has its own Next, so the wizard shows only one while nobody is
/// signed in.
#[test]
fn the_sign_in_step_has_one_next_while_the_page_shows() {
    let _guard = serial();
    let (ui, mut sim, _sink) = wizard(SetupStep::SignIn);
    ui.choose_language(Language::De);
    settle(&ui, &mut sim);
    let next = common::button_names(&sim)
        .iter()
        .filter(|name| *name == "Weiter")
        .count();
    assert_eq!(next, 1);
    assert!(mentions(&sim, "Später anmelden"));
}

/// While an added account's password sign-in is on its way, the wizard's buttons are disabled
/// and Escape does nothing: the answer lands on the Sign in step that asked for it.
#[test]
fn the_wizard_waits_for_an_added_account_sign_in_on_its_way() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    ui.dispatch(Command::StartSetup {
        step: SetupStep::SignIn,
        again: true,
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Add another account");
    discover(&ui, &mut sim, vec![LoginMethod::Password]);
    type_into(&ui, &mut sim, "Username", "bob");
    type_into(&ui, &mut sim, "Password", "correct horse");
    click(&ui, &mut sim, Role::Button, "Sign in");
    assert!(
        sink.commands()
            .iter()
            .any(|c| matches!(c, Command::Login { .. })),
        "{:?}",
        sink.commands()
    );
    assert!(
        ui.with_state(|s| s.pending.contains(&gacast_core::PendingOp::Login)),
        "the sign-in is on its way"
    );
    for button in ["Back", "Close setup", "Escape"] {
        if button == "Escape" {
            press(&ui, &mut sim, UiKey::Escape);
        } else {
            assert!(disabled(&sim, button), "{button} is disabled");
            // A click on it changes nothing.
            let _ = sim.click(Role::Button, Some(button));
            settle(&ui, &mut sim);
        }
        assert_eq!(step_of(&ui), SetupStep::SignIn, "{button}");
        assert!(mentions(&sim, "Username"), "{button}: the page stays");
        assert!(
            !sink.commands().contains(&Command::CancelLogin),
            "{button}: {:?}",
            sink.commands()
        );
    }
    // The answer comes: the buttons work again.
    ui.apply_event(Event::AuthFailed(common::raw("wrong password")));
    settle(&ui, &mut sim);
    assert!(!disabled(&sim, "Back"));
    click(&ui, &mut sim, Role::Button, "Back");
    assert_eq!(step_of(&ui), SetupStep::Appearance);
}

fn disabled(sim: &Simulator, name: &str) -> bool {
    common::flatten(&sim.tree())
        .iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no button {name:?}"))
        .state
        .iter()
        .any(|s| s == "disabled")
}

#[test]
fn keyboard_alone_goes_through_all_four_steps() {
    let _guard = serial();
    let (ui, mut sim, _sink) = wizard(SetupStep::Language);
    // Language: Tab enters the list on the chosen radio, Down moves, Space picks.
    tab(&ui, &mut sim);
    assert_eq!(focused(&sim), ("radio".to_owned(), "English".to_owned()));
    press(&ui, &mut sim, UiKey::Down { shift: false });
    assert_eq!(focused(&sim), ("radio".to_owned(), "Deutsch".to_owned()));
    press(&ui, &mut sim, UiKey::Space { shift: false });
    assert_eq!(ui.language(), Language::De);
    // The window was rebuilt in German and the keyboard stayed on the radio.
    assert_eq!(focused(&sim), ("radio".to_owned(), "Deutsch".to_owned()));
    tab_to(&ui, &mut sim, "button", "Weiter");
    press(&ui, &mut sim, UiKey::Enter);
    assert_eq!(step_of(&ui), SetupStep::Appearance);
    // Appearance: each card is a stop of its own, Tab moves on and Space picks.
    tab(&ui, &mut sim);
    assert_eq!(focused(&sim).0, "radio");
    let follow = format!("Dem System folgen ({})", "Hell");
    assert_eq!(focused(&sim).1, follow);
    // The colours come first, then the two sizes.
    let at = LayoutId::iter()
        .filter(|id| !matches!(id, LayoutId::Compact | LayoutId::Large))
        .position(|id| id == LayoutId::Night)
        .unwrap();
    for _ in 0..at {
        tab(&ui, &mut sim);
    }
    assert_eq!(focused(&sim), ("radio".to_owned(), "Nacht".to_owned()));
    press(&ui, &mut sim, UiKey::Space { shift: false });
    assert_eq!(ui.layout_id(), LayoutId::Night);
    // The window was rebuilt in Night and the keyboard stayed on the radio.
    assert_eq!(focused(&sim), ("radio".to_owned(), "Nacht".to_owned()));
    tab_to(&ui, &mut sim, "button", "Weiter");
    press(&ui, &mut sim, UiKey::Enter);
    assert_eq!(step_of(&ui), SetupStep::SignIn);
    // Sign in: the server field is first. The page's own Weiter is the only one, and Enter on it
    // reaches the methods page inside the wizard frame.
    tab_to(&ui, &mut sim, "text_input", &ui.t("login.homeserver"));
    type_into(&ui, &mut sim, &ui.t("login.homeserver"), common::SERVER);
    tab_to(&ui, &mut sim, "button", "Weiter");
    press(&ui, &mut sim, UiKey::Enter);
    ui.apply_event(Event::ServerDiscovered {
        server: common::SERVER.to_owned(),
        methods: vec![LoginMethod::Password],
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Schritt 3 von 4"));
    assert!(mentions(&sim, &ui.t("login.password")));
    // Skip the sign-in with Sign in later.
    tab_to(&ui, &mut sim, "button", "Später anmelden");
    press(&ui, &mut sim, UiKey::Enter);
    assert_eq!(step_of(&ui), SetupStep::Done);
    assert!(mentions(&sim, "Nicht angemeldet"));
    tab_to(&ui, &mut sim, "button", "gacast öffnen");
    press(&ui, &mut sim, UiKey::Enter);
    assert!(ui.with_state(|s| s.setup.is_none()));
}

#[test]
fn escape_does_nothing_on_a_first_run_wizard() {
    let _serial = serial();
    let (ui, mut sim, _sink) = wizard(SetupStep::Appearance);
    press(&ui, &mut sim, UiKey::Escape);
    assert_eq!(step_of(&ui), SetupStep::Appearance);
    assert!(mentions(&sim, "Step 2 of 4"));
}

#[test]
fn escape_closes_a_wizard_that_was_run_again() {
    let _serial = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.dispatch(Command::StartSetup {
        step: SetupStep::Language,
        again: true,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Step 1 of 4"));
    press(&ui, &mut sim, UiKey::Escape);
    assert!(ui.with_state(|s| s.setup.is_none()));
    assert!(!mentions(&sim, "Step 1 of 4"));
}
