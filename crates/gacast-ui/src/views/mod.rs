//! The views. Every size and color here comes from `crate::theme` or from the
//! schnellui `Theme` that `themed` hands in. A test fails on a literal.

mod account;
mod add;
mod audio;
mod call_volume;
mod calls;
pub(crate) use calls::row_marker;
pub(crate) use video::tile_counts;
mod changelog;
pub(crate) mod common;
mod composer;
mod create;
pub(crate) use create::new_dm_pick;
mod echo;
mod edit_history;
mod editor;
mod explore;
mod extensions;
mod film;
mod forward;
pub(crate) mod hierarchy;
mod home;
mod ignore;
mod invite;
mod key_export;
mod knock;
mod leave;
mod licenses;
mod link;
mod location;
mod lock;
mod log_view;
mod login;
mod members;
mod message;
mod moderation;
mod notifications;
mod overview;
mod passphrase;
mod paste;
mod people;
mod pins;
mod poll;
mod power_levels;
pub(crate) mod preview;
mod profile;
mod recording;
mod room_settings;
mod rooms;
mod sas_emoji;
mod search;
mod settings;
pub(crate) mod setup;
mod sidebar;
mod space_children;
mod storage;
mod switcher;
mod thread;
pub(crate) mod timeline;
pub(crate) mod tombstone;
mod trust;
mod video;
mod viewer;

/// The accessible names the e2e tests click and type into, by screen.
pub mod names {
    pub use super::account::names as account;
    pub use super::add::names as add;
    pub use super::audio::names as audio;
    pub use super::call_volume::names as call_volume;
    pub use super::calls::names as calls;
    pub use super::changelog::names as changelog;
    pub use super::composer::names as composer;
    pub use super::create::dm_names as new_dm;
    pub use super::create::room_names as new_room;
    pub use super::echo::names as echo;
    pub use super::edit_history::names as edit_history;
    pub use super::explore::names as explore;
    pub use super::extensions::names as extensions;
    pub use super::film::names as film;
    pub use super::forward::names as forward;
    pub use super::hierarchy::names as hierarchy;
    pub use super::home::names as home;
    pub use super::ignore::names as ignore;
    pub use super::invite::names as invite;
    pub use super::key_export::names as keys;
    pub use super::knock::names as knock;
    pub use super::leave::names as leave;
    pub use super::licenses::names as licenses;
    pub use super::link::names as link;
    pub use super::location::names as location;
    pub use super::lock::names as lock;
    pub use super::log_view::names as logs;
    pub use super::login::names as login;
    pub use super::members::names as members;
    pub use super::message::names as message;
    pub use super::moderation::names as moderation;
    pub use super::notifications::names as notifications;
    pub use super::passphrase::names as passphrase;
    pub use super::paste::names as paste;
    pub use super::people::names as people;
    pub use super::pins::names as pins;
    pub use super::poll::names as poll;
    pub use super::power_levels::names as power;
    pub use super::preview::names as preview;
    pub use super::profile::names as profile;
    pub use super::recording::names as recording;
    pub use super::room_settings::names as room_settings;
    pub use super::rooms::invite_names as invites;
    pub use super::rooms::list_names as rooms;
    pub use super::search::names as search;
    pub use super::settings::names as settings;
    pub use super::sidebar::names as sidebar;
    pub use super::space_children::names as space_children;
    pub use super::storage::names as storage;
    pub use super::switcher::names as switcher;
    pub use super::tombstone::names as tombstone;
    pub use super::trust::names as trust;
    pub use super::video::names as video;
    pub use super::viewer::names as viewer;
}

pub(crate) use ignore::{IgnoreKey, ignored_region};
pub use key_export::KeyField;
pub(crate) use key_export::{KeyDialogKey, KeyForm};
pub(crate) use knock::{KnockForm, KnockKey, RequestsKey};
pub use location::LocationField;
pub(crate) use location::{LocationForm, LocationKey, words as location_words};
pub(crate) use lock::{
    FOCUS_PASSPHRASE as LOCK_FOCUS_PASSPHRASE, FOCUS_UNLOCK as LOCK_FOCUS_UNLOCK,
};
pub(crate) use login::{
    FOCUS_CHECK_CODE as LOGIN_FOCUS_CHECK_CODE, FOCUS_PASSWORD as LOGIN_FOCUS_PASSWORD,
    FOCUS_SERVER as LOGIN_FOCUS_SERVER, FOCUS_USERNAME as LOGIN_FOCUS_USERNAME,
};
pub(crate) use moderation::{ModerationKey, ReportKey};
pub(crate) use passphrase::PASSPHRASE_FOCUS;
pub use profile::protection_text;
pub(crate) use search::SEARCH_INPUT;
pub(crate) use settings::{
    LAYOUT_NOTE_FOCUS, language_choices, language_focus, layout_focus, layout_name,
    nav as settings_nav, page as settings_page, size_focus, size_name, tabs as settings_tabs,
};
pub(crate) use space_children::{SpaceChildrenKey, SpaceRowsKey};
pub(crate) use trust::session_label;

