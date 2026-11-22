//! Clicking Sign in locks the form in the same frame. The status and error
//! lines exist only when set, so the screen is built again for them, one
//! sync later.

mod common;

use common::{
    SERVER, button_names, click, discover, flatten, mentions, open_tab, serial, settle, start,
    to_password_form, type_into,
};
use gacast_core::{Command, Core, Event, IdentityProvider, LoginMethod, PendingOp};
use schnellui::a11y::Role;

fn status_values(sim: &schnellui::testing::Simulator) -> Vec<String> {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "status")
        .filter_map(|n| n.value.clone())
        .collect()
}

fn sign_in_disabled(sim: &schnellui::testing::Simulator) -> bool {
    sim.has_state(Role::Button, Some("Sign in"), "disabled")
}

#[test]
fn clicking_sign_in_shows_pending_in_the_same_frame() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    to_password_form(&ui, &mut sim);
    sink.clear();

    sim.focus(Role::TextInput, Some("Username"))
        .expect("username field");
    sim.type_text("alice");
    sim.focus(Role::PasswordInput, Some("Password"))
        .expect("password field");
    sim.type_text("hunter22");

    assert!(!sign_in_disabled(&sim));
    assert!(!status_values(&sim).iter().any(|v| v.contains("Contacting")));

    // One click: handler, then one frame. No sync call, no extra frame.
    sim.click(Role::Button, Some("Sign in"))
        .expect("click Sign in");
    assert!(
        sign_in_disabled(&sim),
        "Sign in must be disabled in the frame of the click"
    );
    settle(&ui, &mut sim);

    assert!(
        status_values(&sim)
            .iter()
            .any(|v| v.contains("Contacting the homeserver")),
        "pending text missing: {:?}",
        status_values(&sim)
    );
    assert!(
        sign_in_disabled(&sim),
        "Sign in must be disabled while pending"
    );
    // The sign-in cannot be stopped, so Create account is not shown greyed out while it runs.
    assert!(sim.find(Role::Button, Some("Create account")).is_err());
    assert!(ui.with_state(|s| s.pending.contains(&PendingOp::Login)));
    assert_eq!(sink.commands(), vec![login("hunter22")]);

    // A second click while pending sends nothing.
    let _ = sim.click(Role::Button, Some("Sign in"));
    assert_eq!(sink.commands().len(), 1);
}

#[test]
fn failure_shows_the_error_and_re_enables_the_form() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    to_password_form(&ui, &mut sim);
    type_into(&ui, &mut sim, "Username", "alice");
    type_into(&ui, &mut sim, "Password", "nope");
    sim.click(Role::Button, Some("Sign in")).expect("click");

    ui.apply_event(Event::AuthFailed(common::raw(
        "Invalid username or password.",
    )));
    settle(&ui, &mut sim);

    assert!(
        status_values(&sim)
            .iter()
            .any(|v| v.contains("Invalid username or password."))
    );
    assert!(!sign_in_disabled(&sim));
}

#[test]
fn empty_form_sends_nothing_and_says_why() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    to_password_form(&ui, &mut sim);
    sink.clear();
    // Sign in has nothing to send while a field is empty. Enter in a field still asks the
    // form, which says what is missing.
    assert!(sign_in_disabled(&sim));
    sim.click(Role::PasswordInput, Some("Password"))
        .expect("password field");
    sim.key(schnellui::UiKey::Enter);
    settle(&ui, &mut sim);
    assert!(sink.commands().is_empty());
    assert!(
        status_values(&sim)
            .iter()
            .any(|v| v.contains("Enter your username and password"))
    );
}

fn login(password: &str) -> Command {
    Command::Login {
        homeserver: SERVER.to_owned(),
        username: "alice".to_owned(),
        password: password.to_owned(),
    }
}

