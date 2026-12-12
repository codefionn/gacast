//! Notices: what the app or another person asks of the user, kept as a list
//! instead of a dialog. They show on the home page, and the home entry counts
//! the unread ones.
//!
//! A notice with an action stays until the action is done or no longer
//! possible. Core derives those from its state after every command and
//! event, so they cannot go stale. A notice without an action (a finished
//! verification) stays until the user dismisses it.

use crate::id::{AccountId, RoomId, UserId};
use crate::message::Message;
use crate::model::Membership;
use crate::state::AppState;
use crate::trust::VerificationPhase;

/// The id of a notice, unique within one run. Newer notices have larger ids.
pub type NoticeId = u64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeKind {
    /// Someone asks to verify, or another session of the own account does.
    /// Accept and Decline.
    VerificationRequest {
        user: UserId,
        self_verification: bool,
    },
    /// An invite to a room. Join and Decline.
    Invite {
        room: RoomId,
        name: String,
        inviter: String,
    },
    /// The identity of someone in a joined encrypted room changed. `was_verified` is a
    /// verification violation (Withdraw, Verify again), otherwise a pin
    /// violation (OK).
    IdentityChange { user: UserId, was_verified: bool },
    /// The account has a cross-signing identity but this session is not
    /// trusted by it. Verify.
    SessionNotVerified,
    /// Recovery is off. Set up recovery.
    SetUpRecovery,
    /// A verification ended. `cancelled` holds the reason, `None` means done.
    /// Dismiss.
    VerificationEnded {
        user: UserId,
        self_verification: bool,
        cancelled: Option<Message>,
    },
    /// Someone else removed the user from a room: `by` kicked them, or banned them when
    /// `banned`, with `reason` if given. Dismiss.
    RemovedFromRoom {
        room: RoomId,
        name: String,
        by: String,
        reason: Option<String>,
        banned: bool,
    },
    /// A newer release of gacast is out. Install where the app installs it itself (`installs`),
    /// otherwise Open the release page. Per device: it shows for whichever account is active.
    UpdateAvailable { version: String, installs: bool },
    /// The app installed a release, which runs from the next start. Dismiss.
    UpdateInstalled { version: String },
}

impl NoticeKind {
    /// Whether the notice has an action. Those stay until it is done or no
    /// longer possible, and `DismissNotice` refuses them.
    pub fn actionable(&self) -> bool {
        !matches!(
            self,
            Self::VerificationEnded { .. }
                | Self::RemovedFromRoom { .. }
                | Self::UpdateInstalled { .. }
        )
    }

    /// Whether reading the notice is remembered across a derive. A request or an ended flow is
    /// a new event every time, so it always arrives unread.
    pub(crate) fn remembered_read(&self) -> bool {
        !matches!(
            self,
            Self::VerificationRequest { .. }
                | Self::VerificationEnded { .. }
                | Self::RemovedFromRoom { .. }
                | Self::UpdateInstalled { .. }
        )
    }

    /// Whether `other` is about the same thing, so a changed text updates the
    /// notice in place instead of making a new unread one.
    fn same_subject(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::VerificationRequest { .. }, Self::VerificationRequest { .. }) => true,
            (Self::Invite { room: a, .. }, Self::Invite { room: b, .. }) => a == b,
            (Self::IdentityChange { user: a, .. }, Self::IdentityChange { user: b, .. }) => a == b,
            (Self::SessionNotVerified, Self::SessionNotVerified)
            | (Self::SetUpRecovery, Self::SetUpRecovery) => true,
            // Another version is news: it comes as a new unread notice.
            (
                Self::UpdateAvailable { version: a, .. },
                Self::UpdateAvailable { version: b, .. },
            ) => a == b,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub id: NoticeId,
    pub account: AccountId,
    pub kind: NoticeKind,
    pub read: bool,
}