/// The layout editor's preview, as a replacement view.
pub(crate) fn layout_preview(ui: &Ui, narrow: bool) -> AnyView {
    editor::preview(ui, narrow)
}

use crate::theme::{GROW, SHRINK};
use gacast_core::Command;
use schnellui::widgets::{
    Align, AnyView, Column, Flex, Justify, Pad, ResponsiveQuery, Row, TextAlign, View as _,
};

use crate::theme::{size, space};
use crate::ui::{
    DockKey, ListSlot, MainKey, MainSlot, OverlayKey, RoomBannerKey, RootKey, Ui, VerifyDock,
};
use common::{boxed, themed};

pub(crate) use composer::{composer, emoji_grid, mention_list, send_button, typing_line};
pub(crate) use sidebar::{sidebar_head, sidebar_tail};
pub(crate) use timeline::header;

/// The trust banner at the top of the DM list, as a replacement view.
pub(crate) fn list_banner(ui: &Ui) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| trust::list_banner(&ui, t)))
}

/// The filter field of the room list, as a replacement view.
pub(crate) fn room_filter_field(ui: &Ui) -> AnyView {
    rooms::filter_field(ui)
}

/// The rows of the member list under its filter, as a replacement view.
/// The member list's filter field, as a replacement view.
pub(crate) fn member_filter_field(ui: &Ui, members: &crate::ui::MembersDock) -> AnyView {
    people::filter_field(ui, members)
}

/// The button that empties the member filter, as a replacement view.
pub(crate) fn member_filter_clear(ui: &Ui, filled: bool) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| people::filter_clear(&ui, t, filled)))
}

pub(crate) fn member_rows(ui: &Ui, members: &crate::ui::MembersDock) -> AnyView {
    let (ui, members) = (ui.clone(), members.clone());
    boxed(themed(move |t| people::member_rows(&ui, t, &members)))
}

/// The thread composer's Send, off or not, as a replacement view.
pub(crate) fn thread_send(ui: &Ui, key: (bool, bool, bool)) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| thread::send_button(&ui, t, key)))
}

/// The messages of the open thread, as a replacement view.
pub(crate) fn thread_rows(ui: &Ui, thread: &crate::ui::ThreadDock) -> AnyView {
    let (ui, thread) = (ui.clone(), thread.clone());
    boxed(themed(move |t| thread::thread_rows(&ui, t, &thread)))
}

/// The button that clears the room list's filter, as a replacement view.
pub(crate) fn room_filter_clear(ui: &Ui, filled: bool) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| rooms::filter_clear(&ui, t, filled)))
}

/// The search fields of Explore, as a replacement view.
pub(crate) fn explore_search(ui: &Ui) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| explore::search_bar(&ui, t)))
}

/// The rooms of the "Add existing rooms" picker, as a replacement view.
pub(crate) fn space_rows(ui: &Ui, key: &SpaceRowsKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| space_children::rows_view(&ui, t, &key)))
}

/// The rooms of an extension's room picker, as a replacement view.
pub(crate) fn ext_rows(ui: &Ui, key: &crate::ui::PickerRowsKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| extensions::picker_rows(&ui, t, &key)))
}

/// The lines of the log viewer, as a replacement view.
pub(crate) fn log_rows(ui: &Ui, key: &crate::ui::LogRowsKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| log_view::log_rows(&ui, t, &key)))
}

/// The rooms of the Forward dialog, as a replacement view.
pub(crate) fn forward_rows(ui: &Ui, key: &crate::ui::ForwardRowsKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| forward::forward_rows(&ui, t, &key)))
}

/// The people the New message field finds, as a replacement view.
pub(crate) fn dm_people(ui: &Ui, typed: &str) -> AnyView {
    let (ui, typed) = (ui.clone(), typed.to_owned());
    boxed(themed(move |t| create::dm_people(&ui, t, &typed)))
}

/// The rooms of the Go to dialog, as a replacement view.
pub(crate) fn switch_rows(ui: &Ui, key: &crate::ui::SwitchRowsKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| switcher::switch_rows(&ui, t, &key)))
}

