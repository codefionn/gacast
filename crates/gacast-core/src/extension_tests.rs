use crate::Event;
use crate::Message;
use crate::{
    Account, AccountId, Capability, CapabilityGrant, Change, Command, Core, EventId, ExtStatus,
    ExtensionInfo, Panel, PanelItem, PendingOp, Protection, RoomId, UserId,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn info(id: &str, name: &str, caps: &[Capability]) -> ExtensionInfo {
    ExtensionInfo {
        id: id.to_owned(),
        name: name.to_owned(),
        version: "1.0.0".to_owned(),
        description: String::new(),
        enabled: false,
        status: ExtStatus::Disabled,
        capabilities: caps
            .iter()
            .map(|c| CapabilityGrant::requested(*c))
            .collect(),
        last_error: None,
    }
}

fn with(list: Vec<ExtensionInfo>) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::ExtensionsChanged(list));
    c
}

fn panel(ext: &str) -> Panel {
    Panel {
        extension: ext.to_owned(),
        title: "Counter".to_owned(),
        items: vec![
            PanelItem::Text("0".to_owned()),
            PanelItem::Button {
                id: "add".to_owned(),
                label: "Add one".to_owned(),
            },
        ],
    }
}

#[test]
fn extensions_changed_sorts_by_name() {
    let mut c = with(vec![]);
    let ch = c.apply(Event::ExtensionsChanged(vec![
        info("org.b.x", "beta", &[]),
        info("org.a.x", "Alpha", &[]),
    ]));
    assert_eq!(ch, vec![Change::Extensions]);
    let names: Vec<_> = c.state.extensions.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Alpha", "beta"]);
}

#[test]
fn add_extension_is_pending_once_and_forwarded_trimmed() {
    let mut c = with(vec![]);
    assert_eq!(
        c.dispatch(Command::AddExtension { path: "  ".into() }),
        None
    );
    let fwd = c.dispatch(Command::AddExtension {
        path: " /x/ping ".into(),
    });
    assert_eq!(
        fwd,
        Some(Command::AddExtension {
            path: "/x/ping".into()
        })
    );
    assert!(c.state.pending.contains(&PendingOp::AddExtension));
    // A second add while one is in flight is dropped.
    assert_eq!(
        c.dispatch(Command::AddExtension { path: "/y".into() }),
        None
    );
    let ch = c.apply(Event::OpFinished {
        op: PendingOp::AddExtension,
        error: Some("symlink refused".into()),
    });
    assert!(ch.contains(&Change::Pending) && ch.contains(&Change::Error));
    assert_eq!(
        c.state.error_of(PendingOp::AddExtension),
        Some(&Message::new("symlink refused"))
    );
    // The next try clears the old error.
    c.dispatch(Command::AddExtension { path: "/y".into() });
    assert_eq!(c.state.error_of(PendingOp::AddExtension), None);
}

#[test]
fn enable_disable_and_invalid() {
    let mut bad = info("org.bad.x", "bad", &[]);
    bad.status = ExtStatus::Invalid(Message::new("ext.invalid.name"));
    let mut c = with(vec![info("org.a.x", "a", &[Capability::Panel]), bad]);
    let on = Command::EnableExtension {
        id: "org.a.x".into(),
    };
    assert_eq!(c.dispatch(on.clone()), Some(on.clone()));
    assert!(c.state.extensions[0].enabled);
    assert_eq!(c.dispatch(on), None, "already enabled");
    assert_eq!(
        c.dispatch(Command::EnableExtension {
            id: "org.bad.x".into()
        }),
        None,
        "invalid cannot be enabled"
    );
    assert_eq!(
        c.dispatch(Command::EnableExtension { id: "nope".into() }),
        None
    );
    let off = Command::DisableExtension {
        id: "org.a.x".into(),
    };
    assert_eq!(c.dispatch(off.clone()), Some(off));
    assert!(!c.state.extensions[0].enabled);
    assert_eq!(c.state.extensions[0].status, ExtStatus::Disabled);
}