/// The actionable notices the state asks for now.
fn wanted(s: &AppState) -> Vec<NoticeKind> {
    let mut out = Vec::new();
    // Another person's request is held back while verification with other people is off:
    // it is cancelled once the saved setting says so.
    if let Some(v) = &s.trust.verification
        && v.incoming
        && v.phase == VerificationPhase::Requested
        && (v.self_verification || s.peer_verification)
    {
        out.push(NoticeKind::VerificationRequest {
            user: v.other_user.clone(),
            self_verification: v.self_verification,
        });
    }
    for r in &s.rooms {
        if let Membership::Invited { inviter } = &r.membership {
            out.push(NoticeKind::Invite {
                room: r.id.clone(),
                name: r.name.clone(),
                inviter: inviter.clone(),
            });
        }
    }
    for (user, was_verified) in s.violating_users() {
        out.push(NoticeKind::IdentityChange { user, was_verified });
    }
    if s.trust.session_unverified() {
        out.push(NoticeKind::SessionNotVerified);
    }
    if s.trust.recovery == crate::trust::Recovery::Disabled {
        out.push(NoticeKind::SetUpRecovery);
    }
    out.extend(s.update.wanted());
    out
}

/// Adds a notice for the active account, newest first. Does nothing without
/// an active account.
pub(crate) fn push(s: &mut AppState, kind: NoticeKind) {
    let Some(account) = s.active_account.clone() else {
        return;
    };
    let read = kind.remembered_read()
        && s.read_notices
            .iter()
            .any(|(a, k)| a == &account && k == &kind);
    s.notice_seq += 1;
    let id = s.notice_seq;
    s.notices.insert(
        0,
        Notice {
            id,
            account,
            read,
            kind,
        },
    );
}

/// Forgets the read entries of the active account that `resolved` accepts. Called when the thing
/// a notice was about is settled, so a new event of the same kind arrives unread.
pub(crate) fn forget_read(s: &mut AppState, resolved: impl Fn(&NoticeKind) -> bool) {
    let Some(account) = s.active_account.clone() else {
        return;
    };
    s.read_notices
        .retain(|(a, k)| a != &account || !resolved(k));
}

/// Brings the actionable notices in line with the state. Returns whether the
/// list changed.
pub(crate) fn sync(s: &mut AppState) -> bool {
    let want = wanted(s);
    let active = s.active_account.clone();
    let before = s.notices.clone();
    // Actionable notices of an account that is not active are stale: its data
    // is gone and comes back when it is active again.
    s.notices
        .retain(|n| !n.kind.actionable() || Some(&n.account) == active.as_ref());
    // A read identity notice is remembered only while the change is open. Once it is
    // resolved, the next change of that user comes back unread.
    if let Some(account) = active.clone() {
        s.read_notices.retain(|(a, k)| {
            a != &account || !matches!(k, NoticeKind::IdentityChange { .. }) || want.contains(k)
        });
    }
    let mut add = Vec::new();
    let mut kept = vec![false; s.notices.len()];
    for kind in want {
        let slot = s
            .notices
            .iter()
            .position(|n| n.kind.actionable() && n.kind.same_subject(&kind));
        match slot {
            Some(i) => {
                // The same user's change became another kind (pin to verification
                // violation): it is news, unless that one was read.
                if s.notices[i].kind != kind && matches!(kind, NoticeKind::IdentityChange { .. }) {
                    let account = s.notices[i].account.clone();
                    s.notices[i].read = s
                        .read_notices
                        .iter()
                        .any(|(a, k)| a == &account && k == &kind);
                }
                s.notices[i].kind = kind;
                kept[i] = true;
            }
            None => add.push(kind),
        }
    }
    let mut i = 0;
    s.notices.retain(|n| {
        let keep = !n.kind.actionable() || kept[i];
        i += 1;
        keep
    });
    for kind in add.into_iter().rev() {
        push(s, kind);
    }
    s.notices != before
}

impl AppState {
    /// The notices of the active account, newest first.
    pub fn active_notices(&self) -> impl Iterator<Item = &Notice> {
        let active = self.active_account.clone();
        self.notices
            .iter()
            .filter(move |n| Some(&n.account) == active.as_ref())
    }

    /// How many notices of the active account were not seen yet.
    pub fn unread_notices(&self) -> u32 {
        self.active_notices().filter(|n| !n.read).count() as u32
    }
}
