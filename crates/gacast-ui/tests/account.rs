//! The Account tab's Password and Your data cards: the form follows how the account signed
//! in, and the download shows its progress and where the file went.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{button_names, click, flatten, mentions, open_tab, serial, settle, start, type_into};
use gacast_core::{Command, Core, Event, PendingOp, SignIn};
use gacast_ui::names::profile;
use gacast_ui::{RecordingSink, SettingsTab, Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;
use zeroize::Zeroizing;

fn open_account(core: Core) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(core);
    open_tab(&ui, &mut sim, SettingsTab::Account);
    sink.clear();
    (ui, sim, sink)
}

fn apply(ui: &Ui, sim: &mut Simulator, event: Event) {
    ui.apply_event(event);
    settle(ui, sim);
}

fn pass(text: &str) -> Zeroizing<String> {
    Zeroizing::new(text.to_owned())
}

fn field_names(sim: &Simulator) -> Vec<String> {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "password_input" || n.role == "text_input")
        .filter_map(|n| n.name.clone())
        // The name of the Name and picture card is no password field.
        .filter(|n| n != profile::NAME_FIELD)
        .collect()
}

fn disabled(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no button {name}"))
        .state
        .iter()
        .any(|s| s == "disabled")
}

/// Presses Enter with the keyboard in the password field `name`.
fn enter_in(ui: &Ui, sim: &mut Simulator, name: &str) {
    sim.click(Role::PasswordInput, Some(name)).unwrap();
    sim.key(schnellui::UiKey::Enter);
    settle(ui, sim);
}

fn finished(op: PendingOp, error: Option<&str>) -> Event {
    Event::OpFinished {
        op,
        error: error.map(common::raw),
    }
}

#[test]
fn a_password_account_gives_the_old_password_and_the_new_one_twice() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_account(fixtures::signed_in_by(SignIn::Password));
    assert_eq!(
        field_names(&sim),
        [
            profile::CURRENT_PASSWORD,
            profile::NEW_PASSWORD,
            profile::CONFIRM_PASSWORD,
            // The Email and phone card's field.
            gacast_ui::names::account::EMAIL_FIELD,
        ]
    );
    assert!(mentions(&sim, "You signed in with a password."));

    // The button has nothing to send until every field has something in it. Enter in a
    // field still asks the form, which says what is missing.
    assert!(disabled(&sim, profile::CHANGE_PASSWORD));
    enter_in(&ui, &mut sim, profile::CURRENT_PASSWORD);
    assert!(mentions(&sim, "Enter your current password."));
    type_into(&ui, &mut sim, profile::CURRENT_PASSWORD, "old one");
    assert!(disabled(&sim, profile::CHANGE_PASSWORD));
    enter_in(&ui, &mut sim, profile::CURRENT_PASSWORD);
    assert!(mentions(&sim, "Enter a new password."));
    // The form refuses what it can see is wrong, and sends nothing.
    type_into(&ui, &mut sim, profile::NEW_PASSWORD, "new one");
    type_into(&ui, &mut sim, profile::CONFIRM_PASSWORD, "new 0ne");
    assert!(!disabled(&sim, profile::CHANGE_PASSWORD));
    click(&ui, &mut sim, Role::Button, profile::CHANGE_PASSWORD);
    assert!(mentions(&sim, "The new passwords do not match."));
    type_into(&ui, &mut sim, profile::NEW_PASSWORD, "old one");
    type_into(&ui, &mut sim, profile::CONFIRM_PASSWORD, "old one");
    click(&ui, &mut sim, Role::Button, profile::CHANGE_PASSWORD);
    assert!(mentions(
        &sim,
        "The new password must be different from your current password."
    ));
    assert!(sink.commands().is_empty());

    type_into(&ui, &mut sim, profile::NEW_PASSWORD, "new one");
    type_into(&ui, &mut sim, profile::CONFIRM_PASSWORD, "new one");
    click(&ui, &mut sim, Role::Button, profile::CHANGE_PASSWORD);
    assert_eq!(
        sink.commands(),
        vec![Command::ChangePassword {
            current: Some(pass("old one")),
            new: pass("new one"),
        }]
    );
    // Pending shows in the same frame, and a second press sends nothing.
    assert!(mentions(&sim, "Changing your password…"));
    assert!(!mentions(
        &sim,
        "The new password must be different from your current password."
    ));

    // A refusal keeps what was typed, so one field can be corrected.
    apply(
        &ui,
        &mut sim,
        finished(PendingOp::ChangePassword, Some("Wrong password")),
    );
    assert!(mentions(&sim, "Wrong password"));
    assert!(!mentions(&sim, "Changing your password…"));
    sink.clear();
    type_into(&ui, &mut sim, profile::CURRENT_PASSWORD, "the old one");
    click(&ui, &mut sim, Role::Button, profile::CHANGE_PASSWORD);
    assert_eq!(
        sink.commands(),
        vec![Command::ChangePassword {
            current: Some(pass("the old one")),
            new: pass("new one"),
        }]
    );
    assert!(!mentions(&sim, "Wrong password"));

    apply(&ui, &mut sim, finished(PendingOp::ChangePassword, None));
    assert!(mentions(&sim, profile::PASSWORD_CHANGED));
    // The fields are empty again: the button has nothing to send.
    sink.clear();
    assert!(disabled(&sim, profile::CHANGE_PASSWORD));
    enter_in(&ui, &mut sim, profile::CURRENT_PASSWORD);
    assert!(sink.commands().is_empty());
    assert!(mentions(&sim, "Enter your current password."));
}

