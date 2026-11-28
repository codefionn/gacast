use crate::login::{IdentityProvider, LoginMethod, ServerFacts, offered_methods};
use crate::model::Protection;
use crate::state::{AuthState, Command, Core, Event, PendingOp};
use crate::{Account, AccountId};

fn oauth() -> LoginMethod {
    LoginMethod::OAuth {
        issuer: "https://auth.x/".into(),
        can_register: true,
    }
}

fn discover(c: &mut Core, server: &str, methods: Vec<LoginMethod>) {
    let cmd = Command::DiscoverServer {
        server: server.into(),
    };
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
    c.apply(Event::ServerDiscovered {
        server: server.into(),
        methods,
    });
}

fn choose(server: &str, methods: Vec<LoginMethod>, error: Option<&'static str>) -> AuthState {
    AuthState::Choose {
        server: server.into(),
        methods,
        error: error.map(Into::into),
    }
}

#[test]
fn discovery_shows_discovering_then_the_methods() {
    let mut c = Core::new();
    let cmd = Command::DiscoverServer {
        server: " h.test ".into(),
    };
    // The forwarded command carries the trimmed name.
    assert_eq!(
        c.dispatch(cmd.clone()),
        Some(Command::DiscoverServer {
            server: "h.test".into()
        })
    );
    assert_eq!(
        c.state.auth,
        AuthState::Discovering {
            server: "h.test".into()
        }
    );
    // A second click while asking is not forwarded again.
    assert_eq!(c.dispatch(cmd), None);
    let methods = vec![oauth(), LoginMethod::DeviceGrant];
    c.apply(Event::ServerDiscovered {
        server: "h.test".into(),
        methods: methods.clone(),
    });
    assert_eq!(c.state.auth, choose("h.test", methods, None));
}

#[test]
fn empty_server_is_not_discovered() {
    let mut c = Core::new();
    assert_eq!(
        c.dispatch(Command::DiscoverServer {
            server: "  ".into()
        }),
        None
    );
    assert!(matches!(c.state.auth, AuthState::SignedOut { .. }));
}

#[test]
fn failed_discovery_returns_to_the_server_field_with_the_reason() {
    let mut c = Core::new();
    c.dispatch(Command::DiscoverServer {
        server: "h.test".into(),
    });
    c.apply(Event::AuthFailed("could not connect".into()));
    assert_eq!(
        c.state.auth,
        AuthState::SignedOut {
            pending: false,
            error: Some("could not connect".into())
        }
    );
    assert_eq!(c.state.login_methods, None);
}

#[test]
fn stale_discovery_answer_is_ignored() {
    let mut c = Core::new();
    c.dispatch(Command::DiscoverServer {
        server: "a.test".into(),
    });
    c.apply(Event::ServerDiscovered {
        server: "b.test".into(),
        methods: vec![LoginMethod::Password],
    });
    assert!(matches!(c.state.auth, AuthState::Discovering { .. }));
}

#[test]
fn stale_discovery_failure_leaves_a_newer_flow_alone() {
    let mut c = Core::new();
    c.dispatch(Command::DiscoverServer {
        server: "a.test".into(),
    });
    c.dispatch(Command::CancelLogin);
    discover(&mut c, "b.test", vec![oauth()]);
    c.dispatch(Command::LoginOAuth {
        flow: 0,
        server: "b.test".into(),
        register: false,
    });
    let before = c.state.clone();
    assert!(c.state.pending.contains(&PendingOp::Login));
    c.apply(Event::DiscoveryFailed {
        server: "a.test".into(),
        error: "timeout".into(),
    });
    assert_eq!(c.state.auth, before.auth);
    assert_eq!(c.state.pending, before.pending);
    // Also while b.test is still being discovered.
    let mut c = Core::new();
    c.dispatch(Command::DiscoverServer {
        server: "a.test".into(),
    });
    c.dispatch(Command::CancelLogin);
    c.dispatch(Command::DiscoverServer {
        server: "b.test".into(),
    });
    c.apply(Event::DiscoveryFailed {
        server: "a.test".into(),
        error: "timeout".into(),
    });
    assert!(matches!(c.state.auth, AuthState::Discovering { .. }));
    c.apply(Event::DiscoveryFailed {
        server: "b.test".into(),
        error: "down".into(),
    });
    assert_eq!(
        c.state.auth,
        AuthState::SignedOut {
            pending: false,
            error: Some("down".into())
        }
    );
}

