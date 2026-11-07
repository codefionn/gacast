//! Trust state: this session's verification, cross-signing, recovery, the
//! account's sessions, the one open verification flow and identity warnings.

use crate::message::Message;
use zeroize::Zeroizing;

use crate::id::UserId;

/// Whether the account has a cross-signing identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrossSigning {
    #[default]
    Unknown,
    NotSetUp,
    Ready,
}

/// The state of secret storage and key backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Recovery {
    #[default]
    Unknown,
    Disabled,
    Enabled,
    /// Recovery is set up, but this session lacks some of its secrets.
    Incomplete,
}

/// Whether the account keeps a dehydrated device (MSC3814) on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dehydration {
    /// Not asked yet, or the server did not answer.
    #[default]
    Unknown,
    /// The server does not offer dehydrated devices.
    Unsupported,
    Off,
    On,
}

/// One device of the signed-in account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub device_id: String,
    pub display_name: Option<String>,
    pub this_session: bool,
    pub verified: bool,
    /// Milliseconds since the Unix epoch.
    pub last_seen_ts: Option<u64>,
}

/// Where the open verification flow stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerificationPhase {
    /// Sent or received, not accepted yet.
    Requested,
    /// Both sides agreed to verify. Emoji verification can start, and so can scanning
    /// their code. Their side cannot scan ours, or we cannot show one.
    Ready,
    /// Our QR code is out. `payload` is what to encode as the code, binary and starting with
    /// `MATRIX`. The other side can scan it. Emoji verification and scanning theirs stay
    /// possible.
    QrShown {
        payload: Vec<u8>,
    },
    /// The other side scanned our code. We ask the user whether it shows a green check, then
    /// confirm or deny.
    QrScannedByOther,
    /// Emoji verification is on its way: one side started it and the keys are being exchanged.
    /// The choice of methods is gone, the emoji follow.
    SasStarting,
    /// Seven emoji (symbol, name) to compare.
    Sas {
        emoji: Vec<(String, String)>,
    },
    /// This side confirmed, or scanned their code. The other side has not confirmed.
    WaitingForOther,
    Done,
    Cancelled(Message),
}

impl VerificationPhase {
    /// `Done` and `Cancelled` end the flow. The user dismisses them.
    pub fn is_finished(&self) -> bool {
        matches!(self, Self::Done | Self::Cancelled(_))
    }
}

/// The one verification flow that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verification {
    pub id: String,
    pub other_user: UserId,
    pub other_device: Option<String>,
    pub incoming: bool,
    /// Verifying another session of the same account.
    pub self_verification: bool,
    pub phase: VerificationPhase,
}

impl VerificationPhase {
    /// The phases in which the user can still pick a method: show or scan a code, or start emoji.
    pub fn choosing(&self) -> bool {
        matches!(self, Self::Ready | Self::QrShown { .. })
    }
}

/// A change to one part of [`TrustState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustPart {
    SessionVerified(bool),
    /// The SDK does not know yet (right after a restore). Not unverified.
    SessionUnknown,
    CrossSigning(CrossSigning),
    Recovery(Recovery),
    Dehydration(Dehydration),
    /// Whether this session keeps the dehydrated device fresh. It starts only once the
    /// recovery key opened Secret Storage in this run of the app.
    DehydrationRotating(bool),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrustState {
    pub session_verified: bool,
    /// Whether trust of this session is not known yet. Never counts as
    /// unverified, so the banner does not flash while the SDK catches up.
    pub session_unknown: bool,
    pub cross_signing: CrossSigning,
    pub recovery: Recovery,
    /// This session first, the rest by last seen, newest first.
    pub sessions: Vec<Session>,
    pub verification: Option<Verification>,
    /// Users in the open room whose identity changed. Cleared when another
    /// room opens.
    pub identity_warnings: Vec<UserId>,
    /// The part of `identity_warnings` whose user was verified before.
    pub identity_was_verified: Vec<UserId>,
    /// A freshly made recovery key, shown once. Dropped (and zeroed) by
    /// `DismissRecoveryKey` and when the account data is dropped.
    pub recovery_key: Option<Zeroizing<String>>,
    /// The dehydrated device, which receives messages while signed out.
    pub dehydration: Dehydration,
    /// This session rotates the dehydrated device. After a restart it does not until the
    /// recovery key is entered again.
    pub dehydration_rotating: bool,
}

impl TrustState {
    /// The account has a cross-signing identity but this session is not
    /// trusted by it. The app-wide banner shows this.
    pub fn session_unverified(&self) -> bool {
        !self.session_verified && !self.session_unknown && self.cross_signing == CrossSigning::Ready
    }

    /// A new request cannot start while another flow is still going.
    pub fn flow_open(&self) -> bool {
        self.verification
            .as_ref()
            .is_some_and(|v| !v.phase.is_finished())
    }

    pub(crate) fn set_sessions(&mut self, mut sessions: Vec<Session>) {
        // Stable sort: this session first, then newest seen first. Sessions
        // never seen go last.
        sessions.sort_by(|a, b| {
            b.this_session
                .cmp(&a.this_session)
                .then(b.last_seen_ts.cmp(&a.last_seen_ts))
        });
        self.sessions = sessions;
    }
}
