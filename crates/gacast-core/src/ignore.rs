//! Ignored users: the account's `m.ignored_user_list` and the Ignore / Unignore dialog.
//!
//! The server keeps the list. Core holds the copy the adapter last read and the dialog that
//! asks before a change. Hiding messages and invites from ignored users is the server's job
//! and the adapter's; core only decides when a change may go out.

use crate::{DialogState, UserId};

/// The open Ignore or Unignore dialog. Kept in `AppState::ignore_dialog`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoreDialog {
    pub user: UserId,
    /// The person's display name, if one is known.
    pub name: Option<String>,
    /// `true` asks to ignore the user, `false` to stop ignoring them.
    pub ignore: bool,
    pub state: DialogState,
}

/// Puts `list` into the order the settings show it: by user id, each once.
pub fn sorted_ignored(mut list: Vec<UserId>) -> Vec<UserId> {
    list.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    list.dedup();
    list
}