#[test]
fn grants_follow_the_scope_of_the_capability() {
    let mut c = with(vec![info(
        "org.a.x",
        "a",
        &[Capability::MessagesRead, Capability::Panel],
    )]);
    let grant = |capability, room: Option<&str>| Command::GrantCapability {
        id: "org.a.x".into(),
        capability,
        room: room.map(rid),
    };
    // Wrong shapes and capabilities the manifest did not ask for are refused.
    assert_eq!(c.dispatch(grant(Capability::MessagesRead, None)), None);
    assert_eq!(c.dispatch(grant(Capability::Panel, Some("!r:x"))), None);
    assert_eq!(c.dispatch(grant(Capability::Storage, None)), None);

    let g = grant(Capability::MessagesRead, Some("!r:x"));
    assert_eq!(c.dispatch(g.clone()), Some(g.clone()));
    assert_eq!(c.dispatch(g), None, "same room twice");
    let g2 = grant(Capability::MessagesRead, Some("!s:x"));
    assert_eq!(c.dispatch(g2.clone()), Some(g2));
    let e = &c.state.extensions[0];
    assert!(e.has(Capability::MessagesRead, Some(&rid("!r:x"))));
    assert!(e.has(Capability::MessagesRead, Some(&rid("!s:x"))));
    assert!(!e.has(Capability::MessagesRead, Some(&rid("!t:x"))));
    assert!(e.capabilities[0].granted);

    let p = grant(Capability::Panel, None);
    assert_eq!(c.dispatch(p.clone()), Some(p));
    assert!(c.state.extensions[0].has(Capability::Panel, None));

    // Revoking one room keeps the other; revoking the last room ends the grant.
    let r = |room: &str| Command::RevokeCapability {
        id: "org.a.x".into(),
        capability: Capability::MessagesRead,
        room: Some(rid(room)),
    };
    assert!(c.dispatch(r("!r:x")).is_some());
    assert!(c.state.extensions[0].capabilities[0].granted);
    assert_eq!(c.dispatch(r("!r:x")), None, "already revoked");
    assert!(c.dispatch(r("!s:x")).is_some());
    assert!(!c.state.extensions[0].capabilities[0].granted);
    assert!(c.state.extensions[0].capabilities[0].rooms.is_empty());
}

#[test]
fn revoking_the_panel_drops_the_panel() {
    let mut c = with(vec![info("org.a.x", "a", &[Capability::Panel])]);
    c.dispatch(Command::GrantCapability {
        id: "org.a.x".into(),
        capability: Capability::Panel,
        room: None,
    });
    c.apply(Event::ExtensionStatus {
        id: "org.a.x".into(),
        status: ExtStatus::Running,
    });
    c.apply(Event::PanelChanged {
        id: "org.a.x".into(),
        panel: Some(panel("org.a.x")),
    });
    assert_eq!(c.state.panels.len(), 1);
    c.dispatch(Command::RevokeCapability {
        id: "org.a.x".into(),
        capability: Capability::Panel,
        room: None,
    });
    assert!(c.state.panels.is_empty());
}

#[test]
fn restart_only_for_enabled_stopped_extensions() {
    let mut c = with(vec![info("org.a.x", "a", &[])]);
    let restart = Command::RestartExtension {
        id: "org.a.x".into(),
    };
    assert_eq!(c.dispatch(restart.clone()), None, "disabled");
    c.dispatch(Command::EnableExtension {
        id: "org.a.x".into(),
    });
    c.apply(Event::ExtensionStatus {
        id: "org.a.x".into(),
        status: ExtStatus::Running,
    });
    assert_eq!(c.dispatch(restart.clone()), None, "running");
    let ch = c.apply(Event::ExtensionStatus {
        id: "org.a.x".into(),
        status: ExtStatus::Stopped(Message::new("ext.reason.slice")),
    });
    assert_eq!(ch, vec![Change::Extensions]);
    assert_eq!(c.dispatch(restart.clone()), Some(restart));
}