#[test]
fn enter_in_a_password_field_submits_the_form() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_account(fixtures::signed_in_by(SignIn::Password));
    type_into(&ui, &mut sim, profile::CURRENT_PASSWORD, "old one");
    type_into(&ui, &mut sim, profile::NEW_PASSWORD, "new one");
    type_into(&ui, &mut sim, profile::CONFIRM_PASSWORD, "new one");
    sim.click(Role::PasswordInput, Some(profile::CONFIRM_PASSWORD))
        .unwrap();
    sim.key(schnellui::UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::ChangePassword {
            current: Some(pass("old one")),
            new: pass("new one"),
        }]
    );
}

#[test]
fn an_sso_account_has_no_old_password_and_confirms_in_the_browser() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_account(fixtures::signed_in_by(SignIn::Sso));
    assert_eq!(
        field_names(&sim),
        [profile::NEW_PASSWORD, profile::CONFIRM_PASSWORD,]
    );
    // No email field: adding an address confirms with a password the account does not have.
    assert!(mentions(&sim, "identity provider"));
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = opened.clone();
    ui.set_url_opener(move |url| log.borrow_mut().push(url.to_owned()));

    type_into(&ui, &mut sim, profile::NEW_PASSWORD, "new one");
    type_into(&ui, &mut sim, profile::CONFIRM_PASSWORD, "new one");
    click(&ui, &mut sim, Role::Button, profile::CHANGE_PASSWORD);
    assert_eq!(
        sink.commands(),
        vec![Command::ChangePassword {
            current: None,
            new: pass("new one"),
        }]
    );

    // The homeserver wants the provider's confirmation: the card shows the page and waits.
    let url = "https://synapse.test/_matrix/client/v3/auth/m.login.sso/fallback/web?session=abc";
    apply(&ui, &mut sim, Event::PasswordBrowserUrl { url: url.into() });
    assert!(mentions(&sim, url));
    assert!(mentions(&sim, "Confirm the change in your browser."));
    assert_eq!(
        field_names(&sim),
        Vec::<&str>::new(),
        "nothing to type in the Password card while waiting"
    );
    click(&ui, &mut sim, Role::Button, profile::OPEN_AGAIN);
    assert_eq!(*opened.borrow(), [url]);

    sink.clear();
    click(&ui, &mut sim, Role::Button, profile::STOP_WAITING);
    assert_eq!(sink.commands(), vec![Command::CancelPasswordChange]);
    assert!(!mentions(&sim, url));
    assert_eq!(
        field_names(&sim),
        [profile::NEW_PASSWORD, profile::CONFIRM_PASSWORD,]
    );

    // The second try goes through.
    type_into(&ui, &mut sim, profile::NEW_PASSWORD, "new one");
    type_into(&ui, &mut sim, profile::CONFIRM_PASSWORD, "new one");
    click(&ui, &mut sim, Role::Button, profile::CHANGE_PASSWORD);
    apply(&ui, &mut sim, Event::PasswordBrowserUrl { url: url.into() });
    apply(&ui, &mut sim, finished(PendingOp::ChangePassword, None));
    assert!(mentions(&sim, profile::PASSWORD_CHANGED));
    assert!(!mentions(&sim, url));
}

