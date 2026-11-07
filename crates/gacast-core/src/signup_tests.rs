use crate::login::{
    LoginMethod, Need, Policy, ServerFacts, Signup, SignupInput, SignupStage, SignupStep,
    offered_methods,
};
use crate::message::Message;
use crate::state::{AuthState, Command, Core, Event, PendingOp};
use crate::{Account, AccountId, Protection};

use SignupStage::{Browser, Dummy, Email, Terms, Token};

fn signup(flows: Vec<Vec<SignupStage>>) -> Signup {
    Signup {
        flows,
        policies: vec![Policy {
            name: "Terms of Service".into(),
            url: "https://h.test/terms".into(),
        }],
    }
}

fn input(token: bool, email: bool, terms: bool) -> SignupInput {
    SignupInput {
        token,
        email,
        terms,
    }
}

fn recaptcha() -> SignupStage {
    Browser("m.login.recaptcha".into())
}

#[test]
fn stage_names_round_trip_and_unknown_ones_go_to_the_browser() {
    for stage in [Dummy, Token, Terms, Email, recaptcha()] {
        assert_eq!(SignupStage::from_name(stage.name()), stage);
    }
    assert_eq!(
        SignupStage::from_name("org.matrix.msc3231.login.registration_token"),
        Token
    );
    assert_eq!(
        SignupStage::from_name("m.login.msisdn"),
        Browser("m.login.msisdn".into())
    );
}

#[test]
fn need_says_whether_every_some_or_no_flow_has_a_stage() {
    let s = signup(vec![vec![Token, Terms], vec![Email, Terms]]);
    assert_eq!(s.need(&Terms), Need::Always);
    assert_eq!(s.need(&Token), Need::Optional);
    assert_eq!(s.need(&Email), Need::Optional);
    assert_eq!(s.need(&Dummy), Need::Never);
}

#[test]
fn an_open_server_needs_nothing_from_the_user() {
    let s = signup(vec![vec![Dummy]]);
    assert_eq!(s.pick(SignupInput::default()), Some(&[Dummy][..]));
    assert_eq!(s.missing(SignupInput::default()), None);
    assert!(!s.browser(SignupInput::default()));
}

#[test]
fn an_invite_only_server_needs_the_code() {
    let s = signup(vec![vec![Token]]);
    assert_eq!(s.pick(SignupInput::default()), None);
    assert_eq!(
        s.missing(SignupInput::default()),
        Some(Message::new("signup.need_token"))
    );
    assert_eq!(s.pick(input(true, false, false)), Some(&[Token][..]));
}

#[test]
fn terms_must_be_accepted_where_every_flow_has_them() {
    let s = signup(vec![vec![Token, Terms]]);
    assert_eq!(
        s.missing(input(true, false, false)),
        Some(Message::new("signup.need_terms"))
    );
    // Both missing: no single one would do, so the message names the form.
    assert_eq!(
        s.missing(SignupInput::default()),
        Some(Message::new("signup.need_fields"))
    );
    assert_eq!(s.pick(input(true, false, true)), Some(&[Token, Terms][..]));
}

#[test]
fn a_flow_that_uses_what_the_user_typed_wins() {
    // Open registration, or registration with an invite code that may grant more.
    let s = signup(vec![vec![Dummy], vec![Token]]);
    assert_eq!(s.pick(SignupInput::default()), Some(&[Dummy][..]));
    assert_eq!(s.pick(input(true, false, false)), Some(&[Token][..]));
    // Email or no email.
    let s = signup(vec![vec![Dummy], vec![Email]]);
    assert_eq!(s.pick(input(false, true, false)), Some(&[Email][..]));
}

#[test]
fn flows_without_a_browser_step_come_first() {
    let s = signup(vec![vec![recaptcha(), Terms], vec![Email, Terms]]);
    assert_eq!(s.pick(input(false, true, true)), Some(&[Email, Terms][..]));
    assert!(!s.browser(input(false, true, true)));
    // Without an email the captcha flow is the only one left.
    assert_eq!(
        s.pick(input(false, false, true)),
        Some(&[recaptcha(), Terms][..])
    );
    assert!(s.browser(input(false, false, true)));
}

#[test]
fn a_server_with_no_flows_has_nothing_to_offer() {
    let s = signup(vec![]);
    assert_eq!(
        s.missing(input(true, true, true)),
        Some(Message::new("signup.no_flow"))
    );
}

#[test]
fn registration_is_offered_after_the_password_and_never_next_to_oauth() {
    let s = signup(vec![vec![Dummy]]);
    let facts = ServerFacts {
        password: true,
        signup: Some(s.clone()),
        ..Default::default()
    };
    assert_eq!(
        offered_methods(facts),
        vec![LoginMethod::Password, LoginMethod::Register(s.clone())]
    );
    let facts = ServerFacts {
        oauth: Some(("https://auth.test/".into(), true, false)),
        password: true,
        signup: Some(s),
        ..Default::default()
    };
    assert!(
        !offered_methods(facts)
            .iter()
            .any(|m| matches!(m, LoginMethod::Register(_)))
    );
    // A server that lists no flow is closed.
    let facts = ServerFacts {
        password: true,
        signup: Some(signup(vec![])),
        ..Default::default()
    };
    assert_eq!(offered_methods(facts), vec![LoginMethod::Password]);
}