#[test]
fn retry_after_a_validation_error_sends_the_password() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    to_password_form(&ui, &mut sim);
    sink.clear();
    type_into(&ui, &mut sim, "Password", "hunter22");
    assert!(sign_in_disabled(&sim));
    sim.click(Role::PasswordInput, Some("Password"))
        .expect("password field");
    sim.key(schnellui::UiKey::Enter);
    settle(&ui, &mut sim);
    assert!(sink.commands().is_empty());

    type_into(&ui, &mut sim, "Username", "alice");
    assert!(!sign_in_disabled(&sim));
    sim.click(Role::Button, Some("Sign in")).expect("click");
    assert_eq!(sink.commands(), vec![login("hunter22")]);
}

#[test]
fn retry_after_auth_failed_sends_a_second_login() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    to_password_form(&ui, &mut sim);
    sink.clear();
    type_into(&ui, &mut sim, "Username", "alice");
    type_into(&ui, &mut sim, "Password", "hunter22");
    sim.click(Role::Button, Some("Sign in")).expect("click");
    ui.apply_event(Event::AuthFailed(common::raw("Server unreachable")));
    sim.frame();

    sim.click(Role::Button, Some("Sign in")).expect("click");
    assert_eq!(sink.commands(), vec![login("hunter22"), login("hunter22")]);
}

fn oauth() -> Vec<LoginMethod> {
    vec![
        LoginMethod::OAuth {
            issuer: "https://account.synapse.test/".to_owned(),
            can_register: true,
        },
        LoginMethod::DeviceGrant,
    ]
}

fn sso() -> Vec<LoginMethod> {
    vec![
        LoginMethod::Sso {
            providers: vec![
                IdentityProvider {
                    id: "dex".to_owned(),
                    name: "Dex".to_owned(),
                },
                IdentityProvider {
                    id: "gh".to_owned(),
                    name: "GitHub".to_owned(),
                },
            ],
        },
        LoginMethod::Password,
    ]
}

#[test]
fn continue_sends_discover_server_and_shows_pending() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    assert!(sim.find(Role::Button, Some("Continue")).is_ok());
    assert!(sim.find(Role::Button, Some("Sign in")).is_err());
    type_into(&ui, &mut sim, "Homeserver", SERVER);
    assert!(!status_values(&sim).iter().any(|v| v.contains("Checking")));

    // Pending in the same frame as the click.
    sim.click(Role::Button, Some("Continue")).expect("click");
    assert!(sim.has_state(Role::Button, Some("Continue"), "disabled"));
    settle(&ui, &mut sim);
    assert!(
        status_values(&sim)
            .iter()
            .any(|v| v.contains("Checking server")),
        "{:?}",
        status_values(&sim)
    );
    assert!(sim.has_state(Role::Button, Some("Continue"), "disabled"));
    assert_eq!(
        sink.commands(),
        vec![Command::DiscoverServer {
            server: SERVER.to_owned()
        }]
    );
}

#[test]
fn continue_with_an_empty_server_says_why() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    // Continue is off until an address is typed. Enter in the empty field still answers.
    assert!(
        sim.has_state(Role::Button, Some("Continue"), "disabled"),
        "nothing typed, nothing to continue with"
    );
    sim.focus(Role::TextInput, Some("Homeserver"))
        .expect("field");
    sim.key(schnellui::UiKey::Enter);
    settle(&ui, &mut sim);
    assert!(sink.commands().is_empty());
    assert!(
        status_values(&sim)
            .iter()
            .any(|v| v.contains("address of your homeserver"))
    );
}

#[test]
fn a_failed_discovery_shows_inline_and_keeps_the_server() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    type_into(&ui, &mut sim, "Homeserver", SERVER);
    click(&ui, &mut sim, Role::Button, "Continue");
    ui.apply_event(Event::DiscoveryFailed {
        server: SERVER.to_owned(),
        error: common::raw("No Matrix server answered there."),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "No Matrix server answered there."));
    assert_eq!(
        sim.value(Role::TextInput, Some("Homeserver")).as_deref(),
        Some(SERVER)
    );
    assert!(!sim.has_state(Role::Button, Some("Continue"), "disabled"));
}

