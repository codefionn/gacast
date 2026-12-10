//! schnellui views, theme and scenarios for gacast.
//!
//! The views render from `gacast_core::AppState`, which [`Ui`] mirrors into
//! schnellui signals and patched lists. Clicks go through `Core::dispatch` and
//! then to a [`CommandSink`] the app provides. There is no async code here and
//! no tokio. The crate depends on `gacast-core` and `schnellui` only.
//!
//! The app drives it like this:
//!
//! 1. `let ui = Ui::new(Core::new(), sink); let mut app = ui.mount(w, h, scale);`
//! 2. For each adapter event, `ui.apply_event(event)`.
//! 3. After input and events, `ui.sync(&mut app)`, then run the frame.

pub mod changelog;
pub mod clipboard;
pub mod emoji;
pub mod fixtures;
pub mod format;
pub mod i18n;
pub mod keyed;
pub mod layouts;
pub mod licenses;
mod pictures;
mod qr;
pub mod reactions;
pub mod sas;
pub mod scenario;
pub mod server;
pub mod sink;
pub mod stage;
pub mod theme;
mod ui;
mod views;

pub use clipboard::{Clipboard, ClipboardPicture, MemoryClipboard, SystemClipboard};
pub use i18n::Language;
pub use keyed::{KeyedList, PatchStats};
pub use pictures::{Picture, PictureKind, PictureSpot, Pictures};
pub use server::{Face, ServerIcon, Symbol};
pub use sink::{CommandSink, RecordingSink};
pub use theme::{Layout, LayoutId, SizeId};
pub use ui::{
    Autostart, Crumb, LayoutChoice, NavPlace, PassphraseAnswer, PassphraseMode, PassphraseRequest,
    RoomGroup, RoomListContext, SettingsPlace, SettingsTab, Ui,
};
pub use views::{KeyField, LocationField, names, protection_text};