#[test]
fn an_oauth_account_opens_the_account_page_of_its_server() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_account(fixtures::signed_in_by(SignIn::OAuth));
    assert!(
        field_names(&sim).is_empty(),
        "gacast never takes this password"
    );
    assert!(!button_names(&sim).contains(&profile::CHANGE_PASSWORD.to_owned()));
    assert!(mentions(&sim, "authentication service"));
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = opened.clone();
    ui.set_url_opener(move |url| log.borrow_mut().push(url.to_owned()));

    click(&ui, &mut sim, Role::Button, profile::OPEN_ACCOUNT_PAGE);
    assert_eq!(sink.commands(), vec![Command::ManagePassword]);
    let url = "https://auth.synapse.test/account/?action=org.matrix.profile";
    apply(&ui, &mut sim, Event::PasswordBrowserUrl { url: url.into() });
    apply(&ui, &mut sim, finished(PendingOp::ChangePassword, None));
    assert!(mentions(&sim, url));
    assert!(mentions(&sim, "Change your password there"));
    // gacast cannot know what happened on that page.
    assert!(!mentions(&sim, profile::PASSWORD_CHANGED));
    click(&ui, &mut sim, Role::Button, profile::OPEN_AGAIN);
    assert_eq!(*opened.borrow(), [url]);

    // A server without such a page says so.
    click(&ui, &mut sim, Role::Button, profile::OPEN_ACCOUNT_PAGE);
    apply(
        &ui,
        &mut sim,
        finished(
            PendingOp::ChangePassword,
            Some("Your server does not provide an account management page."),
        ),
    );
    assert!(mentions(
        &sim,
        "Your server does not provide an account management page"
    ));
}

#[test]
fn the_download_shows_its_progress_and_where_the_file_went() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_account(fixtures::signed_in_empty());
    // The file is plain text, and the card says so before anything is written.
    assert!(mentions(&sim, "The file is not encrypted."));

    click(&ui, &mut sim, Role::Button, profile::DOWNLOAD);
    assert_eq!(sink.commands(), vec![Command::ExportData]);
    assert!(mentions(&sim, "Collecting your account data"));
    let names = button_names(&sim);
    assert!(
        names.contains(&profile::CANCEL_DOWNLOAD.to_owned()),
        "{names:?}"
    );
    assert!(!names.contains(&profile::DOWNLOAD.to_owned()), "{names:?}");

    apply(&ui, &mut sim, Event::ExportProgress { done: 1, total: 3 });
    assert!(mentions(&sim, "Read 1 of 3 rooms"));
    let path = "/home/alice/Downloads/gacast-alice-synapse.test-20261111-162300.json";
    apply(&ui, &mut sim, Event::DataExported { path: path.into() });
    apply(&ui, &mut sim, finished(PendingOp::ExportData, None));
    assert!(mentions(&sim, path));
    assert!(!mentions(&sim, "Read 1 of 3 rooms"));
    // The file is there, so the button now offers a second one.
    assert!(button_names(&sim).contains(&profile::DOWNLOAD_AGAIN.to_owned()));
}

#[test]
fn a_download_can_be_cancelled_and_a_failed_one_says_why() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_account(fixtures::signed_in_empty());
    click(&ui, &mut sim, Role::Button, profile::DOWNLOAD);
    sink.clear();
    click(&ui, &mut sim, Role::Button, profile::CANCEL_DOWNLOAD);
    assert_eq!(sink.commands(), vec![Command::CancelExport]);
    assert!(!mentions(&sim, "Collecting your account data"));
    assert!(button_names(&sim).contains(&profile::DOWNLOAD.to_owned()));

    click(&ui, &mut sim, Role::Button, profile::DOWNLOAD);
    apply(
        &ui,
        &mut sim,
        finished(
            PendingOp::ExportData,
            Some("Could not create file in /x: denied"),
        ),
    );
    assert!(mentions(&sim, "Could not create file in /x: denied"));
    assert!(button_names(&sim).contains(&profile::DOWNLOAD.to_owned()));
    // The next try starts without the old error.
    click(&ui, &mut sim, Role::Button, profile::DOWNLOAD);
    assert!(!mentions(&sim, "Could not make a file"));
}