#[test]
fn oauth_servers_offer_neither_password_nor_registration() {
    let m = offered_methods(ServerFacts {
        oauth: Some(("https://auth.x/".into(), true, true)),
        password: true,
        sso: vec![IdentityProvider {
            id: "dex".into(),
            name: "Dex".into(),
        }],
        qr: true,
        signup: None,
    });
    assert_eq!(m, vec![oauth(), LoginMethod::DeviceGrant, LoginMethod::Qr]);
    assert!(!m.contains(&LoginMethod::Password));

    let m = offered_methods(ServerFacts {
        oauth: Some(("https://auth.x/".into(), false, false)),
        password: true,
        sso: vec![],
        qr: false,
        signup: None,
    });
    assert_eq!(
        m,
        vec![LoginMethod::OAuth {
            issuer: "https://auth.x/".into(),
            can_register: false
        }]
    );
}

#[test]
fn password_and_sso_servers_list_both() {
    let providers = vec![IdentityProvider {
        id: "dex".into(),
        name: "Dex".into(),
    }];
    let m = offered_methods(ServerFacts {
        oauth: None,
        password: true,
        sso: providers.clone(),
        qr: true,
        signup: None,
    });
    // QR login needs an authorization server.
    assert_eq!(
        m,
        vec![LoginMethod::Sso { providers }, LoginMethod::Password]
    );
    assert!(offered_methods(ServerFacts::default()).is_empty());
}

#[test]
fn core_refuses_password_login_and_registration_on_an_oauth_server() {
    let mut c = Core::new();
    discover(&mut c, "h.test", vec![oauth()]);
    for cmd in [
        Command::Login {
            homeserver: "h.test".into(),
            username: "u".into(),
            password: "p".into(),
        },
        Command::register("h.test", "u", "p"),
    ] {
        assert_eq!(c.dispatch(cmd), None);
    }
    assert!(c.state.pending.is_empty());
    assert!(matches!(c.state.auth, AuthState::Choose { .. }));
}

#[test]
fn password_login_stays_in_the_choice_and_fails_back_into_it() {
    let mut c = Core::new();
    let methods = vec![LoginMethod::Password];
    discover(&mut c, "h.test", methods.clone());
    let login = Command::Login {
        homeserver: "h.test".into(),
        username: "u".into(),
        password: "p".into(),
    };
    assert_eq!(c.dispatch(login.clone()), Some(login.clone()));
    assert!(c.state.pending.contains(&PendingOp::Login));
    assert_eq!(c.state.auth, choose("h.test", methods.clone(), None));
    assert_eq!(c.dispatch(login), None);
    c.apply(Event::AuthFailed("bad".into()));
    assert!(c.state.pending.is_empty());
    assert_eq!(c.state.auth, choose("h.test", methods, Some("bad")));
}

#[test]
fn flow_commands_need_the_method_to_be_offered() {
    let mut c = Core::new();
    // Nothing discovered yet.
    assert_eq!(
        c.dispatch(Command::LoginOAuth {
            flow: 0,
            server: "h.test".into(),
            register: false
        }),
        None
    );
    discover(
        &mut c,
        "h.test",
        vec![LoginMethod::OAuth {
            issuer: "https://auth.x/".into(),
            can_register: false,
        }],
    );
    // No registration without `can_register`; no SSO or device grant here.
    assert_eq!(
        c.dispatch(Command::LoginOAuth {
            flow: 0,
            server: "h.test".into(),
            register: true
        }),
        None
    );
    assert_eq!(
        c.dispatch(Command::LoginSso {
            flow: 0,
            server: "h.test".into(),
            provider: None
        }),
        None
    );
    assert_eq!(
        c.dispatch(Command::LoginDeviceGrant {
            flow: 0,
            server: "h.test".into()
        }),
        None
    );
    // Another server than the discovered one.
    assert_eq!(
        c.dispatch(Command::LoginOAuth {
            flow: 0,
            server: "other.test".into(),
            register: false
        }),
        None
    );
    let go = Command::LoginOAuth {
        flow: 0,
        server: "h.test".into(),
        register: false,
    };
    // Core names the flow.
    assert_eq!(
        c.dispatch(go.clone()),
        Some(Command::LoginOAuth {
            flow: 1,
            server: "h.test".into(),
            register: false,
        })
    );
    assert!(c.state.pending.contains(&PendingOp::Login));
    // Not forwarded twice.
    assert_eq!(c.dispatch(go), None);
}

#[test]
fn browser_wait_cancel_returns_to_the_choice() {
    let mut c = Core::new();
    let methods = vec![oauth(), LoginMethod::DeviceGrant];
    discover(&mut c, "h.test", methods.clone());
    let go = Command::LoginOAuth {
        flow: 0,
        server: "h.test".into(),
        register: true,
    };
    assert!(c.dispatch(go).is_some());
    c.apply(Event::LoginBrowserUrl {
        flow: 1,
        server: "h.test".into(),
        url: "https://auth.x/authorize?x=1".into(),
    });
    assert_eq!(
        c.state.auth,
        AuthState::WaitingForBrowser {
            server: "h.test".into(),
            url: "https://auth.x/authorize?x=1".into()
        }
    );
    assert_eq!(c.dispatch(Command::CancelLogin), Some(Command::CancelLogin));
    assert_eq!(c.state.auth, choose("h.test", methods.clone(), None));
    assert!(c.state.pending.is_empty());
    // A URL that arrives after the cancel does not bring the wait back.
    c.apply(Event::LoginBrowserUrl {
        flow: 1,
        server: "h.test".into(),
        url: "https://auth.x/late".into(),
    });
    assert_eq!(c.state.auth, choose("h.test", methods, None));
}