fn on_form(c: &mut Core, s: &Signup) {
    let methods = vec![LoginMethod::Password, LoginMethod::Register(s.clone())];
    c.dispatch(Command::DiscoverServer {
        server: "h.test".into(),
    });
    c.apply(Event::ServerDiscovered {
        server: "h.test".into(),
        methods,
    });
    assert_eq!(c.dispatch(Command::OpenSignup), None);
    assert_eq!(c.state.auth, form(s, None));
}

fn form(s: &Signup, error: Option<&'static str>) -> AuthState {
    AuthState::Register {
        server: "h.test".into(),
        signup: s.clone(),
        step: SignupStep::Form,
        error: error.map(Into::into),
    }
}

fn register(token: Option<&str>) -> Command {
    Command::Register {
        homeserver: "h.test".into(),
        username: "u".into(),
        password: "p".into(),
        token: token.map(Into::into),
        email: None,
        accept_terms: true,
        flow: 0,
    }
}

#[test]
fn open_signup_needs_a_server_that_registers() {
    let mut c = Core::new();
    c.dispatch(Command::DiscoverServer {
        server: "h.test".into(),
    });
    c.apply(Event::ServerDiscovered {
        server: "h.test".into(),
        methods: vec![LoginMethod::Password],
    });
    let before = c.state.auth.clone();
    assert_eq!(c.dispatch(Command::OpenSignup), None);
    assert_eq!(c.state.auth, before);
}

#[test]
fn a_registration_is_a_flow_that_stays_on_its_form() {
    let mut c = Core::new();
    let s = signup(vec![vec![Token, Terms]]);
    on_form(&mut c, &s);
    let Some(Command::Register { flow, .. }) = c.dispatch(register(Some("code"))) else {
        panic!("forwarded with a flow id");
    };
    assert_ne!(flow, 0);
    assert_eq!(c.state.login_flow, Some(flow));
    assert!(c.state.pending.contains(&PendingOp::Register));
    assert_eq!(c.state.auth, form(&s, None));
    // A second click while it runs is not forwarded.
    assert_eq!(c.dispatch(register(Some("code"))), None);
    // The server failed it: the form shows why, and takes the next try.
    c.apply(Event::LoginFailed {
        flow,
        message: "bad code".into(),
    });
    assert!(c.state.pending.is_empty());
    assert_eq!(c.state.login_flow, None);
    assert_eq!(c.state.auth, form(&s, Some("bad code")));
    let Some(Command::Register { flow: again, .. }) = c.dispatch(register(Some("code2"))) else {
        panic!("a retry is forwarded");
    };
    assert!(again > flow);
    assert_eq!(c.state.auth, form(&s, None), "the retry clears the error");
}

#[test]
fn email_and_browser_steps_show_and_cancel_goes_back_to_the_form() {
    let mut c = Core::new();
    let s = signup(vec![vec![Email, recaptcha()]]);
    on_form(&mut c, &s);
    let Some(Command::Register { flow, .. }) = c.dispatch(register(None)) else {
        panic!("forwarded");
    };
    // An event of another flow changes nothing.
    c.apply(Event::SignupStep {
        flow: flow + 7,
        step: SignupStep::CheckEmail {
            address: "x@y".into(),
        },
    });
    assert_eq!(c.state.auth, form(&s, None));
    c.apply(Event::SignupStep {
        flow,
        step: SignupStep::CheckEmail {
            address: "u@h.test".into(),
        },
    });
    assert!(matches!(
        &c.state.auth,
        AuthState::Register { step: SignupStep::CheckEmail { address }, .. } if address == "u@h.test"
    ));
    c.apply(Event::LoginBrowserUrl {
        flow,
        server: "h.test".into(),
        url: "https://h.test/fallback".into(),
    });
    assert!(matches!(
        &c.state.auth,
        AuthState::Register { step: SignupStep::Browser { url }, .. } if url == "https://h.test/fallback"
    ));
    // Cancel stops the flow and keeps the form.
    assert_eq!(c.dispatch(Command::CancelLogin), Some(Command::CancelLogin));
    assert!(c.state.pending.is_empty());
    assert_eq!(c.state.login_flow, None);
    assert_eq!(c.state.auth, form(&s, None));
    // The flow's late failure does not touch the form.
    c.apply(Event::LoginFailed {
        flow,
        message: "late".into(),
    });
    assert_eq!(c.state.auth, form(&s, None));
    // Cancel on the idle form goes back to the methods.
    assert_eq!(c.dispatch(Command::CancelLogin), None);
    assert!(matches!(c.state.auth, AuthState::Choose { .. }));
}

#[test]
fn a_finished_registration_signs_in() {
    let mut c = Core::new();
    let s = signup(vec![vec![Dummy]]);
    on_form(&mut c, &s);
    c.dispatch(register(None));
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@u:h.test").unwrap(),
        homeserver: "h.test".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    assert_eq!(c.state.auth, AuthState::Ready);
    assert!(c.state.pending.is_empty());
}
