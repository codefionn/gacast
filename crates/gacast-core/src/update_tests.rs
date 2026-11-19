use crate::{
    Account, AccountId, Change, Command, Core, Event, Message, NoticeKind, Protection, SignIn,
    UpdateReport, UpdateStatus,
};

fn account(id: &str) -> Account {
    Account {
        id: AccountId::new(id).unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: SignIn::Password,
    }
}

/// A signed-in core whose build looks for releases, both switches on.
fn supported() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(account("@a:x")));
    c.apply(Event::Update(UpdateReport::Loaded {
        supported: true,
        check: true,
        auto: true,
    }));
    c
}

fn available(installs: bool) -> Event {
    Event::Update(UpdateReport::Available {
        version: "0.2.0".into(),
        installs,
        page: "https://example.org/v0.2.0".into(),
    })
}

fn update_notices(c: &Core) -> Vec<NoticeKind> {
    c.state
        .active_notices()
        .map(|n| n.kind.clone())
        .filter(|k| {
            matches!(
                k,
                NoticeKind::UpdateAvailable { .. } | NoticeKind::UpdateInstalled { .. }
            )
        })
        .collect()
}

#[test]
fn nothing_is_checked_or_supported_until_the_app_says_so() {
    let mut c = Core::new();
    let u = &c.state.update;
    assert!(!u.supported);
    assert!(u.check && u.auto, "both switches are on by default");
    assert_eq!(u.status, UpdateStatus::Idle);
    // A build that does not look for releases refuses Check now.
    assert_eq!(c.dispatch(Command::CheckForUpdates), None);
    assert_eq!(c.state.update.status, UpdateStatus::Idle);
}

#[test]
fn the_start_event_sets_the_stored_switches() {
    let mut c = Core::new();
    let changes = c.apply(Event::Update(UpdateReport::Loaded {
        supported: true,
        check: false,
        auto: true,
    }));
    assert_eq!(changes, vec![Change::Update]);
    assert!(c.state.update.supported);
    assert!(!c.state.update.check);
    // The same report again changes nothing.
    let again = c.apply(Event::Update(UpdateReport::Loaded {
        supported: true,
        check: false,
        auto: true,
    }));
    assert!(again.is_empty(), "{again:?}");
}

#[test]
fn check_now_shows_checking_and_goes_to_the_app_once() {
    let mut c = supported();
    assert_eq!(
        c.dispatch(Command::CheckForUpdates),
        Some(Command::CheckForUpdates)
    );
    assert_eq!(c.state.update.status, UpdateStatus::Checking);
    assert!(c.state.update.busy());
    // A second click while it runs is refused.
    assert_eq!(c.dispatch(Command::CheckForUpdates), None);
}

#[test]
fn a_check_that_finds_nothing_says_up_to_date() {
    let mut c = supported();
    c.dispatch(Command::CheckForUpdates);
    let changes = c.apply(Event::Update(UpdateReport::UpToDate));
    assert!(changes.contains(&Change::Update));
    assert_eq!(c.state.update.status, UpdateStatus::UpToDate);
    assert_eq!(c.state.update.page, None);
    assert!(update_notices(&c).is_empty());
}

#[test]
fn a_found_release_is_a_notice_with_its_page() {
    let mut c = supported();
    let changes = c.apply(available(true));
    assert!(changes.contains(&Change::Update));
    assert!(changes.contains(&Change::Notices));
    assert_eq!(
        c.state.update.status,
        UpdateStatus::Available {
            version: "0.2.0".into(),
            installs: true
        }
    );
    assert_eq!(
        c.state.update.page.as_deref(),
        Some("https://example.org/v0.2.0")
    );
    assert_eq!(
        update_notices(&c),
        vec![NoticeKind::UpdateAvailable {
            version: "0.2.0".into(),
            installs: true
        }]
    );
    // It has an action, so Dismiss leaves it.
    let id = c.state.active_notices().next().unwrap().id;
    c.dispatch(Command::DismissNotice(id));
    assert_eq!(update_notices(&c).len(), 1);
}