#[test]
fn the_other_account_cards_are_still_there() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_account(fixtures::signed_in_empty());
    for title in [
        profile::WHO,
        profile::PASSWORD,
        "Storage",
        profile::DATA,
        profile::SESSION,
    ] {
        assert!(mentions(&sim, title), "{title}");
    }
    assert!(button_names(&sim).contains(&profile::SIGN_OUT.to_owned()));
}

#[test]
fn the_display_name_is_checked_and_saved_in_the_background() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_account(fixtures::signed_in_empty());
    let value = flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "text_input" && n.name.as_deref() == Some(profile::NAME_FIELD))
        .and_then(|n| n.value.clone());
    assert_eq!(
        value.as_deref(),
        Some("Alice"),
        "the field starts with the name"
    );

    // Nothing goes out for a blank or too long name; the card says why.
    type_into(&ui, &mut sim, profile::NAME_FIELD, "   ");
    click(&ui, &mut sim, Role::Button, profile::SAVE_NAME);
    assert!(sink.commands().is_empty());
    assert!(mentions(&sim, "Type a name first."));
    type_into(&ui, &mut sim, profile::NAME_FIELD, &"a".repeat(300));
    click(&ui, &mut sim, Role::Button, profile::SAVE_NAME);
    assert!(sink.commands().is_empty());
    assert!(mentions(&sim, "at most 256 characters"));

    type_into(&ui, &mut sim, profile::NAME_FIELD, "Alice in Wonderland");
    click(&ui, &mut sim, Role::Button, profile::SAVE_NAME);
    assert_eq!(
        sink.commands(),
        vec![Command::SetDisplayName("Alice in Wonderland".into())]
    );
    assert!(mentions(&sim, profile::SAVING_NAME));
    assert!(disabled(&sim, profile::SAVE_NAME));

    let account = fixtures::account().id;
    apply(
        &ui,
        &mut sim,
        Event::AccountNamed {
            account,
            name: "Alice in Wonderland".into(),
        },
    );
    apply(&ui, &mut sim, finished(PendingOp::SetDisplayName, None));
    assert!(!mentions(&sim, profile::SAVING_NAME));
    // The saved name is the field's: Save name waits for another one.
    assert!(disabled(&sim, profile::SAVE_NAME));
}

fn name_field(sim: &Simulator) -> Option<String> {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "text_input" && n.name.as_deref() == Some(profile::NAME_FIELD))
        .and_then(|n| n.value.clone())
}

#[test]
fn a_name_that_arrives_later_fills_the_field_unless_it_was_edited() {
    let _guard = serial();
    let mut core = fixtures::signed_in_empty();
    // A restore: the account is there before its name.
    let account = fixtures::account().id;
    core.apply(Event::AccountNamed {
        account: account.clone(),
        name: String::new(),
    });
    let (ui, mut sim, _sink) = open_account(core);
    assert_eq!(name_field(&sim).unwrap_or_default(), "");
    apply(
        &ui,
        &mut sim,
        Event::AccountNamed {
            account: account.clone(),
            name: "Alice Liddell".into(),
        },
    );
    assert_eq!(name_field(&sim).as_deref(), Some("Alice Liddell"));
    // Typed by the user: a name from another device does not overwrite it.
    type_into(&ui, &mut sim, profile::NAME_FIELD, "Alice L.");
    apply(
        &ui,
        &mut sim,
        Event::AccountNamed {
            account,
            name: "Alice from the phone".into(),
        },
    );
    assert_eq!(name_field(&sim).as_deref(), Some("Alice L."));
}

#[test]
fn a_refused_name_shows_why() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_account(fixtures::signed_in_empty());
    click(&ui, &mut sim, Role::Button, profile::SAVE_NAME);
    apply(
        &ui,
        &mut sim,
        finished(PendingOp::SetDisplayName, Some("profile is locked")),
    );
    assert!(mentions(&sim, "profile is locked"));
    assert!(!mentions(&sim, profile::SAVING_NAME));
}