/// The people of the Invite dialog, as a replacement view.
pub(crate) fn invite_rows(ui: &Ui, key: &crate::ui::InviteRowsKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| invite::invite_rows(&ui, t, &key)))
}

/// The pinned bar of the open room, as a replacement view.
pub(crate) fn pinned_bar(ui: &Ui, key: &crate::ui::PinsKey) -> AnyView {
    let shows = !(key.pins.is_empty() && key.error.is_none() && !key.loading);
    let (ui, key) = (ui.clone(), key.clone());
    timeline::gapped(boxed(themed(move |t| pins::bar(&ui, t, &key))), shows)
}

/// The composer's Attach, Location and Poll, or their menu, as a replacement view.
pub(crate) fn composer_tools(ui: &Ui, key: (bool, bool, bool)) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| composer::tools(&ui, t, key)))
}

/// Explore's spinner line, as a replacement view.
pub(crate) fn explore_loading(words: &Option<String>) -> AnyView {
    let words = words.clone();
    boxed(themed(move |t| explore::loading(t, words.clone())))
}

/// The middle of a timeline with no rows, as a replacement view.
pub(crate) fn timeline_empty(ui: &Ui, key: timeline::EmptyKey) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |t| timeline::empty_state(&ui, t, key)))
}

/// The replaced-room banner and the link to the older room, as a replacement view.
pub(crate) fn tombstone_bar(ui: &Ui, key: &tombstone::TombstoneKey) -> AnyView {
    let shows = key.successor.is_some() || key.predecessor.is_some();
    let (ui, key) = (ui.clone(), key.clone());
    timeline::gapped(boxed(themed(move |t| tombstone::bar(&ui, t, &key))), shows)
}

/// The banners under the room header, as a replacement view.
pub(crate) fn room_banner(ui: &Ui, key: &RoomBannerKey) -> AnyView {
    let shows = key.unverified || !key.warnings.is_empty();
    let (ui, key) = (ui.clone(), key.clone());
    timeline::gapped(
        boxed(themed(move |t| trust::room_banner(&ui, t, &key))),
        shows,
    )
}

pub(crate) fn profile_card(ui: &Ui, key: &crate::ui::CardKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| profile::card_view(&ui, t, &key)))
}

pub(crate) fn profile_sessions(ui: &Ui, key: &crate::ui::SessionsKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| trust::sessions_section(&ui, t, &key)))
}

pub(crate) fn profile_link(ui: &Ui, key: &crate::ui::LinkKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| link::link_section(&ui, t, &key)))
}

pub(crate) fn lock_call(ui: &Ui, call: Option<bool>) -> AnyView {
    let ui = ui.clone();
    boxed(themed(move |_t| lock::call_controls(&ui, call)))
}

pub(crate) fn profile_lock(ui: &Ui, key: &crate::ui::LockKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| lock::card(&ui, t, &key)))
}

pub(crate) fn settings_update(ui: &Ui, key: &gacast_core::UpdateState) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| settings::update_card(&ui, t, &key)))
}

pub(crate) fn profile_storage(ui: &Ui, key: &crate::ui::StorageKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| storage::card(&ui, t, &key)))
}

pub(crate) fn profile_password(ui: &Ui, key: &crate::ui::PasswordKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| profile::password_card(&ui, t, &key)))
}

pub(crate) fn profile_licenses(ui: &Ui, key: &crate::ui::LicensesKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| licenses::library_list(&ui, t, &key)))
}

pub(crate) fn profile_identity(ui: &Ui, key: &crate::ui::IdentityKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| profile::identity_card(&ui, t, &key)))
}

pub(crate) fn profile_threepids(ui: &Ui, key: &crate::ui::ThreePidKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| account::threepid_card(&ui, t, &key)))
}

pub(crate) fn profile_export(ui: &Ui, key: &crate::ui::ExportKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| profile::export_card(&ui, t, &key)))
}

pub(crate) fn profile_recovery(ui: &Ui, key: &crate::ui::RecoveryKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| trust::recovery_section(&ui, t, &key)))
}

pub(crate) fn profile_notifications(ui: &Ui, key: &crate::ui::NotificationsKey) -> AnyView {
    notifications::page(ui, key)
}

/// The page of the echo setup, under Audio and calls.
pub(crate) fn echo_setup(ui: &Ui, key: &crate::ui::EchoKey) -> AnyView {
    echo::page(ui, key)
}

pub(crate) fn profile_audio(ui: &Ui, key: &crate::ui::AudioKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| calls::audio_section(&ui, t, &key)))
}