#[test]
fn install_is_only_for_a_release_the_app_installs() {
    let mut c = supported();
    assert_eq!(
        c.dispatch(Command::InstallUpdate),
        None,
        "nothing found yet"
    );
    c.apply(available(false));
    assert_eq!(
        c.dispatch(Command::InstallUpdate),
        None,
        "a package manager owns it"
    );
    c.apply(available(true));
    assert_eq!(
        c.dispatch(Command::InstallUpdate),
        Some(Command::InstallUpdate)
    );
    assert_eq!(
        c.state.update.status,
        UpdateStatus::Installing {
            version: "0.2.0".into()
        }
    );
    // The notice's action is under way: the notice goes.
    assert!(update_notices(&c).is_empty());
    assert_eq!(c.dispatch(Command::CheckForUpdates), None, "busy");
}

#[test]
fn an_installed_release_says_so_once_and_can_be_dismissed() {
    let mut c = supported();
    c.apply(available(true));
    c.dispatch(Command::InstallUpdate);
    let installed = Event::Update(UpdateReport::Installed {
        version: "0.2.0".into(),
    });
    let changes = c.apply(installed.clone());
    assert!(changes.contains(&Change::Update));
    assert!(changes.contains(&Change::Notices));
    let notice = NoticeKind::UpdateInstalled {
        version: "0.2.0".into(),
    };
    assert_eq!(update_notices(&c), vec![notice.clone()]);
    let n = c.state.active_notices().next().unwrap();
    assert!(!n.read, "it is news");
    assert!(!notice.actionable());
    // A check that finds the installed release again shows no second notice.
    c.dispatch(Command::CheckForUpdates);
    c.apply(installed.clone());
    assert_eq!(update_notices(&c).len(), 1);
    // Dismiss takes it away, and it does not come back.
    let id = c.state.active_notices().next().unwrap().id;
    c.dispatch(Command::DismissNotice(id));
    assert!(update_notices(&c).is_empty());
    c.apply(installed);
    assert!(update_notices(&c).is_empty());
}

#[test]
fn a_failure_keeps_its_reason_and_ends_the_notice() {
    let mut c = supported();
    c.apply(available(true));
    c.dispatch(Command::InstallUpdate);
    let error = Message::new("app.update_install_failed").with("error", "disk full");
    c.apply(Event::Update(UpdateReport::Failed(error.clone())));
    assert_eq!(c.state.update.status, UpdateStatus::Failed { error });
    assert!(!c.state.update.busy());
    assert!(update_notices(&c).is_empty());
    // Check now works again.
    assert!(c.dispatch(Command::CheckForUpdates).is_some());
}

#[test]
fn a_newer_version_is_a_new_unread_notice() {
    let mut c = supported();
    c.apply(available(false));
    c.dispatch(Command::OpenNotices);
    assert!(c.state.active_notices().all(|n| n.read));
    c.apply(Event::Update(UpdateReport::Available {
        version: "0.3.0".into(),
        installs: false,
        page: "https://example.org/v0.3.0".into(),
    }));
    assert_eq!(
        update_notices(&c),
        vec![NoticeKind::UpdateAvailable {
            version: "0.3.0".into(),
            installs: false
        }]
    );
    let n = c
        .state
        .active_notices()
        .find(|n| matches!(n.kind, NoticeKind::UpdateAvailable { .. }))
        .unwrap();
    assert!(!n.read);
}

#[test]
fn the_switches_go_to_the_app() {
    let mut c = supported();
    assert_eq!(
        c.dispatch(Command::SetUpdateCheck(false)),
        Some(Command::SetUpdateCheck(false))
    );
    assert_eq!(
        c.dispatch(Command::SetAutoUpdate(false)),
        Some(Command::SetAutoUpdate(false))
    );
    assert!(!c.state.update.check);
    assert!(!c.state.update.auto);
}

#[test]
fn updates_survive_sign_out_and_switching_accounts() {
    let mut c = supported();
    c.apply(Event::SignedIn(account("@b:x")));
    c.apply(available(true));
    c.dispatch(Command::SwitchAccount(AccountId::new("@a:x").unwrap()));
    c.apply(Event::SignedIn(account("@a:x")));
    assert!(c.state.update.supported);
    assert!(c.state.update.installable().is_some());
    // The notice follows the active account.
    assert_eq!(update_notices(&c).len(), 1);
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    c.apply(Event::SignedOut(AccountId::new("@b:x").unwrap()));
    assert!(c.state.update.supported);
    assert_eq!(
        c.state.update.status,
        UpdateStatus::Available {
            version: "0.2.0".into(),
            installs: true
        }
    );
}