#[test]
fn the_picture_is_picked_shown_and_removed() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_account(fixtures::signed_in_empty());
    assert!(!button_names(&sim).contains(&profile::REMOVE_PICTURE.to_owned()));
    click(&ui, &mut sim, Role::Button, profile::UPLOAD_PICTURE);
    assert!(matches!(
        sink.commands().as_slice(),
        [Command::PickAvatar { .. }]
    ));

    // The app sends the pick on.
    sink.clear();
    ui.dispatch(Command::SetAvatar {
        path: "/tmp/me.png".into(),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, profile::SAVING_PICTURE));
    assert!(disabled(&sim, profile::UPLOAD_PICTURE));
    let account = fixtures::account().id;
    apply(
        &ui,
        &mut sim,
        Event::AccountAvatar {
            account: account.clone(),
            avatar: Some(gacast_core::MediaRef {
                mxc: "mxc://synapse.test/me".into(),
                thumbnail: Some(fixtures::thumbnail([200, 0, 0], [0, 0, 200])),
            }),
        },
    );
    apply(&ui, &mut sim, finished(PendingOp::SetAvatar, None));
    assert!(!mentions(&sim, profile::SAVING_PICTURE));

    sink.clear();
    click(&ui, &mut sim, Role::Button, profile::REMOVE_PICTURE);
    assert_eq!(sink.commands(), vec![Command::RemoveAvatar]);
    apply(
        &ui,
        &mut sim,
        Event::AccountAvatar {
            account,
            avatar: None,
        },
    );
    apply(&ui, &mut sim, finished(PendingOp::SetAvatar, None));
    assert!(!button_names(&sim).contains(&profile::REMOVE_PICTURE.to_owned()));
}

mod deactivate_and_threepids {
    use super::*;
    use gacast_core::{Medium, ThreePid};
    use gacast_ui::names::account;

    /// The server's list for the active account.
    fn loaded(ui: &Ui, list: Vec<ThreePid>) -> Event {
        let account = ui
            .with_state(|s| s.active_account.clone())
            .expect("signed in");
        Event::ThreePidsLoaded { account, list }
    }

    fn email(a: &str) -> ThreePid {
        ThreePid {
            medium: Medium::Email,
            address: a.to_owned(),
        }
    }

    #[test]
    fn a_password_account_deactivates_with_its_password_and_erase() {
        let _guard = serial();
        let (ui, mut sim, sink) = open_account(fixtures::signed_in_by(SignIn::Password));
        click(&ui, &mut sim, Role::Button, account::DEACTIVATE);
        assert!(ui.deactivate_is_open());
        assert!(mentions(&sim, "This cannot be undone"));
        click(&ui, &mut sim, Role::Switch, account::ERASE);
        type_into(&ui, &mut sim, account::PASSWORD, "secret");
        click(&ui, &mut sim, Role::Button, account::CONFIRM);
        assert_eq!(
            sink.commands(),
            vec![Command::DeactivateAccount {
                password: pass("secret"),
                erase: true,
            }]
        );
        assert!(
            disabled(&sim, account::CONFIRM),
            "one deactivation at a time"
        );
        apply(
            &ui,
            &mut sim,
            finished(PendingOp::DeactivateAccount, Some("Wrong password")),
        );
        assert!(mentions(&sim, "Wrong password"));
        assert!(!disabled(&sim, account::CONFIRM));
        // Cancel closes it.
        click(&ui, &mut sim, Role::Button, "Cancel");
        assert!(!ui.deactivate_is_open());
    }

    #[test]
    fn an_oauth_account_opens_the_deactivation_page() {
        let _guard = serial();
        let (ui, mut sim, sink) = open_account(fixtures::signed_in_by(SignIn::OAuth));
        click(&ui, &mut sim, Role::Button, account::DEACTIVATE);
        assert!(!field_names(&sim).iter().any(|n| n == account::PASSWORD));
        click(&ui, &mut sim, Role::Button, account::OPEN_PAGE);
        assert_eq!(sink.commands(), vec![Command::ManageDeactivate]);
        let url = "https://auth.synapse.test/account/?action=org.matrix.account_deactivate";
        apply(
            &ui,
            &mut sim,
            Event::AccountPageUrl {
                op: PendingOp::DeactivateAccount,
                url: url.into(),
            },
        );
        assert!(mentions(&sim, url));
        // The end of the account is on that page: nothing here is left to cancel.
        click(&ui, &mut sim, Role::Button, "Close");
        assert!(!ui.deactivate_is_open());
    }