/// The call bar at the bottom of the sidebar column.
pub(crate) fn call_bar(ui: &Ui, key: &crate::ui::CallBarKey) -> AnyView {
    calls::call_bar(ui, key)
}

/// The participant list above the open room's timeline.
pub(crate) fn call_panel(ui: &Ui, key: &crate::ui::CallPanelKey) -> AnyView {
    // Only the card over the chat has the chat's bars and messages under it: stacked, or in
    // theater mode with the chat, where the first message touched the card's foot.
    let stacked = key.call.as_ref().is_some_and(|call| {
        call.stage.is_none() || call.layout == crate::ui::RoomLayout::Theater { chat: true }
    });
    timeline::gapped(calls::call_panel(ui, key), stacked)
}

pub(crate) fn profile_extensions(ui: &Ui, key: &crate::ui::ExtensionsKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| {
        extensions::extensions_section(&ui, t, &key)
    }))
}

/// The sign-in screen while signed out, the shell once signed in.
pub(crate) fn root(ui: &Ui, key: &RootKey) -> AnyView {
    let ui = ui.clone();
    match key.clone() {
        RootKey::Shell => boxed(themed(move |t| shell(&ui, t))),
        RootKey::Starting => boxed(themed(move |t| starting(&ui, t))),
        setup @ RootKey::Setup { .. } => boxed(themed(move |t| setup::screen(&ui, t, &setup))),
        lock @ RootKey::Lock { .. } => boxed(themed(move |t| lock::screen(&ui, t, &lock))),
        page => sign_in_page(&ui, page, login::Place::Window),
    }
}

/// The sign-in page `key` names, in the window or as a step of the setup wizard.
/// Builds a sign-in page: in the setup wizard's card its forms take the card's width.
fn at<R>(place: login::Place, build: impl FnOnce() -> R) -> R {
    if place == login::Place::Step {
        crate::theme::with_wide_form(build)
    } else {
        build()
    }
}

fn sign_in_page(ui: &Ui, key: RootKey, place: login::Place) -> AnyView {
    let ui = ui.clone();
    match key {
        RootKey::Server { message, pending } => boxed(themed(move |t| {
            at(place, || login::server(&ui, t, &message, pending, place))
        })),
        RootKey::Methods {
            server,
            methods,
            starting,
            message,
            pending,
        } => boxed(themed(move |t| {
            at(place, || {
                place.wrap(
                    t,
                    login::methods(
                        &ui, t, &server, &methods, starting, &message, pending, place,
                    ),
                )
            })
        })),
        RootKey::Waiting { url, .. } => boxed(themed(move |t| login::waiting(&ui, t, &url, place))),
        RootKey::Device {
            user_code,
            verification_uri,
            ..
        } => boxed(themed(move |t| {
            login::device(&ui, t, &user_code, &verification_uri, place)
        })),
        RootKey::Register {
            server,
            signup,
            step,
            message,
            pending,
        } => boxed(themed(move |t| {
            at(place, || {
                login::register(&ui, t, &server, &signup, &step, &message, pending, place)
            })
        })),
        RootKey::Qr {
            phase,
            message,
            scan,
            ..
        } => boxed(themed(move |t| {
            login::qr(&ui, t, &phase, &message, scan.as_ref(), place)
        })),
        // Under the storage passphrase prompt the page is empty: the prompt comes first,
        // and the card around it read as a second thing to fill in.
        RootKey::Shell
        | RootKey::Starting
        | RootKey::Lock { .. }
        | RootKey::Setup { .. }
        | RootKey::Veiled => common::nothing(),
    }
}

/// The wait while the stored accounts open: one quiet line in the middle of the window, where
/// the sign-in card would have stood.
fn starting(ui: &Ui, t: &schnellui::widgets::Theme) -> AnyView {
    boxed(
        Column::new()
            .fill()
            .align(Align::Center)
            .justify(Justify::Center)
            .child(common::loading_line(t, ui.t("start.opening"))),
    )
}

fn shell(ui: &Ui, _t: &schnellui::widgets::Theme) -> AnyView {
    let list = ui.list_slot();
    let main = ui.main_slot();
    let regions = &ui.inner.regions;
    let rail_hidden = ui.rail_hidden();
    let rail_ref = regions.rail.begin(rail_hidden);
    let list_ref = regions.list.begin(list.clone());
    let main_ref = regions.main.begin(main.clone());
    let dock = ui.dock_key();
    let dock_ref = regions.dock.begin(dock.clone());
    boxed(
        Row::new()
            .fill()
            .align(Align::Stretch)
            .child(crate::ui::AnyViewRef::new(rail_ref, rail(ui, rail_hidden)))
            .child(crate::ui::AnyViewRef::new(list_ref, list_column(ui, &list)))
            // The pane's flex settings sit in its view (see `main_pane`), so a panel that
            // opens in a narrow window can take the whole width.
            .child(crate::ui::AnyViewRef::new(main_ref, main_pane(ui, &main)))
            .child(crate::ui::AnyViewRef::new(dock_ref, dock_view(ui, &dock))),
    )
}