#[test]
fn oauth_server_shows_only_oauth_methods() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    discover(&ui, &mut sim, oauth());
    let buttons = button_names(&sim);
    for name in [
        "Continue with account.synapse.test",
        "Create account",
        "Sign in with another device",
        "Change server",
    ] {
        assert!(buttons.iter().any(|b| b == name), "{name} in {buttons:?}");
    }
    assert!(!buttons.iter().any(|b| b == "Sign in"));
    assert!(sim.find(Role::TextInput, Some("Username")).is_err());
    assert!(sim.find(Role::PasswordInput, Some("Password")).is_err());
    assert!(mentions(&sim, "synapse.test"));
}

#[test]
fn sso_server_shows_providers_and_the_password_form() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    discover(&ui, &mut sim, sso());
    let buttons = button_names(&sim);
    for name in ["Continue with Dex", "Continue with GitHub", "Sign in"] {
        assert!(buttons.iter().any(|b| b == name), "{name} in {buttons:?}");
    }
    assert!(sim.find(Role::PasswordInput, Some("Password")).is_ok());
    assert!(!buttons.iter().any(|b| b.starts_with("Sign in with")));
}

#[test]
fn a_password_only_server_shows_no_other_method() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    to_password_form(&ui, &mut sim);
    let buttons = button_names(&sim);
    assert!(!buttons.iter().any(|b| b.starts_with("Continue with")));
    assert!(buttons.iter().any(|b| b == "Create account"));
    assert!(sim.find(Role::PasswordInput, Some("Password")).is_ok());
}

#[test]
fn the_method_buttons_send_their_commands() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    discover(&ui, &mut sim, oauth());
    sink.clear();

    click(
        &ui,
        &mut sim,
        Role::Button,
        "Continue with account.synapse.test",
    );
    assert_eq!(
        sink.commands(),
        vec![Command::LoginOAuth {
            flow: 1,
            server: SERVER.to_owned(),
            register: false
        }]
    );
    // The flow is starting: everything is disabled, Cancel is offered.
    assert!(sim.has_state(Role::Button, Some("Create account"), "disabled"));
    click(&ui, &mut sim, Role::Button, "Cancel");
    assert_eq!(sink.commands().last(), Some(&Command::CancelLogin));
    assert!(!sim.has_state(Role::Button, Some("Create account"), "disabled"));

    sink.clear();
    click(&ui, &mut sim, Role::Button, "Create account");
    assert_eq!(
        sink.commands(),
        vec![Command::LoginOAuth {
            flow: 2,
            server: SERVER.to_owned(),
            register: true
        }]
    );
    click(&ui, &mut sim, Role::Button, "Cancel");

    sink.clear();
    click(&ui, &mut sim, Role::Button, "Sign in with another device");
    assert_eq!(
        sink.commands(),
        vec![Command::LoginDeviceGrant {
            flow: 3,
            server: SERVER.to_owned()
        }]
    );
}

#[test]
fn an_sso_button_sends_its_provider() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    discover(&ui, &mut sim, sso());
    sink.clear();
    click(&ui, &mut sim, Role::Button, "Continue with GitHub");
    assert_eq!(
        sink.commands(),
        vec![Command::LoginSso {
            flow: 1,
            server: SERVER.to_owned(),
            provider: Some("gh".to_owned())
        }]
    );
}

