//! The password change and the data download of the Account page.

/// Where the password change of the active account stands. A running change is also in
/// `pending` as `PendingOp::ChangePassword`, and a refused one leaves its reason in `errors`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PasswordStep {
    /// Nothing happened yet, or the last change was refused or cancelled.
    #[default]
    Idle,
    /// The homeserver wants the user to confirm with their identity provider. The browser shows
    /// `url`, and the change goes through once they did.
    Browser { url: String },
    /// The authorization server owns the password. The browser shows its account page at
    /// `url`; gacast does not learn whether the user changed anything there.
    Managed { url: String },
    /// The homeserver took the new password.
    Changed,
}

/// Where the download of the active account's data stands. A running download is also in
/// `pending` as `PendingOp::ExportData`, and a failed one leaves its reason in `errors`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DataExport {
    #[default]
    Idle,
    /// `done` of `total` rooms are written. Both are 0 until the rooms are counted.
    Running { done: u32, total: u32 },
    /// The file at `path` holds the data.
    Done { path: String },
}

/// Where the deactivation of the active account stands. A running one is also in `pending` as
/// `PendingOp::DeactivateAccount`, and a refused one leaves its reason in `errors`. A
/// deactivation the server took signs the account out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum DeactivateStep {
    #[default]
    Idle,
    /// The Deactivate account dialog is open.
    Asking,
    /// The authorization server owns the account. The browser shows its deactivation page at
    /// `url`; gacast does not learn whether the user went through with it.
    Managed { url: String },
}

/// The kind of a third-party identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Medium {
    Email,
    /// A phone number (`msisdn`).
    Phone,
}

/// An email address or phone number linked to the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreePid {
    pub medium: Medium,
    pub address: String,
}

/// Where adding an email address stands. A running request is also in `pending` as
/// `PendingOp::AddEmail`, and a refused one leaves its reason in `errors`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum EmailStep {
    #[default]
    Idle,
    /// The server mailed a link to `email`. The address is added once the user clicked it and
    /// confirms with their password.
    Sent { email: String },
    /// The address is being added.
    Adding { email: String },
}

/// The emails and phone numbers of the active account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreePids {
    /// `None` until the server answered.
    pub list: Option<Vec<ThreePid>>,
    pub email: EmailStep,
    /// The authorization server's account page, once opened for an OAuth account.
    pub managed: Option<String>,
}