/// The rail at the window's left edge, or nothing while it is `hidden`: one tile of a call
/// that fills the window has the rail's width too. A region of its own, so hiding it builds
/// nothing else again.
pub(crate) fn rail(ui: &Ui, hidden: bool) -> AnyView {
    if hidden {
        return common::nothing();
    }
    let ui = ui.clone();
    boxed(
        // A pane that fills its parent asks for the whole window width, so
        // the fixed columns must not give way to it.
        Flex::new().shrink(space::none()).child(themed(move |t| {
            let (head, tail) = (ui.head_key(), ui.tail_key());
            let regions = &ui.inner.regions;
            let head_ref = regions.head.begin(head.clone());
            let tail_ref = regions.tail.begin(tail.clone());
            sidebar::sidebar(&ui, t, (head_ref, head), (tail_ref, tail))
        })),
    )
}

/// The side panel on the right of the shell, or nothing while it is closed. It is
/// `size::dock()` wide. A window that cannot hold everything keeps the rail and the room list.
/// With a room or a page open the panel lies over the right side of the pane (below
/// `size::dock_beside()`), and the pane keeps its width under it. Below `size::NARROW` the
/// panel takes the place of the list and the pane. With only a list selected the empty pane
/// goes first, then the list (below `size::list_alone()`). Where the pane is gone the panel has
/// all the width that is left.
pub(crate) fn dock_view(ui: &Ui, key: &DockKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    match &key {
        DockKey::Closed => common::nothing(),
        DockKey::Verification(verify) => {
            let panel = |ui: &Ui, verify: &VerifyDock| {
                let (ui, verify) = (ui.clone(), verify.clone());
                themed(move |t| {
                    trust::verification_panel(
                        &ui,
                        t,
                        verify.flow.as_ref(),
                        verify.show_qr,
                        verify.scan.as_ref(),
                        verify.room as f32,
                        verify.span as f32,
                    )
                })
            };
            dock_flex(ui.inner.dock_w, verify.place, panel(&ui, verify))
        }
        DockKey::User(user) => {
            let place = user.place;
            let user = user.clone();
            dock_flex(
                ui.inner.dock_w,
                place,
                themed(move |t| people::user_panel(&ui, t, &user)),
            )
        }
        DockKey::Thread(thread) => {
            let place = thread.place;
            let thread = thread.clone();
            dock_flex(
                ui.inner.dock_w,
                place,
                themed(move |t| thread::thread_panel(&ui, t, &thread)),
            )
        }
        DockKey::Threads(threads) => {
            let place = threads.place;
            let threads = threads.clone();
            dock_flex(
                ui.inner.dock_w,
                place,
                themed(move |t| thread::thread_list(&ui, t, &threads)),
            )
        }
        DockKey::Search(search) => {
            let place = search.place;
            let search = search.clone();
            dock_flex(
                ui.inner.dock_w,
                place,
                themed(move |t| search::search_panel(&ui, t, &search)),
            )
        }
        DockKey::Members(members) => {
            let place = members.place;
            let members = members.clone();
            dock_flex(
                ui.inner.dock_w,
                place,
                themed(move |t| people::member_panel(&ui, t, &members)),
            )
        }
    }
}

/// The dock's flex settings around `panel`. Beside the main pane it is `theme::dock_for` the
/// window's width wide, wider in a wide window, and never gives way. Alone: the pane is gone and the panel grows into the width that is left.
/// Over: it takes no width in the shell, so the pane keeps its own, and it lies over the
/// pane's right side with a shadow that lifts it off the room.
fn dock_flex(
    width: schnellui::signal::Signal<f32>,
    place: crate::ui::DockPlace,
    panel: impl schnellui::widgets::View,
) -> AnyView {
    use crate::ui::DockPlace;
    match place {
        DockPlace::Alone => boxed(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(panel),
        ),
        DockPlace::Beside => boxed(
            Flex::new()
                .basis(width.get())
                .shrink(space::none())
                .min_width(width.get())
                .child(panel)
                .reactive_attr(schnellui::widgets::Attribute::Basis, move || width.get())
                .reactive_attr(schnellui::widgets::Attribute::MinWidth, move || width.get()),
        ),
    }
}

