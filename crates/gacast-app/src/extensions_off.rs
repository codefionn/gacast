//! Stands in for `extensions.rs` when gacast is built without the `extensions` feature.
//!
//! The engine makes the same calls either way. Here no thread starts, no extension is read
//! from disk and every command is dropped. The UI hides the Extensions tab, so no extension
//! command should arrive.

use std::path::{Path, PathBuf};

use gacast_core::{AccountId, Command, ListDiff, RoomId, RoomSummary};
use gacast_matrix::MatrixHandle;
use gacast_platform::SealedBox;
use tokio::sync::mpsc::UnboundedSender;

use crate::{bridge::Item, engine::AccountFiles};

pub(crate) struct Extensions;

impl Extensions {
    pub(crate) fn start(
        _data_dir: &Path,
        _queue: UnboundedSender<Item>,
        _matrix: MatrixHandle,
        _files: AccountFiles,
    ) -> Self {
        Self
    }

    pub(crate) fn activate(&self, _account: AccountId, _dir: PathBuf, _key: SealedBox<[u8; 32]>) {}

    pub(crate) async fn deactivate(&self, _account: AccountId) {}

    pub(crate) fn command(&self, _cmd: Command) {}

    pub(crate) fn rooms(&self, _names: Vec<(RoomId, String)>) {}
}

/// Room names only matter to extensions, so nothing is tracked.
#[derive(Default)]
pub(crate) struct RoomNames {}

impl RoomNames {
    pub(crate) fn apply(
        &mut self,
        _account: Option<&AccountId>,
        _diff: &ListDiff<RoomSummary>,
    ) -> Option<Vec<(RoomId, String)>> {
        None
    }

    pub(crate) fn clear(&mut self, _account: &AccountId) -> Option<Vec<(RoomId, String)>> {
        None
    }
}