#[test]
fn cancel_on_the_waiting_screen_returns_to_the_methods() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    discover(&ui, &mut sim, oauth());
    click(
        &ui,
        &mut sim,
        Role::Button,
        "Continue with account.synapse.test",
    );
    ui.apply_event(Event::LoginBrowserUrl {
        flow: 1,
        server: SERVER.to_owned(),
        url: "https://account.synapse.test/authorize?state=1".to_owned(),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Finish sign-in in your browser"));
    assert!(mentions(
        &sim,
        "https://account.synapse.test/authorize?state=1"
    ));
    assert!(sim.find(Role::Button, Some("Open again")).is_ok());

    click(&ui, &mut sim, Role::Button, "Cancel");
    assert_eq!(sink.commands().last(), Some(&Command::CancelLogin));
    assert!(sim.find(Role::Button, Some("Open again")).is_err());
    assert!(
        button_names(&sim)
            .iter()
            .any(|b| b == "Continue with account.synapse.test")
    );
}

#[test]
fn open_again_hands_the_link_to_the_browser() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let log = opened.clone();
    ui.set_url_opener(move |url| log.borrow_mut().push(url.to_owned()));
    discover(&ui, &mut sim, oauth());
    click(
        &ui,
        &mut sim,
        Role::Button,
        "Continue with account.synapse.test",
    );
    ui.apply_event(Event::LoginBrowserUrl {
        flow: 1,
        server: SERVER.to_owned(),
        url: "https://account.synapse.test/authorize?state=1".to_owned(),
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, "Open again");
    assert_eq!(
        *opened.borrow(),
        vec!["https://account.synapse.test/authorize?state=1".to_owned()]
    );
}

#[test]
fn the_device_screen_shows_the_code_and_cancel_returns() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    ui.set_clock(|| 1_000_000);
    discover(&ui, &mut sim, oauth());
    click(&ui, &mut sim, Role::Button, "Sign in with another device");
    ui.apply_event(Event::LoginDeviceCode {
        flow: 1,
        server: SERVER.to_owned(),
        user_code: "ABCD-1234".to_owned(),
        verification_uri: "https://account.synapse.test/link".to_owned(),
        expires_at: 1_000_000 + 125_000,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "ABCD-1234"));
    assert!(mentions(&sim, "https://account.synapse.test/link"));
    assert!(mentions(&sim, "The code expires in 2 minutes"));

    // The countdown follows the clock.
    ui.set_clock(|| 1_000_000 + 100_000);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "The code expires in less than a minute"));

    click(&ui, &mut sim, Role::Button, "Cancel");
    assert_eq!(sink.commands().last(), Some(&Command::CancelLogin));
    assert!(!mentions(&sim, "ABCD-1234"));
    assert!(
        sim.find(Role::Button, Some("Sign in with another device"))
            .is_ok()
    );
}

#[test]
fn a_failed_flow_shows_the_reason_on_the_methods() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    discover(&ui, &mut sim, oauth());
    click(
        &ui,
        &mut sim,
        Role::Button,
        "Continue with account.synapse.test",
    );
    ui.apply_event(Event::AuthFailed(common::raw("The sign-in was refused.")));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "The sign-in was refused."));
    assert!(
        sim.find(Role::Button, Some("Sign in with another device"))
            .is_ok()
    );
}

#[test]
fn change_server_returns_to_step_one_and_forgets_the_password() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    to_password_form(&ui, &mut sim);
    type_into(&ui, &mut sim, "Password", "hunter22");
    click(&ui, &mut sim, Role::Button, "Change server");
    assert!(sim.find(Role::Button, Some("Continue")).is_ok());
    assert!(sim.find(Role::Button, Some("Sign in")).is_err());
    assert_eq!(
        sim.value(Role::TextInput, Some("Homeserver")).as_deref(),
        Some(SERVER)
    );
    // The password does not come back with the next server.
    discover(&ui, &mut sim, vec![LoginMethod::Password]);
    assert_eq!(
        sim.value(Role::PasswordInput, Some("Password"))
            .unwrap_or_default(),
        ""
    );
}

#[test]
fn idle_sign_in_screens_have_no_empty_status_or_error_lines() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    assert!(status_values(&sim).is_empty(), "{:?}", status_values(&sim));
    discover(&ui, &mut sim, oauth());
    assert!(status_values(&sim).is_empty(), "{:?}", status_values(&sim));
}