/// The room list column for the selected space or the direct messages.
pub(crate) fn list_column(ui: &Ui, slot: &ListSlot) -> AnyView {
    let ui = ui.clone();
    let key = slot.key.clone();
    // The flex settings sit in the view, so a replaced column keeps them: it never gives way
    // to a pane that fills its parent or to a docked panel.
    let flex = Flex::new()
        .shrink(space::none())
        .child(themed(move |t| rooms::room_list(&ui, t, &key)));
    // An open panel takes the list's place in a window too small for both.
    match slot.yields {
        Some(under) => boxed(flex.show_when(ResponsiveQuery::viewport().min_width(under.width()))),
        None => boxed(flex),
    }
}

/// The pane right of the lists. It has no width of its own: it takes what the sidebar, the
/// list and the docked panel leave, and at least `size::main_min()`. In a window too small to
/// give it `size::main_beside_dock()` beside an open panel, the panel replaces it and it takes
/// no room at all.
pub(crate) fn main_pane(ui: &Ui, slot: &MainSlot) -> AnyView {
    let ui = ui.clone();
    let key = slot.key.clone();
    let pane = boxed(themed(move |t| {
        let pane = match &key {
            MainKey::Welcome {
                dms,
                empty,
                back,
                forward,
            } => welcome(&ui, t, *dms, *empty, *back, *forward),
            MainKey::Overview(key) => overview::overview(&ui, t, key),
            MainKey::Home(home) => home::home(&ui, t, home),
            MainKey::Room(_, layout, under_call) => {
                timeline::timeline(&ui, t, *layout, *under_call)
            }
            MainKey::Explore { back, forward } => explore::explore(&ui, t, *back, *forward),
            MainKey::Hierarchy(key) => hierarchy::hierarchy(&ui, t, key),
            MainKey::Profile(account, ..) => {
                settings::settings(&ui, t, account.as_ref().map(|(a, sync)| (a, *sync)))
            }
            MainKey::ExtensionPanel {
                name,
                version,
                about,
                panel,
                ..
            } => extensions::panel_pane(
                &ui,
                t,
                extensions::PanelHead {
                    name,
                    version,
                    about,
                },
                panel.as_ref(),
            ),
        };
        // The pad stretches to the pane's width, so the pane's own `fill` has a
        // definite box to fill.
        boxed(
            Column::new().fill().align(Align::Stretch).child(
                Flex::new()
                    .grow(GROW)
                    .basis(space::none())
                    // One tile of a call filling the window has it edge to edge.
                    .child({
                        let full = matches!(key, MainKey::Room(_, crate::ui::RoomLayout::Full, _));
                        let inset = if full { space::none() } else { space::l() };
                        // Home scrolls to the window's foot, so a card that goes on under the
                        // edge fades there. Over a strip of page the fade read as a scrollbar.
                        let foot = if matches!(key, MainKey::Home(_)) {
                            space::none()
                        } else {
                            inset
                        };
                        Pad::insets(schnellui::layout::EdgeInsets {
                            top: inset,
                            left: inset,
                            right: inset,
                            bottom: foot,
                        })
                        .child(pane)
                    }),
            ),
        )
    }));
    let flex = Flex::new()
        .grow(GROW)
        .shrink(SHRINK)
        .basis(space::none())
        .min_width(size::main_min())
        .child(pane);
    match slot.yields {
        Some(under) => boxed(flex.show_when(ResponsiveQuery::viewport().min_width(under.width()))),
        None => boxed(flex),
    }
}