#[test]
fn device_grant_states_and_failure() {
    let mut c = Core::new();
    let methods = vec![oauth(), LoginMethod::DeviceGrant];
    discover(&mut c, "h.test", methods.clone());
    assert!(
        c.dispatch(Command::LoginDeviceGrant {
            flow: 0,
            server: "h.test".into()
        })
        .is_some()
    );
    c.apply(Event::LoginDeviceCode {
        flow: 1,
        server: "h.test".into(),
        user_code: "ABCD-EFGH".into(),
        verification_uri: "https://auth.x/device".into(),
        expires_at: 1_000,
    });
    assert_eq!(
        c.state.auth,
        AuthState::DeviceGrant {
            server: "h.test".into(),
            user_code: "ABCD-EFGH".into(),
            verification_uri: "https://auth.x/device".into(),
            expires_at: 1_000
        }
    );
    // The code expired: back in the choice, with the reason.
    c.apply(Event::AuthFailed("The code expired".into()));
    assert_eq!(
        c.state.auth,
        choose("h.test", methods.clone(), Some("The code expired"))
    );
    assert!(c.state.pending.is_empty());

    // Cancel while the code is shown.
    c.dispatch(Command::LoginDeviceGrant {
        flow: 0,
        server: "h.test".into(),
    });
    c.apply(Event::LoginDeviceCode {
        flow: 1,
        server: "h.test".into(),
        user_code: "X".into(),
        verification_uri: "https://auth.x/device".into(),
        expires_at: 1,
    });
    assert!(c.dispatch(Command::CancelLogin).is_some());
    assert_eq!(c.state.auth, choose("h.test", methods, None));
}

#[test]
fn cancel_in_the_choice_changes_the_server() {
    let mut c = Core::new();
    discover(&mut c, "h.test", vec![LoginMethod::Password]);
    assert_eq!(c.dispatch(Command::CancelLogin), None);
    assert_eq!(
        c.state.auth,
        AuthState::SignedOut {
            pending: false,
            error: None
        }
    );
    assert_eq!(c.state.login_methods, None);
}

#[test]
fn cancel_before_the_browser_url_arrives_stops_the_start() {
    let mut c = Core::new();
    discover(&mut c, "h.test", vec![oauth()]);
    c.dispatch(Command::LoginOAuth {
        flow: 0,
        server: "h.test".into(),
        register: false,
    });
    assert_eq!(c.dispatch(Command::CancelLogin), Some(Command::CancelLogin));
    assert!(c.state.pending.is_empty());
    assert!(matches!(c.state.auth, AuthState::Choose { .. }));
}

#[test]
fn signing_in_clears_the_choice() {
    let mut c = Core::new();
    discover(&mut c, "h.test", vec![oauth()]);
    c.dispatch(Command::LoginOAuth {
        flow: 0,
        server: "h.test".into(),
        register: false,
    });
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    assert_eq!(c.state.auth, AuthState::Ready);
    assert_eq!(c.state.login_methods, None);
    assert!(c.state.pending.is_empty());
}

#[test]
fn cancel_does_not_forward_a_password_login() {
    let mut c = Core::new();
    discover(&mut c, "h.test", vec![LoginMethod::Password]);
    c.dispatch(Command::Login {
        homeserver: "h.test".into(),
        username: "a".into(),
        password: "p".into(),
    });
    assert_eq!(c.dispatch(Command::CancelLogin), None);
    assert!(c.state.pending.contains(&PendingOp::Login));
}

#[test]
fn cancel_before_the_first_answer_is_forwarded_for_a_flow() {
    let mut c = Core::new();
    discover(&mut c, "h.test", vec![oauth()]);
    c.dispatch(Command::LoginOAuth {
        flow: 0,
        server: "h.test".into(),
        register: false,
    });
    assert_eq!(c.dispatch(Command::CancelLogin), Some(Command::CancelLogin));
    assert!(c.state.pending.is_empty());
}

