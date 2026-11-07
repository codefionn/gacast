//! Room key export and import: the dialog of Settings > Security that writes every room key
//! into a passphrase-protected file in the spec'd megolm export format, or reads one back.
//!
//! The passphrase never reaches this state. The UI's form holds it until the command carries
//! it to the adapter, inside a `Zeroizing<String>`.

/// Which way the keys go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyDirection {
    /// From this session into a file.
    Export,
    /// From a file into this session.
    Import,
}

impl KeyDirection {
    /// The pending op of a transfer this way.
    #[must_use]
    pub fn op(self) -> crate::PendingOp {
        match self {
            Self::Export => crate::PendingOp::ExportRoomKeys,
            Self::Import => crate::PendingOp::ImportRoomKeys,
        }
    }
}

/// Where the last transfer stands. A running one is also in `pending` as
/// `PendingOp::ExportRoomKeys` or `PendingOp::ImportRoomKeys`, and a failed one leaves its
/// reason in `errors` under that op.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum KeyStep {
    /// Nothing ran yet in this dialog, or the last run failed.
    #[default]
    Idle,
    /// The adapter is writing or reading the file.
    Running(KeyDirection),
    /// The file at `path` holds the keys.
    Exported { path: std::path::PathBuf },
    /// The file held `total` keys, and `imported` of them were new to this session.
    Imported { imported: u64, total: u64 },
}

/// The room key dialog: whether it shows, the file the user chose and the last transfer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyTransfer {
    /// The dialog that shows. `None` when it is closed. A transfer keeps running when the
    /// user closes it, and the dialog shows it again when it opens.
    pub dialog: Option<KeyDirection>,
    /// The file the user picked in the save or open dialog.
    pub path: Option<std::path::PathBuf>,
    pub step: KeyStep,
}

impl KeyTransfer {
    /// Whether a transfer is on its way.
    #[must_use]
    pub fn running(&self) -> bool {
        matches!(self.step, KeyStep::Running(_))
    }
}

/// How hard a passphrase is to guess, as the export dialog hints it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    /// Nothing typed yet.
    Empty,
    /// Shorter than the minimum: the dialog refuses it.
    TooShort,
    Weak,
    Fair,
    Strong,
}

/// A rough hint of how strong `passphrase` is. It counts length and kinds of characters
/// (lower case, upper case, digits, anything else); it is no estimate of entropy. `min` is the
/// shortest length the dialog accepts.
#[must_use]
pub fn passphrase_strength(passphrase: &str, min: usize) -> Strength {
    let len = passphrase.chars().count();
    if len == 0 {
        return Strength::Empty;
    }
    if len < min {
        return Strength::TooShort;
    }
    let kinds = [
        passphrase.chars().any(char::is_lowercase),
        passphrase.chars().any(char::is_uppercase),
        passphrase.chars().any(|c| c.is_ascii_digit()),
        passphrase
            .chars()
            .any(|c| !c.is_alphanumeric() && !c.is_whitespace()),
    ]
    .into_iter()
    .filter(|k| *k)
    .count();
    // Long passphrases of plain words are strong too.
    let score = kinds + usize::from(len >= 12) + usize::from(len >= 16) + usize::from(len >= 24);
    match score {
        0..=2 => Strength::Weak,
        3 => Strength::Fair,
        _ => Strength::Strong,
    }
}