/// The panel where no room is open. With nothing in the list beside it, it is a welcome: a
/// line that says how to start, the one filled button and two outline buttons of its width
/// under it, in a block in the middle of the pane. In the direct messages a new chat is the
/// filled button; elsewhere public rooms come first. With rooms in the list it is quiet: a
/// muted mark, a line that asks for a pick and one outline button, as the rail and the list's
/// own + already hold the other ways in. The sync state is a quiet caption at the bottom, and
/// only while there is something to say: a sync that is up to date says nothing.
fn welcome(
    ui: &Ui,
    t: &schnellui::widgets::Theme,
    dms: bool,
    empty: bool,
    back: bool,
    forward: bool,
) -> AnyView {
    let sync = ui.inner.sig.sync;
    let rooms = ui.inner.sig.rooms_shown;
    let (rooms_ui, sync_ui) = (ui.clone(), ui.clone());
    let (explore_ui, add_ui, dm_ui) = (ui.clone(), ui.clone(), ui.clone());
    let healthy = ui.t("sync.idle");
    let muted = t.text_muted;
    let mut page = Column::new().fill().align(Align::Stretch);
    if back || forward {
        page = page.child(
            Row::new()
                .height(size::ACTION)
                .align(Align::Center)
                .child(settings::nav_buttons(ui, t, back, forward)),
        );
    }
    let shape = |label: &str, main: bool| {
        let b = common::button(ui.t(label)).width(crate::theme::welcome_action());
        if main {
            b
        } else {
            b.appearance(schnellui::widgets::ButtonAppearance::Outline)
        }
    };
    let explore = move |b: schnellui::widgets::Button| {
        b.on_click(move || explore_ui.dispatch(Command::OpenExplore))
    };
    let dm = move |b: schnellui::widgets::Button| b.on_click(move || dm_ui.open_new_dm());
    let block = if empty {
        Column::new()
            .align(Align::Center)
            .gap(space::l())
            .child(
                Column::new()
                    .align(Align::Center)
                    .gap(space::s())
                    .child(common::heading(ui.t("welcome.title")))
                    .child(common::muted_dynamic_wrapped(
                        t,
                        TextAlign::Center,
                        move || {
                            // A filter that matches nothing hides the rooms: they are
                            // still there to pick.
                            let none = rooms.get() == 0 && rooms_ui.room_filter().is_empty();
                            rooms_ui.t(if none {
                                "welcome.empty"
                            } else if dms {
                                "welcome.pick_dm"
                            } else {
                                "welcome.pick"
                            })
                        },
                    )),
            )
            // The ways to get a room, in words: the rail's icons say the same with none. One
            // of them is the filled button, and the other two are outline buttons under it,
            // all three one gap apart.
            .child({
                let explore = explore(shape("welcome.explore", !dms));
                let add = shape("welcome.add", false).on_click(move || add_ui.open_add());
                let dm = dm(shape("welcome.dm", dms));
                let column = Column::new().align(Align::Center).gap(space::s());
                if dms {
                    column.child(dm).child(explore).child(add)
                } else {
                    column.child(explore).child(add).child(dm)
                }
            })
    } else {
        // A returning user picks from the list: no welcome, one way to something new.
        let (title, line, action) = if dms {
            ("welcome.none_open_dm", "welcome.pick_dm", "welcome.dm")
        } else {
            ("welcome.none_open", "welcome.pick", "welcome.explore")
        };
        let button = shape(action, false);
        let button = if dms { dm(button) } else { explore(button) };
        let mark = if dms {
            schnellui_icons_md::MdIcon::outlined("forum", schnellui_icons_md::outlined::ICON_FORUM)
        } else {
            schnellui_icons_md::MdIcon::outlined("tag", schnellui_icons_md::outlined::ICON_TAG)
        };
        Column::new()
            .align(Align::Center)
            .gap(space::l())
            .child(
                Column::new()
                    .align(Align::Center)
                    .gap(space::s())
                    .child(mark.size(crate::theme::welcome_mark()).color(muted))
                    .child(
                        schnellui::widgets::Text::new(ui.t(title))
                            .size(crate::theme::text::lead())
                            .bold(),
                    )
                    .child({
                        let line = ui.t(line);
                        common::muted_dynamic_wrapped(t, TextAlign::Center, move || line.clone())
                    }),
            )
            .child(button)
    };
    boxed(
        page.child(
            Flex::new().grow(GROW).basis(space::none()).child(
                Column::new()
                    .fill()
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .child(
                        Column::new()
                            .width(crate::theme::content_body())
                            // Never wider than the pane gives it: in a narrow window the
                            // column shrinks and its text reflows instead of spilling left
                            // over the list.
                            .fit_parent()
                            .align(Align::Center)
                            .child(block),
                    ),
            ),
        )
        .child(
            schnellui::widgets::Text::dynamic(move || {
                let state = sync.get();
                if state == healthy {
                    return String::new();
                }
                sync_ui.f("welcome.sync", &[("state", &state)])
            })
            .size(crate::theme::text::caption())
            .wrap(schnellui::widgets::WrapMode::Word)
            .align(TextAlign::Center)
            .role(schnellui::a11y::Role::Status)
            .reactive_attr(schnellui::widgets::Attribute::Color, move || muted),
        ),
    )
}

/// The stand-in that notes where the open dialogs stand, as a replacement view.
pub(crate) fn dialog_pin(ui: &Ui) -> AnyView {
    boxed(common::DialogPin { ui: ui.clone() })
}

