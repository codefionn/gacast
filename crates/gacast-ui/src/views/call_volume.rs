//! How loud the user hears someone in a call: the menu of sliders a right click on a tile
//! opens, or the menu key on its button, and the mark under a tile that is not at the
//! default.
//!
//! Each sound has a setting of its own: the person (all they send) and their screen share.
//! A person's tile sets the person, a screen's tile the screen, which plays at its own volume
//! times the person's. Only this device plays them differently, and they are saved for the
//! account per Matrix user.

use gacast_core::{CallAudio, CallParticipant, Command, UserId, Volume};
use schnellui::widgets::{AnyView, ContextMenu, ContextMenuItem, Theme};
use schnellui_icons_md::{MdIcon, outlined};

use super::calls::who;
use super::common::{boxed, with_label};
use crate::theme::size;
use crate::ui::{PanelCall, TileId, Ui, is_own_device};

/// Names the tests click and read.
pub mod names {
    /// The row that mutes the sound for the user; its switch is on while it is muted.
    pub const MUTE: &str = "Mute for me";
    pub const RESET: &str = "Back to 100%";
    /// The mark under a tile the user muted.
    pub const MUTED: &str = "Muted for you";

    /// The menu of `name`, a person or their screen ("Alice's screen").
    #[must_use]
    pub fn menu(name: &str) -> String {
        format!("Volume of {name}")
    }

    /// The slider of `name`, a person or their screen: the words of its menu.
    #[must_use]
    pub fn slider(name: &str) -> String {
        menu(name)
    }

    /// The mark under a tile that plays at `percent`.
    #[must_use]
    pub fn marker(percent: u16) -> String {
        format!("You hear them at {percent}%")
    }
}

/// What a tile's menu sets: whose sound, which one, and the name the menu gives it.
struct Sound {
    user: UserId,
    audio: CallAudio,
    name: String,
}

/// The sound the tile `id` sets: the person on a person's tile, the screen on a screen's.
/// `None` for our own tile, which plays nothing here, and for a tile whose person left.
fn sound(ui: &Ui, call: &PanelCall, id: &TileId) -> Option<Sound> {
    let person = |user: &str, device: &str| -> Option<&CallParticipant> {
        call.participants
            .iter()
            .find(|p| p.user.as_str() == user && p.device == device)
            .filter(|p| !is_own_device(call.me.as_deref(), call.me_device.as_deref(), p))
    };
    match id {
        TileId::Own => None,
        TileId::Person { user, device } => {
            let p = person(user, device)?;
            Some(Sound {
                user: p.user.clone(),
                audio: CallAudio::Person,
                name: who(p),
            })
        }
        TileId::Screen { user, device } => {
            let p = person(user, device)?;
            Some(Sound {
                user: p.user.clone(),
                audio: CallAudio::Screen,
                name: ui.f("video.screen_tile", &[("who", &who(p))]),
            })
        }
    }
}

/// How loud the user hears `audio` of `user` in the end: its own volume times the person's,
/// muted when either is. For the mark under a tile.
pub(super) fn heard(call: &PanelCall, user: &UserId, audio: CallAudio) -> Volume {
    let own = call.volume(user, audio);
    if audio == CallAudio::Person {
        return own;
    }
    own.under(call.volume(user, CallAudio::Person))
}

