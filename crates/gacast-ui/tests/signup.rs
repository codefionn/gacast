//! Creating an account on a server that registers people itself: the form shows the fields
//! the server's flows ask for, checks them before anything is sent, and follows the
//! registration through its email and browser steps.

mod common;

use common::{SERVER, click, discover, flatten, mentions, serial, settle, start, type_into};
use gacast_core::{
    AuthState, Command, Core, Event, LoginMethod, PendingOp, Policy, Signup, SignupStage,
    SignupStep,
};
use gacast_ui::Ui;
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

use SignupStage::{Dummy, Email, Terms, Token};

fn signup(flows: Vec<Vec<SignupStage>>) -> Signup {
    Signup {
        flows,
        policies: vec![Policy {
            name: "Terms of Service".into(),
            url: "https://synapse.test/terms".into(),
        }],
    }
}

/// The registration form of a server with `flows`.
fn to_form(flows: Vec<Vec<SignupStage>>) -> (Ui, Simulator, gacast_ui::RecordingSink) {
    let (ui, mut sim, sink) = start(Core::new());
    discover(
        &ui,
        &mut sim,
        vec![LoginMethod::Password, LoginMethod::Register(signup(flows))],
    );
    click(&ui, &mut sim, Role::Button, "Create account");
    (ui, sim, sink)
}

fn fill(ui: &Ui, sim: &mut Simulator, password: &str, confirm: &str) {
    type_into(ui, sim, "Username", "alice");
    type_into(ui, sim, "Password", password);
    type_into(ui, sim, "Confirm password", confirm);
}

fn has(sim: &Simulator, role: &str, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .any(|n| n.role == role && n.name.as_deref() == Some(name))
}

fn registers(sink: &gacast_ui::RecordingSink) -> Vec<Command> {
    sink.commands()
        .into_iter()
        .filter(|c| matches!(c, Command::Register { .. }))
        .collect()
}

#[test]
fn a_server_without_registration_has_no_create_account() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(Core::new());
    discover(&ui, &mut sim, vec![LoginMethod::Password]);
    assert!(has(&sim, "button", "Sign in"));
    assert!(!has(&sim, "button", "Create account"));
}

#[test]
fn an_invite_only_server_asks_for_the_code_and_the_terms() {
    let _guard = serial();
    let (ui, sim, _sink) = to_form(vec![vec![Token, Terms, Dummy]]);
    assert!(matches!(
        ui.with_state(|s| s.auth.clone()),
        AuthState::Register { .. }
    ));
    for (role, name) in [
        ("text_input", "Username"),
        ("password_input", "Password"),
        ("password_input", "Confirm password"),
        ("text_input", "Invite code"),
        ("checkbox", "I accept these terms"),
        ("button", "Terms of Service"),
        ("button", "Create account"),
        ("button", "Back"),
    ] {
        assert!(has(&sim, role, name), "{role} {name} missing");
    }
    assert!(!has(&sim, "text_input", "Email address"));
    // Every flow needs the code: the caption says nothing about it being optional.
    assert!(!mentions(&sim, "Invite code (optional)"));
}

#[test]
fn an_open_server_asks_only_for_the_name_and_password() {
    let _guard = serial();
    let (ui, mut sim, sink) = to_form(vec![vec![Dummy]]);
    assert!(!has(&sim, "text_input", "Invite code"));
    assert!(!has(&sim, "text_input", "Email address"));
    assert!(!has(&sim, "checkbox", "I accept these terms"));
    fill(&ui, &mut sim, "hunter22", "hunter22");
    sim.click(Role::Button, Some("Create account")).unwrap();
    settle(&ui, &mut sim);
    let sent = registers(&sink);
    let [
        Command::Register {
            homeserver,
            username,
            password,
            token: None,
            email: None,
            accept_terms: false,
            flow,
        },
    ] = sent.as_slice()
    else {
        panic!("one plain Register: {sent:?}");
    };
    assert_eq!(homeserver, SERVER);
    assert_eq!(username, "alice");
    assert_eq!(password, "hunter22");
    assert_ne!(*flow, 0, "core names the flow");
    assert!(ui.with_state(|s| s.pending.contains(&PendingOp::Register)));
    assert!(mentions(&sim, "Creating your account"));
    assert!(sim.has_state(Role::Button, Some("Create account"), "disabled"));
    // While it runs, the way out cancels it.
    assert!(has(&sim, "button", "Cancel"));
}