    #[test]
    fn the_card_lists_addresses_and_removes_one() {
        let _guard = serial();
        let (ui, mut sim, sink) = open_account(fixtures::signed_in_by(SignIn::Password));
        apply(&ui, &mut sim, loaded(&ui, Vec::new()));
        apply(&ui, &mut sim, finished(PendingOp::LoadThreePids, None));
        assert!(mentions(&sim, account::NONE));
        apply(&ui, &mut sim, loaded(&ui, vec![email("a@x.org")]));
        assert!(!mentions(&sim, account::NONE));
        click(&ui, &mut sim, Role::Button, &account::remove("a@x.org"));
        // Remove asks first: nothing goes out until the user confirms.
        assert!(sink.commands().is_empty());
        click(&ui, &mut sim, Role::Button, "Cancel");
        assert!(sink.commands().is_empty());
        click(&ui, &mut sim, Role::Button, &account::remove("a@x.org"));
        click(&ui, &mut sim, Role::Button, "Yes, remove a@x.org");
        assert_eq!(
            sink.commands(),
            vec![Command::RemoveThreePid(email("a@x.org"))]
        );
    }

    #[test]
    fn opening_the_account_tab_loads_the_addresses() {
        let _guard = serial();
        // Without `start`, which says the fixture has no addresses.
        let sink = RecordingSink::new();
        let ui = Ui::new(fixtures::signed_in_by(SignIn::Password), sink.clone());
        ui.set_language(gacast_ui::Language::En, None);
        let mut sim = Simulator::new(ui.mount(common::WIDTH, common::HEIGHT, 1.0));
        settle(&ui, &mut sim);
        open_tab(&ui, &mut sim, SettingsTab::Account);
        assert_eq!(
            sink.commands()
                .iter()
                .filter(|c| **c == Command::LoadThreePids)
                .count(),
            1
        );
    }

    #[test]
    fn an_email_is_added_through_the_link() {
        let _guard = serial();
        let (ui, mut sim, sink) = open_account(fixtures::signed_in_by(SignIn::Password));
        apply(&ui, &mut sim, loaded(&ui, Vec::new()));
        apply(&ui, &mut sim, finished(PendingOp::LoadThreePids, None));
        type_into(&ui, &mut sim, account::EMAIL_FIELD, "a@x.org");
        click(&ui, &mut sim, Role::Button, account::SEND_LINK);
        assert_eq!(
            sink.commands(),
            vec![Command::RequestEmailToken {
                email: "a@x.org".into()
            }]
        );
        apply(
            &ui,
            &mut sim,
            Event::EmailTokenSent {
                email: "a@x.org".into(),
            },
        );
        apply(&ui, &mut sim, finished(PendingOp::AddEmail, None));
        assert!(mentions(&sim, "a@x.org"));
        sink.clear();
        type_into(&ui, &mut sim, account::EMAIL_PASSWORD, "secret");
        click(&ui, &mut sim, Role::Button, account::CLICKED);
        assert_eq!(
            sink.commands(),
            vec![Command::AddEmail {
                password: pass("secret")
            }]
        );
        apply(&ui, &mut sim, loaded(&ui, vec![email("a@x.org")]));
        apply(&ui, &mut sim, finished(PendingOp::AddEmail, None));
        assert!(button_names(&sim).contains(&account::remove("a@x.org")));
        assert!(button_names(&sim).contains(&account::SEND_LINK.to_owned()));
    }

    #[test]
    fn an_oauth_account_links_to_the_account_page_for_emails() {
        let _guard = serial();
        let (ui, mut sim, sink) = open_account(fixtures::signed_in_by(SignIn::OAuth));
        assert!(!field_names(&sim).iter().any(|n| n == account::EMAIL_FIELD));
        click(&ui, &mut sim, Role::Button, account::THREEPID_PAGE);
        assert_eq!(sink.commands(), vec![Command::ManageThreePids]);
    }
}