#[test]
fn cancel_while_checking_the_server_sends_cancel_login() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    type_into(&ui, &mut sim, "Homeserver", SERVER);
    assert!(sim.find(Role::Button, Some("Cancel")).is_err());
    click(&ui, &mut sim, Role::Button, "Continue");
    assert!(mentions(&sim, "Checking server\u{2026}"));
    click(&ui, &mut sim, Role::Button, "Cancel");
    assert_eq!(sink.commands().last(), Some(&Command::CancelLogin));
    assert!(!mentions(&sim, "Checking server"));
    assert!(!sim.has_state(Role::Button, Some("Continue"), "disabled"));
    assert_eq!(
        sim.value(Role::TextInput, Some("Homeserver")).as_deref(),
        Some(SERVER)
    );
}

#[test]
fn the_device_code_has_a_name_and_the_link_stays_the_link() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    ui.set_clock(|| 1_000_000);
    discover(&ui, &mut sim, oauth());
    click(&ui, &mut sim, Role::Button, "Sign in with another device");
    ui.apply_event(Event::LoginDeviceCode {
        flow: 1,
        server: SERVER.to_owned(),
        user_code: "ABCD-1234".to_owned(),
        verification_uri: "https://account.synapse.test/link".to_owned(),
        expires_at: 1_000_000 + 125_000,
    });
    settle(&ui, &mut sim);
    let code = flatten(&sim.tree())
        .into_iter()
        .find(|n| n.name.as_deref() == Some("Sign-in code"))
        .map(|n| n.value.clone());
    assert_eq!(code, Some(Some("ABCD-1234".to_owned())));

    // The browser-wait link is plain words, not a field: nothing can change it.
    click(&ui, &mut sim, Role::Button, "Cancel");
    click(
        &ui,
        &mut sim,
        Role::Button,
        "Continue with account.synapse.test",
    );
    ui.apply_event(Event::LoginBrowserUrl {
        flow: 2,
        server: SERVER.to_owned(),
        url: "https://account.synapse.test/authorize?state=1".to_owned(),
    });
    settle(&ui, &mut sim);
    assert!(sim.find(Role::TextInput, Some("Sign-in link")).is_err());
    assert!(
        flatten(&sim.tree())
            .into_iter()
            .any(|n| n.name.as_deref() == Some("https://account.synapse.test/authorize?state=1"))
    );
}

#[test]
fn an_ended_session_shows_its_server_next_to_the_message() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    let account = gacast_ui::fixtures::account();
    let (id, server) = (account.id.clone(), account.homeserver.clone());
    ui.apply_event(Event::SignedIn(account));
    settle(&ui, &mut sim);
    ui.apply_event(Event::SessionEnded {
        account: id,
        message: common::raw("Your session ended. Sign in again."),
    });
    settle(&ui, &mut sim);
    let field = flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "text_input" && n.name.as_deref() == Some("Homeserver"))
        .and_then(|n| n.value.clone());
    assert_eq!(field.as_deref(), Some(server.as_str()));
    assert!(mentions(&sim, "Your session ended"));
}

#[test]
fn qr_sign_in_asks_for_two_digits_and_sends_only_valid_ones() {
    use gacast_core::QrPhase;
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    discover(
        &ui,
        &mut sim,
        vec![
            LoginMethod::OAuth {
                issuer: "https://account.synapse.test/".into(),
                can_register: false,
            },
            LoginMethod::Qr,
        ],
    );
    click(&ui, &mut sim, Role::Button, "Sign in with QR code");
    assert!(matches!(
        sink.commands().last(),
        Some(Command::LoginQr { flow: 1, .. })
    ));
    ui.apply_event(Event::LoginQrPhase {
        flow: 1,
        phase: QrPhase::EnterCheckCode,
    });
    settle(&ui, &mut sim);
    sink.clear();

    // Not two digits: nothing is sent and the screen says what is wanted.
    for bad in ["", "4x", "123", "-1"] {
        type_into(&ui, &mut sim, "Check code", bad);
        click(&ui, &mut sim, Role::Button, "Continue");
        assert!(sink.commands().is_empty(), "{bad:?} reached core");
        assert!(mentions(&sim, "Enter the two digits"));
    }
    type_into(&ui, &mut sim, "Check code", "07");
    click(&ui, &mut sim, Role::Button, "Continue");
    assert_eq!(
        sink.commands(),
        [Command::SubmitCheckCode { flow: 1, code: 7 }]
    );
    assert!(mentions(&sim, "Waiting for the other device"));
}

