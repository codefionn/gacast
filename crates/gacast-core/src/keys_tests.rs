use zeroize::Zeroizing;

use crate::{
    Account, AccountId, Change, Command, Core, Event, KeyDirection, KeyStep, Message, PendingOp,
    Protection, SignIn, Strength, passphrase_strength,
};

fn signed_in() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: SignIn::Password,
    }));
    c
}

fn export(path: &str, passphrase: &str) -> Command {
    Command::ExportRoomKeys {
        path: path.into(),
        passphrase: Zeroizing::new(passphrase.into()),
    }
}

fn import(path: &str, passphrase: &str) -> Command {
    Command::ImportRoomKeys {
        path: path.into(),
        passphrase: Zeroizing::new(passphrase.into()),
    }
}

fn pick(direction: KeyDirection) -> Command {
    Command::PickKeyFile {
        direction,
        title: "t".into(),
        filter: "f".into(),
        name: "n".into(),
    }
}

fn finished(op: PendingOp, error: Option<&'static str>) -> Event {
    Event::OpFinished {
        op,
        error: error.map(Message::new),
    }
}

#[test]
fn nothing_opens_or_runs_without_an_account() {
    let mut c = Core::new();
    assert_eq!(
        c.dispatch(Command::OpenKeyDialog(KeyDirection::Export)),
        None
    );
    assert_eq!(c.state.keys.dialog, None);
    assert_eq!(c.dispatch(export("/k.txt", "secret-pass")), None);
    assert!(c.state.pending.is_empty());
}

#[test]
fn an_export_picks_a_file_runs_once_and_ends_with_its_path() {
    let mut c = signed_in();
    // No dialog, no file dialog.
    assert_eq!(c.dispatch(pick(KeyDirection::Export)), None);
    assert_eq!(
        c.dispatch(Command::OpenKeyDialog(KeyDirection::Export)),
        None
    );
    assert_eq!(c.state.keys.dialog, Some(KeyDirection::Export));
    // The import's file dialog is not this dialog's.
    assert_eq!(c.dispatch(pick(KeyDirection::Import)), None);
    assert!(c.dispatch(pick(KeyDirection::Export)).is_some());

    // The answer of an import dialog opened before is not this dialog's file.
    let ch = c.apply(Event::KeyFilePicked {
        direction: KeyDirection::Import,
        picked: Ok("/other.txt".into()),
    });
    assert!(ch.is_empty(), "{ch:?}");
    assert_eq!(c.state.keys.path, None);
    let ch = c.apply(Event::KeyFilePicked {
        direction: KeyDirection::Export,
        picked: Ok("/k.txt".into()),
    });
    assert!(ch.contains(&Change::Keys), "{ch:?}");
    assert_eq!(
        c.state.keys.path.as_deref(),
        Some(std::path::Path::new("/k.txt"))
    );

    // An empty passphrase or file sends nothing.
    assert_eq!(c.dispatch(export("/k.txt", "")), None);
    assert_eq!(c.dispatch(export("", "secret-pass")), None);
    assert!(c.dispatch(export("/k.txt", "secret-pass")).is_some());
    assert!(c.state.pending.contains(&PendingOp::ExportRoomKeys));
    assert_eq!(c.state.keys.step, KeyStep::Running(KeyDirection::Export));
    // One at a time, and no import while it runs.
    assert_eq!(c.dispatch(export("/k.txt", "secret-pass")), None);
    assert_eq!(c.dispatch(import("/k.txt", "secret-pass")), None);
    assert_eq!(c.dispatch(pick(KeyDirection::Export)), None);

    let ch = c.apply(finished(PendingOp::ExportRoomKeys, None));
    assert!(ch.contains(&Change::Keys), "{ch:?}");
    assert_eq!(
        c.state.keys.step,
        KeyStep::Exported {
            path: "/k.txt".into()
        }
    );
    assert!(c.state.pending.is_empty());
}

#[test]
fn an_import_reports_its_count_and_a_wrong_passphrase_stays_in_errors() {
    let mut c = signed_in();
    c.dispatch(Command::OpenKeyDialog(KeyDirection::Import));
    assert!(c.dispatch(import("/k.txt", "wrong")).is_some());
    c.apply(finished(
        PendingOp::ImportRoomKeys,
        Some("keys.wrong_passphrase"),
    ));
    assert_eq!(c.state.keys.step, KeyStep::Idle);
    assert_eq!(
        c.state.errors.get(&PendingOp::ImportRoomKeys),
        Some(&Message::new("keys.wrong_passphrase"))
    );

    // A new try clears the reason.
    assert!(c.dispatch(import("/k.txt", "right-pass")).is_some());
    assert!(!c.state.errors.contains_key(&PendingOp::ImportRoomKeys));
    c.apply(Event::RoomKeysImported {
        imported: 3,
        total: 4,
    });
    c.apply(finished(PendingOp::ImportRoomKeys, None));
    assert_eq!(
        c.state.keys.step,
        KeyStep::Imported {
            imported: 3,
            total: 4
        }
    );
}

#[test]
fn a_failed_file_dialog_shows_in_the_dialog() {
    let mut c = signed_in();
    c.dispatch(Command::OpenKeyDialog(KeyDirection::Import));
    c.apply(Event::KeyFilePicked {
        direction: KeyDirection::Import,
        picked: Err(Message::new("app.layout_pick")),
    });
    assert_eq!(c.state.keys.path, None);
    assert!(c.state.errors.contains_key(&PendingOp::ImportRoomKeys));
    // Opening the dialog again starts clean.
    c.dispatch(Command::CloseKeyDialog);
    c.dispatch(Command::OpenKeyDialog(KeyDirection::Import));
    assert!(!c.state.errors.contains_key(&PendingOp::ImportRoomKeys));
}

#[test]
fn closing_the_dialog_keeps_a_running_transfer_and_opening_shows_it() {
    let mut c = signed_in();
    c.dispatch(Command::OpenKeyDialog(KeyDirection::Export));
    c.dispatch(export("/k.txt", "secret-pass"));
    c.dispatch(Command::CloseKeyDialog);
    assert_eq!(c.state.keys.dialog, None);
    assert!(c.state.keys.running());
    // The other button shows the running export.
    c.dispatch(Command::OpenKeyDialog(KeyDirection::Import));
    assert_eq!(c.state.keys.dialog, Some(KeyDirection::Export));
    c.apply(finished(PendingOp::ExportRoomKeys, None));
    c.dispatch(Command::CloseKeyDialog);
    assert_eq!(c.state.keys, crate::KeyTransfer::default());
}

#[test]
fn strength_counts_length_and_kinds() {
    assert_eq!(passphrase_strength("", 8), Strength::Empty);
    assert_eq!(passphrase_strength("abc", 8), Strength::TooShort);
    assert_eq!(passphrase_strength("abcdefgh", 8), Strength::Weak);
    assert_eq!(passphrase_strength("abcdEFG1", 8), Strength::Fair);
    assert_eq!(passphrase_strength("abcdEFG1!xyz", 8), Strength::Strong);
    assert_eq!(
        passphrase_strength("correct horse battery staple", 8),
        Strength::Strong
    );
}