/// Dialogs above everything else. Empty when none is open.
pub(crate) fn overlay(ui: &Ui, key: &OverlayKey) -> AnyView {
    let ui = ui.clone();
    let key = key.clone();
    boxed(themed(move |t| {
        // A locked app shows no dialog: nothing of the account may show.
        if key.locked {
            ui.inner.dialog_tops.borrow_mut().clear();
            return boxed(Column::new());
        }
        // Dialogs are not fixed: a fixed one portals to the scene root and
        // would outlive the replacement of this region.
        let mut column = Column::new().fill();
        // Only an open dialog follows the window's size (`Ui::overlay_key`). With none open,
        // the next one opens in the middle again.
        if key.window.is_some() {
            let serial = ui.inner.overlay_builds.get() + 1;
            ui.inner.overlay_builds.set(serial);
            let pin = ui.inner.regions.dialog_pin.begin((serial, false));
            column = column.child(crate::ui::AnyViewRef::new(pin, common::nothing()));
        } else {
            ui.inner.dialog_tops.borrow_mut().clear();
        }
        if key.add_open {
            column = column.child(add::add_dialog(&ui, t));
        }
        if key.dm_open {
            column = column.child(create::new_dm_dialog(&ui, t));
        }
        if key.switcher {
            column = column.child(switcher::dialog(&ui, t));
        }
        if let Some(room) = &key.room {
            column = column.child(create::new_room_dialog(&ui, t, room));
        }
        if key.passphrase.is_some() {
            column = column.child(passphrase::passphrase_dialog(&ui, t));
        }
        if let Some(device) = &key.sign_out {
            column = column.child(trust::sign_out_dialog(&ui, t, device));
        }
        if key.recover_open {
            column = column.child(trust::recover_dialog(&ui, t));
        }
        if key.recovery_key {
            column = column.child(trust::recovery_key_dialog(&ui, t));
        }
        if let Some(picker) = &key.ext_picker {
            column = column.child(extensions::picker_dialog(&ui, t, picker));
        }
        if let Some(confirm) = &key.ext_confirm {
            column = column.child(extensions::confirm_dialog(&ui, t, confirm));
        }
        if let Some(ask) = &key.layout_ask {
            column = column.child(settings::layout_dialog(&ui, t, ask));
        }
        if let Some(ask) = &key.delete_message {
            column = column.child(message::delete_dialog(&ui, t, ask));
        }
        if let Some(history) = &key.edit_history {
            column = column.child(edit_history::dialog(&ui, t, history));
        }
        if let Some(enlarged) = &key.enlarged {
            column = column.child(viewer::dialog(&ui, t, enlarged));
        }
        if let Some(forward) = &key.forward {
            column = column.child(forward::dialog(&ui, t, forward));
        }
        if let Some(paste) = &key.paste {
            column = column.child(paste::dialog(&ui, t, paste));
        }
        if let Some(location) = &key.location {
            column = column.child(location::dialog(&ui, t, location));
        }
        if let Some(keys) = &key.keys {
            column = column.child(key_export::dialog(&ui, t, keys));
        }
        if let Some(poll) = &key.poll {
            column = column.child(poll::dialog(&ui, t, poll));
        }
        if let Some(moderation) = &key.moderation {
            column = column.child(moderation::moderation_dialog(&ui, t, moderation));
        }
        if let Some(report) = &key.report {
            column = column.child(moderation::report_dialog(&ui, t, report));
        }
        if let Some(power) = &key.power {
            column = column.child(power_levels::dialog(&ui, t, power));
        }
        if let Some(knock) = &key.knock {
            column = column.child(knock::dialog(&ui, t, knock));
        }
        if let Some(leave) = &key.leave {
            column = column.child(leave::dialog(&ui, t, leave));
        }
        if let Some(invite) = &key.invite {
            column = column.child(invite::dialog(&ui, t, invite));
        }
        if let Some(settings) = &key.room_settings {
            column = column.child(room_settings::dialog(&ui, t, settings));
            if settings.panel.confirm_encryption {
                column = column.child(room_settings::encryption_dialog(&ui, t));
            }
        }
        if let Some(deactivate) = &key.deactivate {
            column = column.child(account::deactivate_dialog(&ui, t, deactivate));
        }
        if let Some(children) = &key.space_children {
            column = column.child(space_children::dialog(&ui, t, children));
        }
        if let Some(ignore) = &key.ignore {
            column = column.child(ignore::ignore_dialog(&ui, t, ignore));
        }
        if let Some(logs) = &key.logs {
            column = column.child(log_view::dialog(&ui, t, logs));
        }
        // Last, so it draws over the rest.
        if let Some(sources) = &key.screen_picker {
            column = column.child(video::screen_picker(&ui, t, sources));
        }
        boxed(column)
    }))
}