/// The volume menu of the tile `id` with its accessible name, or `None` when the tile has no
/// sound the user can change: a heading with the level, a slider, the mute row and, once the
/// sound is changed, a row that puts it back.
pub(super) fn menu(ui: &Ui, call: &PanelCall, id: &TileId) -> Option<(String, ContextMenu)> {
    let Sound { user, audio, name } = sound(ui, call, id)?;
    let set = |volume: Volume| {
        let (ui, user) = (ui.clone(), user.clone());
        move || {
            ui.dispatch(Command::SetCallVolume {
                user: user.clone(),
                audio,
                volume,
            });
        }
    };
    let now = call.volume(&user, audio);
    let title = ui.f("call.volume.menu", &[("name", &name)]);
    // The level heads the menu: it says whose sound the slider under it sets and where it
    // stands. In whole words ("Volume of Bob: 100%"): the menu is as wide as its widest
    // words, and with "Bob: 100%" it was too narrow for a slider that sets a level finely.
    let heading = if now.muted {
        ui.f("call.volume.level_muted", &[("name", &name)])
    } else {
        ui.f(
            "call.volume.level",
            &[("name", &name), ("percent", &now.percent)],
        )
    };
    // Each move sets the level and leaves muting as it is: a muted sound stays muted until
    // its row unmutes it.
    let (slide_ui, slide_user) = (ui.clone(), user.clone());
    let end = |percent: u16| {
        ui.f(
            "call.level_percent",
            &[("percent", &ui.number(f32::from(percent)))],
        )
    };
    let slider = ContextMenuItem::slider(
        title.clone(),
        f32::from(now.percent),
        f32::from(Volume::MIN_PERCENT),
        f32::from(Volume::MAX_PERCENT),
    )
    .step(f32::from(Volume::STEP_PERCENT))
    .ends(end(Volume::MIN_PERCENT), end(Volume::MAX_PERCENT))
    .on_change(move |percent| {
        slide_ui.dispatch(Command::SetCallVolume {
            user: slide_user.clone(),
            audio,
            volume: Volume {
                percent: percent.round() as u16,
                ..now
            },
        });
    });
    // Back to 100% puts the sound back. On a person's tile it also clears a microphone level
    // saved before the tile had one slider: it still plays under the person's, and no
    // slider shows it any more.
    let mut changed = Vec::new();
    if !now.is_default() {
        changed.push(audio);
    }
    if audio == CallAudio::Person && !call.volume(&user, CallAudio::Microphone).is_default() {
        changed.push(CallAudio::Microphone);
    }
    let (reset_ui, reset_user) = (ui.clone(), user.clone());
    // The words of the app's controls on full rows, as the room list's menu has them. Mute is
    // one row with a switch at its end, on while the sound is muted: its words do not flip
    // between two commands, and a check mark read as one choice of several.
    // Under the button, a gap off it: over it the menu covered the very tile whose volume it
    // sets. Under it lie the call's controls, which a menu open for a moment may cover.
    let mut menu = ContextMenu::new()
        .spaced(true)
        // Wide enough for a slider of about 160 pixels: as wide as its words, it was a
        // hundred, and a step of 10% was a few pixels of travel.
        .min_width(crate::theme::volume_menu_w())
        .name(title.clone())
        .text_size(crate::theme::text::control())
        .row_height(crate::theme::menu_row())
        .item(ContextMenuItem::heading(heading))
        // The slider's ends under its track, as the settings' volume sliders have them: with
        // nothing at the ends, the range was a guess. The heading over the slider says the
        // level as it moves.
        .item(slider)
        .item(
            ContextMenuItem::new(ui.t("call.volume.mute"))
                .switch(now.muted)
                .on_select(set(now.with_muted(!now.muted))),
        );
    // Only a sound the user changed has a way back: a greyed row at 100% said nothing of why.
    if !changed.is_empty() {
        menu = menu.item(ContextMenuItem::separator()).item(
            ContextMenuItem::new(ui.t("call.volume.reset")).on_select(move || {
                for audio in &changed {
                    reset_ui.dispatch(Command::SetCallVolume {
                        user: reset_user.clone(),
                        audio: *audio,
                        volume: Volume::default(),
                    });
                }
            }),
        );
    }
    Some((title, menu))
}

/// The mark under a tile whose sound the user changed: a slashed speaker while muted, a
/// quieter or louder speaker while not at 100 %. `None` at the default. The words are its name.
pub(super) fn marker(ui: &Ui, t: &Theme, volume: Volume) -> Option<AnyView> {
    let (glyph, words) = if volume.muted {
        (
            MdIcon::outlined("volume_off", outlined::ICON_VOLUME_OFF),
            ui.t("call.volume.marker_muted"),
        )
    } else if volume.percent < Volume::DEFAULT_PERCENT {
        (
            MdIcon::outlined("volume_down", outlined::ICON_VOLUME_DOWN),
            ui.f("call.volume.marker", &[("percent", &volume.percent)]),
        )
    } else if volume.percent > Volume::DEFAULT_PERCENT {
        (
            MdIcon::outlined("volume_up", outlined::ICON_VOLUME_UP),
            ui.f("call.volume.marker", &[("percent", &volume.percent)]),
        )
    } else {
        return None;
    };
    // Muted ink, not red: the red mark is the person's own muted microphone, which the others
    // share. This one is the user's own choice.
    Some(boxed(with_label(
        glyph.size(size::glyph_nav()).color(t.text_muted),
        words,
    )))
}