#[test]
fn a_failed_qr_sign_in_shows_why_and_back_returns_to_the_methods() {
    use gacast_core::QrPhase;
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    discover(
        &ui,
        &mut sim,
        vec![
            LoginMethod::OAuth {
                issuer: "https://account.synapse.test/".into(),
                can_register: false,
            },
            LoginMethod::Qr,
        ],
    );
    click(&ui, &mut sim, Role::Button, "Sign in with QR code");
    ui.apply_event(Event::LoginQrPhase {
        flow: 1,
        phase: QrPhase::EnterCheckCode,
    });
    ui.apply_event(Event::LoginFailed {
        flow: 1,
        message: "The verification code did not match. Please start again.".into(),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "The verification code did not match"));
    assert!(button_names(&sim).contains(&"Back".to_owned()));
    sink.clear();
    click(&ui, &mut sim, Role::Button, "Back");
    // The flow is over, so the adapter hears nothing.
    assert!(sink.commands().is_empty());
    assert!(button_names(&sim).contains(&"Sign in with QR code".to_owned()));
}

#[test]
fn losing_the_account_during_a_device_link_cancels_the_grant_first() {
    use gacast_core::LinkDeviceState;
    let _guard = serial();
    let (ui, mut sim, sink) = start(gacast_ui::fixtures::signed_in_with_spaces());
    ui.apply_event(Event::QrLoginOffered(true));
    settle(&ui, &mut sim);
    open_tab(&ui, &mut sim, gacast_ui::SettingsTab::Security);
    click(&ui, &mut sim, Role::Button, "Link a new device");
    ui.apply_event(Event::LinkDevicePhase {
        flow: 1,
        state: LinkDeviceState::EnterCheckCode,
    });
    settle(&ui, &mut sim);
    sink.clear();
    // The session ends while the grant waits for a check code.
    let account = ui.with_state(|s| s.active_account.clone().expect("signed in"));
    ui.apply_event(Event::SignedOut(account));
    assert_eq!(sink.commands(), [Command::CancelLinkDevice]);
    ui.with_state(|s| assert!(s.link_device.is_none()));
}

#[test]
fn enter_in_the_homeserver_field_continues() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    sim.focus(Role::TextInput, Some("Homeserver"))
        .expect("homeserver field");
    sim.type_text(SERVER);
    sim.key(schnellui::UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::DiscoverServer {
            server: SERVER.to_owned()
        }]
    );

    // Enter again while the check runs sends nothing.
    sim.key(schnellui::UiKey::Enter);
    assert_eq!(sink.commands().len(), 1);
}

#[test]
fn enter_in_the_password_field_signs_in() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(Core::new());
    to_password_form(&ui, &mut sim);
    sink.clear();

    sim.focus(Role::TextInput, Some("Username"))
        .expect("username field");
    sim.type_text("alice");
    sim.focus(Role::PasswordInput, Some("Password"))
        .expect("password field");
    sim.type_text("hunter22");
    sim.key(schnellui::UiKey::Enter);
    assert!(
        sign_in_disabled(&sim),
        "Sign in must be disabled in the frame of Enter"
    );
    settle(&ui, &mut sim);
    assert_eq!(sink.commands(), vec![login("hunter22")]);

    // Enter again while pending sends nothing.
    sim.key(schnellui::UiKey::Enter);
    assert_eq!(sink.commands().len(), 1);
}