#[test]
fn remove_drops_the_extension_and_its_panel() {
    let mut c = with(vec![info("org.a.x", "a", &[Capability::Panel])]);
    c.dispatch(Command::GrantCapability {
        id: "org.a.x".into(),
        capability: Capability::Panel,
        room: None,
    });
    c.apply(Event::PanelChanged {
        id: "org.a.x".into(),
        panel: Some(panel("org.a.x")),
    });
    let rm = Command::RemoveExtension {
        id: "org.a.x".into(),
    };
    assert_eq!(c.dispatch(rm.clone()), Some(rm.clone()));
    assert!(c.state.extensions.is_empty() && c.state.panels.is_empty());
    assert_eq!(c.dispatch(rm), None);
}

#[test]
fn panels_need_the_grant_and_stop_with_the_extension() {
    let mut c = with(vec![
        info("org.a.x", "a", &[Capability::Panel]),
        info("org.b.x", "b", &[]),
    ]);
    // No panel grant yet: the event is ignored.
    assert!(
        c.apply(Event::PanelChanged {
            id: "org.a.x".into(),
            panel: Some(panel("org.a.x")),
        })
        .is_empty()
    );
    c.dispatch(Command::GrantCapability {
        id: "org.a.x".into(),
        capability: Capability::Panel,
        room: None,
    });
    let ch = c.apply(Event::PanelChanged {
        id: "org.a.x".into(),
        panel: Some(panel("org.a.x")),
    });
    assert_eq!(ch, vec![Change::Panels]);
    // The same panel again changes nothing; a new one replaces it in place.
    assert!(
        c.apply(Event::PanelChanged {
            id: "org.a.x".into(),
            panel: Some(panel("org.a.x")),
        })
        .is_empty()
    );
    // A panel that names another extension is refused.
    assert!(
        c.apply(Event::PanelChanged {
            id: "org.a.x".into(),
            panel: Some(panel("org.b.x")),
        })
        .is_empty()
    );
    assert_eq!(c.state.panels.len(), 1);

    // A button click only goes out for a button that exists.
    let click = |b: &str| Command::PanelButton {
        id: "org.a.x".into(),
        button: b.into(),
    };
    assert_eq!(c.dispatch(click("add")), Some(click("add")));
    assert_eq!(c.dispatch(click("nope")), None);

    let ch = c.apply(Event::ExtensionStatus {
        id: "org.a.x".into(),
        status: ExtStatus::Stopped(Message::new("ext.reason.slice")),
    });
    assert!(ch.contains(&Change::Panels));
    assert!(c.state.panels.is_empty());
}

#[test]
fn extension_error_is_stored_and_cleared() {
    let mut c = with(vec![info("org.a.x", "a", &[])]);
    let ch = c.apply(Event::ExtensionError {
        id: "org.a.x".into(),
        error: Some("boom".into()),
    });
    assert_eq!(ch, vec![Change::Extensions]);
    assert_eq!(
        c.state.extensions[0].last_error.as_ref(),
        Some(&Message::new("boom"))
    );
    c.apply(Event::ExtensionError {
        id: "org.a.x".into(),
        error: None,
    });
    assert_eq!(c.state.extensions[0].last_error, None);
    assert!(
        c.apply(Event::ExtensionError {
            id: "gone".into(),
            error: Some("x".into()),
        })
        .is_empty()
    );
}

#[test]
fn room_message_is_not_state() {
    let mut c = with(vec![]);
    let before = c.state.clone();
    let ch = c.apply(Event::RoomMessage {
        room: rid("!r:x"),
        sender: UserId::new("@b:x").unwrap(),
        sender_name: Some("bob".into()),
        body: "!ping".into(),
        event_id: EventId::new("$e").unwrap(),
        ts: 5,
    });
    assert!(ch.is_empty());
    assert_eq!(c.state, before);
}

#[test]
fn account_switch_drops_extensions_and_panels() {
    let mut c = with(vec![info("org.a.x", "a", &[Capability::Panel])]);
    c.dispatch(Command::GrantCapability {
        id: "org.a.x".into(),
        capability: Capability::Panel,
        room: None,
    });
    c.apply(Event::PanelChanged {
        id: "org.a.x".into(),
        panel: Some(panel("org.a.x")),
    });
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert!(c.state.extensions.is_empty());
    assert!(c.state.panels.is_empty());
}
