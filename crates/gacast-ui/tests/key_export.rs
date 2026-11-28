//! The Room keys card of Security and its export and import dialogs.

mod common;

use common::{click, flatten, mentions, open_tab, serial, settle, start, type_into};
use gacast_core::{Command, Event, KeyDirection, Message, PendingOp};
use gacast_ui::{RecordingSink, SettingsTab, Ui, fixtures, names};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;
use zeroize::Zeroizing;

use names::keys;

const FILE: &str = "/tmp/alice-keys.txt";

fn open_dialog(direction: KeyDirection) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_sessions());
    open_tab(&ui, &mut sim, SettingsTab::Security);
    assert!(mentions(&sim, keys::CARD));
    click(
        &ui,
        &mut sim,
        Role::Button,
        match direction {
            KeyDirection::Export => keys::EXPORT,
            KeyDirection::Import => keys::IMPORT,
        },
    );
    (ui, sim, sink)
}

fn has(sim: &Simulator, role: &str, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .any(|n| n.role == role && n.name.as_deref() == Some(name))
}

fn pick(ui: &Ui, sim: &mut Simulator, sink: &RecordingSink) {
    let choose = if has(sim, "button", keys::CHOOSE_SAVE) {
        keys::CHOOSE_SAVE
    } else {
        keys::CHOOSE
    };
    click(ui, sim, Role::Button, choose);
    assert!(
        sink.commands()
            .iter()
            .any(|c| matches!(c, Command::PickKeyFile { .. })),
        "{:?}",
        sink.commands()
    );
    let direction = ui
        .with_state(|s| s.keys.dialog)
        .expect("a key dialog is open");
    ui.apply_event(Event::KeyFilePicked {
        direction,
        picked: Ok(FILE.into()),
    });
    settle(ui, sim);
    assert!(mentions(sim, FILE));
}

fn disabled(sim: &Simulator, name: &str) -> bool {
    sim.has_state(Role::Button, Some(name), "disabled")
}

fn sent_transfers(sink: &RecordingSink) -> Vec<Command> {
    sink.commands()
        .into_iter()
        .filter(|c| {
            matches!(
                c,
                Command::ExportRoomKeys { .. } | Command::ImportRoomKeys { .. }
            )
        })
        .collect()
}

#[test]
fn export_needs_a_file_and_the_same_long_passphrase_twice() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_dialog(KeyDirection::Export);
    assert!(mentions(&sim, keys::EXPORT_TITLE));
    assert!(has(&sim, "password_input", keys::PASSPHRASE));
    assert!(has(&sim, "password_input", keys::CONFIRM));
    // Export waits for a file and both passphrases.
    assert!(disabled(&sim, keys::SUBMIT_EXPORT));
    pick(&ui, &mut sim, &sink);
    assert!(disabled(&sim, keys::SUBMIT_EXPORT));

    type_into(&ui, &mut sim, keys::PASSPHRASE, "short");
    assert!(mentions(&sim, "Too short: use at least 8 characters."));
    assert!(disabled(&sim, keys::SUBMIT_EXPORT));
    type_into(&ui, &mut sim, keys::PASSPHRASE, "abcdefgh");
    assert!(mentions(
        &sim,
        "Weak: add length, capitals, digits or symbols."
    ));
    type_into(
        &ui,
        &mut sim,
        keys::PASSPHRASE,
        "correct horse battery staple",
    );
    assert!(mentions(&sim, "Strong passphrase."));
    // A confirmation still being typed is no mismatch yet, but Export waits for all of it.
    type_into(&ui, &mut sim, keys::CONFIRM, "correct horse");
    assert!(!mentions(&sim, "The passphrases do not match."));
    assert!(disabled(&sim, keys::SUBMIT_EXPORT));
    // One that has gone another way says so, and Export stays off.
    type_into(&ui, &mut sim, keys::CONFIRM, "correct horses");
    assert!(mentions(&sim, "The passphrases do not match."));
    assert!(disabled(&sim, keys::SUBMIT_EXPORT));
    click(&ui, &mut sim, Role::Button, keys::SUBMIT_EXPORT);
    assert!(sent_transfers(&sink).is_empty());

    type_into(&ui, &mut sim, keys::CONFIRM, "correct horse battery staple");
    click(&ui, &mut sim, Role::Button, keys::SUBMIT_EXPORT);
    assert_eq!(
        sent_transfers(&sink),
        vec![Command::ExportRoomKeys {
            path: FILE.into(),
            passphrase: Zeroizing::new("correct horse battery staple".to_owned()),
        }]
    );
    settle(&ui, &mut sim);
    assert!(mentions(&sim, keys::EXPORTING));

    ui.apply_event(Event::OpFinished {
        op: PendingOp::ExportRoomKeys,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, &keys::exported(FILE)));
    click(&ui, &mut sim, Role::Button, keys::DONE);
    assert!(!mentions(&sim, &keys::exported(FILE)));
}

#[test]
fn import_asks_once_and_shows_the_count() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_dialog(KeyDirection::Import);
    assert!(mentions(&sim, keys::IMPORT_TITLE));
    assert!(!has(&sim, "password_input", keys::CONFIRM));
    pick(&ui, &mut sim, &sink);
    type_into(&ui, &mut sim, keys::PASSPHRASE, "pass");
    click(&ui, &mut sim, Role::Button, keys::SUBMIT_IMPORT);
    assert_eq!(
        sent_transfers(&sink),
        vec![Command::ImportRoomKeys {
            path: FILE.into(),
            passphrase: Zeroizing::new("pass".to_owned()),
        }]
    );
    settle(&ui, &mut sim);
    assert!(mentions(&sim, keys::IMPORTING));
    ui.apply_event(Event::RoomKeysImported {
        imported: 5,
        total: 7,
    });
    ui.apply_event(Event::OpFinished {
        op: PendingOp::ImportRoomKeys,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, &keys::imported(5, 7)));
    assert!(!mentions(&sim, keys::IMPORTING));
}

#[test]
fn a_wrong_passphrase_and_a_bad_file_show_in_the_dialog() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_dialog(KeyDirection::Import);
    pick(&ui, &mut sim, &sink);
    type_into(&ui, &mut sim, keys::PASSPHRASE, "wrong");
    click(&ui, &mut sim, Role::Button, keys::SUBMIT_IMPORT);
    ui.apply_event(Event::OpFinished {
        op: PendingOp::ImportRoomKeys,
        error: Some(Message::new("keys.wrong_passphrase")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "The room keys could not be imported"));
    assert!(mentions(&sim, keys::WRONG_PASSPHRASE));

    // The field was cleared when it went: type again and try.
    type_into(&ui, &mut sim, keys::PASSPHRASE, "again");
    click(&ui, &mut sim, Role::Button, keys::SUBMIT_IMPORT);
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, keys::WRONG_PASSPHRASE));
    ui.apply_event(Event::OpFinished {
        op: PendingOp::ImportRoomKeys,
        error: Some(Message::new("keys.bad_file")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, keys::BAD_FILE));

    // A file dialog that fails says so too.
    ui.apply_event(Event::KeyFilePicked {
        direction: KeyDirection::Import,
        picked: Err(Message::new("app.layout_pick").with("error", "no portal")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "The file dialog failed: no portal"));
}