#[test]
fn the_form_says_what_is_missing_and_sends_nothing() {
    let _guard = serial();
    let (ui, mut sim, sink) = to_form(vec![vec![Token, Terms, Dummy]]);
    let says = |sim: &mut Simulator, ui: &Ui, text: &str| {
        sim.click(Role::Button, Some("Create account")).unwrap();
        settle(ui, sim);
        assert!(mentions(sim, text), "expected {text:?}");
    };
    says(
        &mut sim,
        &ui,
        "Enter a username and fill in both password fields.",
    );
    fill(&ui, &mut sim, "hunter22", "hunter23");
    says(&mut sim, &ui, "The passwords don't match.");
    type_into(&ui, &mut sim, "Confirm password", "hunter22");
    says(&mut sim, &ui, "Fill in all required fields.");
    type_into(&ui, &mut sim, "Invite code", "abc123");
    says(&mut sim, &ui, "Accept the terms to continue.");
    assert!(registers(&sink).is_empty());

    sim.click(Role::CheckBox, Some("I accept these terms"))
        .unwrap();
    sim.click(Role::Button, Some("Create account")).unwrap();
    settle(&ui, &mut sim);
    match registers(&sink).as_slice() {
        [
            Command::Register {
                token: Some(token),
                accept_terms: true,
                ..
            },
        ] if token == "abc123" => {}
        other => panic!("expected the code and the terms: {other:?}"),
    }
}

#[test]
fn a_field_only_some_flows_need_is_optional() {
    let _guard = serial();
    let (ui, mut sim, sink) = to_form(vec![vec![Dummy], vec![Token], vec![Email]]);
    assert!(mentions(&sim, "Invite code (optional)"));
    assert!(mentions(&sim, "Email address (optional)"));
    fill(&ui, &mut sim, "hunter22", "hunter22");
    sim.click(Role::Button, Some("Create account")).unwrap();
    settle(&ui, &mut sim);
    assert_eq!(registers(&sink).len(), 1);
}

#[test]
fn the_email_step_waits_and_cancel_keeps_the_form() {
    let _guard = serial();
    let (ui, mut sim, sink) = to_form(vec![vec![Email]]);
    fill(&ui, &mut sim, "hunter22", "hunter22");
    type_into(&ui, &mut sim, "Email address", "alice@example.org");
    sim.click(Role::Button, Some("Create account")).unwrap();
    settle(&ui, &mut sim);
    let Some(Command::Register { flow, email, .. }) = registers(&sink).pop() else {
        panic!("sent");
    };
    assert_eq!(email.as_deref(), Some("alice@example.org"));
    ui.apply_event(Event::SignupStep {
        flow,
        step: SignupStep::CheckEmail {
            address: "alice@example.org".into(),
        },
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Check your email"));
    assert!(mentions(&sim, "alice@example.org"));
    click(&ui, &mut sim, Role::Button, "Cancel");
    assert_eq!(sink.commands().last(), Some(&Command::CancelLogin));
    // Back on the form, with what was typed.
    assert!(has(&sim, "text_input", "Email address"));
    assert!(mentions(&sim, "alice"));
    assert!(ui.with_state(|s| s.pending.is_empty()));
}

#[test]
fn a_browser_step_shows_the_page_to_open() {
    let _guard = serial();
    let (ui, mut sim, sink) = to_form(vec![vec![SignupStage::Browser("m.login.recaptcha".into())]]);
    assert!(mentions(
        &sim,
        "additional verification step in your browser"
    ));
    fill(&ui, &mut sim, "hunter22", "hunter22");
    sim.click(Role::Button, Some("Create account")).unwrap();
    settle(&ui, &mut sim);
    let Some(Command::Register { flow, .. }) = registers(&sink).pop() else {
        panic!("sent");
    };
    let url =
        "https://synapse.test/_matrix/client/v3/auth/m.login.recaptcha/fallback/web?session=s";
    ui.apply_event(Event::LoginBrowserUrl {
        flow,
        server: SERVER.into(),
        url: url.into(),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Finish in your browser"));
    assert!(mentions(&sim, "m.login.recaptcha/fallback/web"));
    assert!(has(&sim, "button", "Open again"));
}

#[test]
fn a_refusal_shows_on_the_form_and_back_returns_to_the_methods() {
    let _guard = serial();
    let (ui, mut sim, sink) = to_form(vec![vec![Token]]);
    fill(&ui, &mut sim, "hunter22", "hunter22");
    type_into(&ui, &mut sim, "Invite code", "wrong");
    sim.click(Role::Button, Some("Create account")).unwrap();
    settle(&ui, &mut sim);
    let Some(Command::Register { flow, .. }) = registers(&sink).pop() else {
        panic!("sent");
    };
    ui.apply_event(Event::LoginFailed {
        flow,
        message: gacast_core::Message::new("signup.bad_token"),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "That invite code isn't valid."));
    assert!(!sim.has_state(Role::Button, Some("Create account"), "disabled"));
    click(&ui, &mut sim, Role::Button, "Back");
    assert!(matches!(
        ui.with_state(|s| s.auth.clone()),
        AuthState::Choose { .. }
    ));
    assert!(has(&sim, "button", "Sign in"));
}