#[test]
fn a_cancelled_flows_late_events_do_not_reach_the_next_flow() {
    let mut c = Core::new();
    let methods = vec![oauth(), LoginMethod::DeviceGrant];
    discover(&mut c, "h.test", methods.clone());
    let go = Command::LoginOAuth {
        flow: 0,
        server: "h.test".into(),
        register: false,
    };
    let Some(Command::LoginOAuth { flow: first, .. }) = c.dispatch(go.clone()) else {
        panic!("flow 1 not started");
    };
    // Cancelled before its URL arrived, then a second flow starts.
    assert!(c.dispatch(Command::CancelLogin).is_some());
    let Some(Command::LoginOAuth { flow: second, .. }) = c.dispatch(go) else {
        panic!("flow 2 not started");
    };
    assert_ne!(first, second);
    c.apply(Event::LoginBrowserUrl {
        flow: first,
        server: "h.test".into(),
        url: "https://auth.x/old".into(),
    });
    assert_eq!(c.state.auth, choose("h.test", methods.clone(), None));
    // Its failure does not end flow 2 either.
    c.apply(Event::LoginFailed {
        flow: first,
        message: "old".into(),
    });
    assert!(c.state.pending.contains(&PendingOp::Login));
    c.apply(Event::LoginBrowserUrl {
        flow: second,
        server: "h.test".into(),
        url: "https://auth.x/new".into(),
    });
    assert_eq!(
        c.state.auth,
        AuthState::WaitingForBrowser {
            server: "h.test".into(),
            url: "https://auth.x/new".into()
        }
    );
    c.apply(Event::LoginFailed {
        flow: second,
        message: "denied".into(),
    });
    assert_eq!(c.state.auth, choose("h.test", methods, Some("denied")));
}

#[test]
fn discovery_cancels_a_pending_flow() {
    let mut c = Core::new();
    let methods = vec![oauth()];
    discover(&mut c, "h.test", methods.clone());
    let go = Command::LoginOAuth {
        flow: 0,
        server: "h.test".into(),
        register: false,
    };
    assert!(c.dispatch(go.clone()).is_some());
    let ask = Command::DiscoverServer {
        server: "h.test".into(),
    };
    assert_eq!(
        c.dispatch(ask),
        Some(Command::DiscoverServer {
            server: "h.test".into(),
        })
    );
    assert!(!c.state.pending.contains(&PendingOp::Login));
    c.apply(Event::ServerDiscovered {
        server: "h.test".into(),
        methods,
    });
    assert!(c.dispatch(go).is_some(), "LoginOAuth is accepted again");
}

#[test]
fn an_ended_session_shows_the_sign_in_with_the_message() {
    let mut c = Core::new();
    let id = AccountId::new("@a:h.test").unwrap();
    c.apply(Event::SignedIn(Account {
        id: id.clone(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    assert_eq!(c.state.active_account, Some(id.clone()));
    c.apply(Event::SessionEnded {
        account: id,
        message: "Your session ended. Sign in again.".into(),
    });
    assert!(c.state.accounts.is_empty());
    assert_eq!(c.state.active_account, None);
    assert_eq!(c.state.login_server.as_deref(), Some("http://h"));
    assert_eq!(
        c.state.auth,
        AuthState::SignedOut {
            pending: false,
            error: Some("Your session ended. Sign in again.".into())
        }
    );
}

#[test]
fn a_restore_waits_in_place_of_the_sign_in_until_it_answers() {
    let signed_out = AuthState::SignedOut {
        pending: false,
        error: None,
    };
    // Signed in: the wait ends in the shell.
    let mut c = Core::new();
    c.apply(Event::Restoring(true));
    assert_eq!(c.state.auth, AuthState::Restoring);
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:h.test").unwrap(),
        homeserver: "https://h.test".into(),
        display_name: None,
        protection: Protection::SecretStore {
            backend: "memory".into(),
        },
        sign_in: crate::model::SignIn::Password,
    }));
    assert_eq!(c.state.auth, AuthState::Ready);
    // A late "none came back" leaves the account alone.
    c.apply(Event::Restoring(false));
    assert_eq!(c.state.auth, AuthState::Ready);

    // Nothing came back: the sign-in, with no error.
    let mut c = Core::new();
    c.apply(Event::Restoring(true));
    c.apply(Event::Restoring(false));
    assert_eq!(c.state.auth, signed_out);

    // A failure: the sign-in with the reason.
    let mut c = Core::new();
    c.apply(Event::Restoring(true));
    c.apply(Event::AuthFailed("app.key_missing".into()));
    assert_eq!(
        c.state.auth,
        AuthState::SignedOut {
            pending: false,
            error: Some("app.key_missing".into()),
        }
    );
}

#[test]
fn a_restore_does_not_take_over_a_sign_in_under_way() {
    let mut c = Core::new();
    discover(&mut c, "h.test", vec![LoginMethod::Password]);
    let before = c.state.auth.clone();
    c.apply(Event::Restoring(true));
    assert_eq!(c.state.auth, before);
}
