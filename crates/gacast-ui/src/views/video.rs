//! Video in the views: the grid of tiles above a call's timeline, the camera picker with its
//! preview, the camera view of the QR scanner and gacast's own screen picker.
//!
//! Every picture is a live image over a [`PictureSpot`]. The regions that hold one are keyed by
//! what decides which images exist, never by the pictures, so a new frame redraws the image and
//! nothing else.

use gacast_core::{CallParticipant, Command, ScreenSource, VideoSettings, space_initials};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, Justify, Pad, Panel, Row, Stack,
    Theme, View as _,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::calls::{avatar_disc, names as call_names, who};
use super::common::{
    Choice, boxed, error_line, muted, muted_wrapped, radio_list_keyed, titled, with_label,
};
use crate::pictures::{PictureKind, PictureSpot, live_image, live_image_rounded};
use crate::theme::{SHRINK, dialog_body, ring_inner, ringed, size, space, text};
use crate::ui::{PanelCall, RoomLayout, ScanKey, TileId, Ui, is_own_device};

/// Names the tests click and read.
pub mod names {
    pub const CAMERA_ON: &str = "Turn camera on";
    pub const CAMERA_OFF: &str = "Turn camera off";
    pub const SHARE: &str = "Share screen";
    pub const STOP_SHARE: &str = "Stop sharing";
    /// Our own camera tile, mirrored like a mirror.
    pub const OWN_CAMERA: &str = "Your camera";
    pub const SHARING_NOW: &str = "You are sharing your screen.";
    pub const PICKER_TITLE: &str = "Choose what to share";
    pub const PICKER_CANCEL: &str = "Cancel sharing";
    pub const PICKER_SHARE: &str = "Share";
    pub const PREVIEW: &str = "Camera preview";
    pub const SHOW_PREVIEW: &str = "Show preview";
    pub const HIDE_PREVIEW: &str = "Hide preview";
    /// The scanner's picture.
    pub const SCAN_VIEW: &str = "Camera view";
    pub const SCAN_THEIRS: &str = "Scan code on the other device";
    pub const STOP_SCAN: &str = "Stop scanning";

    /// A person's camera tile.
    #[must_use]
    pub fn camera_tile(who: &str) -> String {
        format!("{who}'s camera")
    }

    /// A person's screen tile.
    #[must_use]
    pub fn screen_tile(who: &str) -> String {
        format!("{who}'s screen")
    }

    /// The button over the tile `name` that makes it larger than the rest.
    #[must_use]
    pub fn focus(name: &str) -> String {
        format!("Show {name} larger")
    }

    /// The button over the larger tile `name` that gives it the size of the rest again.
    #[must_use]
    pub fn unfocus(name: &str) -> String {
        format!("Return {name} to normal size")
    }

    /// The card that chooses `source` in gacast's own picker.
    #[must_use]
    pub fn share_source(source: &str) -> String {
        format!("Choose {source}")
    }

    /// The button that picks `device` as the camera.
    #[must_use]
    pub fn camera(device: &str) -> String {
        format!("Camera {device}")
    }
}

/// Whether the call has a picture to show: someone on camera or sharing, our own camera on, or
/// us sharing a screen.
fn has_video(call: &PanelCall) -> bool {
    call.camera_on || call.sharing || call.participants.iter().any(|p| p.camera || p.screen)
}

/// The words under a tile: the name and the markers the participant row would show. The row is
/// as wide as the tile, and a name that is longer ends in an ellipsis, so a long name never
/// spreads the grid.
///
/// `heard` is how loud the user hears the tile's sound, for its mark; `None` for our own tile.
fn label(
    ui: &Ui,
    t: &Theme,
    name: &str,
    p: Option<&CallParticipant>,
    heard: Option<gacast_core::Volume>,
    width: f32,
    room: Room,
) -> AnyView {
    // As tall as the tallest marker, so a row with the muted badge sits where the others do.
    let mut row = Row::new()
        .width((width - room.reserve).max(space::none()))
        .height(label_line())
        .gap(space::s())
        .align(Align::Center)
        .child(
            Flex::new().shrink(SHRINK).child(
                schnellui::widgets::Text::new(name.to_owned())
                    .size(text::caption())
                    .ellipsis(),
            ),
        );
    // A narrow tile with a volume button may have no room for the speaking mark as well: the
    // button stays, since it is the only way to the person's volume, and the green ring round
    // the tile still says who speaks. The mark went first the other way round, and the
    // volume buttons of a narrow card were gone. It goes only when the name would keep less
    // than its least width beside it and the other marks: a short name under a thumbnail
    // lost the mark that says who speaks, with room to spare.
    // The name has the line's whole width before it is cut: a name the speaking mark would
    // cut loses the mark instead, and the green ring still says who speaks.
    let mark = size::glyph_nav() + space::s();
    let others = p.map_or(0, |p| usize::from(p.muted) + usize::from(!p.encrypted))
        + usize::from(heard.is_some_and(|v| !v.is_default()));
    let left = width - room.reserve - (others + 1) as f32 * mark;
    let crowded = left < crate::theme::tile_name_least()
        || crate::theme::caption_wide(name.chars().count()) > left;
    if let Some(p) = p {
        if p.speaking && !crowded {
            row = row.child(icon_marker(
                MdIcon::outlined("graphic_eq", outlined::ICON_GRAPHIC_EQ),
                &ui.t("call.speaking"),
                t.positive,
            ));
        } else if p.speaking {
            // Without its mark the ring alone shows it, so a screen reader still hears it.
            row = row.child(with_label(
                MdIcon::outlined("graphic_eq", outlined::ICON_GRAPHIC_EQ)
                    .size(space::none())
                    .color(t.positive),
                ui.t("call.speaking"),
            ));
        }
        if p.muted {
            row = row.child(muted_badge(t, &ui.t("call.muted")));
        }
    }
    if let Some(mark) = heard.and_then(|v| super::call_volume::marker(ui, t, v)) {
        row = row.child(mark);
    }
    if let Some(p) = p {
        // The card's title says the call is encrypted. A tile speaks up only when its device
        // is not.
        if !p.encrypted {
            let words = ui.t("call.not_encrypted");
            if width > size::thumb_w() + size::thumb_h() {
                // A tile with room says it in words beside the struck lock. The words are the
                // name, so the icon has none. Amber: a caution, nothing is lost.
                let color = crate::theme::caution(t);
                row = row
                    .child(
                        MdIcon::outlined("no_encryption", outlined::ICON_NO_ENCRYPTION)
                            .size(size::glyph_small())
                            .color(color),
                    )
                    .child(
                        schnellui::widgets::Text::new(words)
                            .size(text::caption())
                            .reactive_attr(Attribute::Color, move || color),
                    );
            } else {
                // A thumbnail has room for the mark alone. The words are its name, and the
                // card's title line says the call is not encrypted for everyone. A line of
                // its own under the name made this one tile taller than the others. The
                // struck lock, as the room's header has it: a bare triangle read as some
                // error, not as the encryption.
                row = row.child(icon_marker(
                    MdIcon::outlined("no_encryption", outlined::ICON_NO_ENCRYPTION),
                    &words,
                    crate::theme::caution(t),
                ));
            }
        }
    }
    boxed(row)
}

/// How many marks other than the speaking one stand beside the name under the tile `id`:
/// the muted microphone, a device that does not encrypt, and a volume the user changed.
fn tile_marks(call: &PanelCall, id: &TileId) -> usize {
    let (user, device, audio) = match id {
        TileId::Own => return 0,
        TileId::Person { user, device } => (user, device, gacast_core::CallAudio::Microphone),
        TileId::Screen { user, device } => (user, device, gacast_core::CallAudio::Screen),
    };
    let Some(p) = call
        .participants
        .iter()
        .find(|p| p.user.as_str() == user && p.device == *device)
    else {
        return 0;
    };
    let changed = !super::call_volume::heard(call, &p.user, audio).is_default();
    let person = matches!(id, TileId::Person { .. });
    usize::from(person && p.muted) + usize::from(person && !p.encrypted) + usize::from(changed)
}

/// What the line under a tile leaves room for.
#[derive(Clone, Copy)]
struct Room {
    /// Width at the line's end the tile's volume button takes.
    reserve: f32,
}

/// Height of the line under a tile.
fn label_line() -> f32 {
    size::glyph_nav() + space::xs()
}

/// Edge of the volume button at the end of the line under a tile: the small glyph with room
/// round it, 28 pixels. It reaches into the gap over the line, not into the picture. At 24,
/// the least target WCAG 2.2 asks for, the pointer missed it beside a 14 pixel glyph.
fn more_edge() -> f32 {
    size::glyph_small() + space::m()
}

/// A caption marker: the icon alone, with the words as its accessible name. Words next to
/// the icon took the width the name needs, so a long name ended in an ellipsis too early.
fn icon_marker(glyph: MdIcon, name: &str, color: schnellui::scene::Color) -> AnyView {
    boxed(with_label(
        // A step over the small glyph: alone, the shape is all that tells muted from speaking.
        glyph.size(size::glyph_nav()).color(color),
        name.to_owned(),
    ))
}

/// The mark of a muted microphone: the microphone with a slash, as the muted control of the
/// call bar shows it. The words are its name.
fn muted_badge(t: &Theme, name: &str) -> AnyView {
    icon_marker(
        MdIcon::outlined("mic_off", outlined::ICON_MIC_OFF),
        name,
        // Red: nobody in the call hears this person. The user's own muted control is grey,
        // since it is a choice and not a warning.
        t.attention,
    )
}

/// A picture in its tile's slot, with a green ring at its edge while `speaking`. The ring
/// takes the slot's outer pixels, so a speaking tile has the size and the edges of a quiet
/// one. `inner` makes the picture at the size it gets. Pictures draw over every box, so the
/// ring cannot lie on the picture: the picture gets smaller inside it. An accent ring read as
/// keyboard focus.
///
/// The ring is one ring width, the slot's own pad, with a gap as wide inside it, and the
/// picture's outer pixels make the gap: a ring twice as thick, flush on the picture, looked
/// like the keyboard's focus ring in green.
fn ring_around(
    t: &Theme,
    speaking: bool,
    width: f32,
    height: f32,
    inner: impl FnOnce(f32, f32) -> AnyView,
) -> AnyView {
    let edge = size::RING_WIDTH;
    let stack = Stack::new().size(ringed(width), ringed(height));
    let stack = if speaking {
        stack
            .child(
                Panel::new()
                    .width(ringed(width))
                    .height(ringed(height))
                    .no_outline()
                    .radius(size::TILE_RADIUS + edge)
                    .surface(t.positive),
            )
            // A gap of the card's colour between the ring and the picture: on a picture of
            // the same darkness the green alone did not show. The ring and the gap are one
            // ring width each, a thin line that stands apart from the picture.
            .child(
                Pad::all(edge).child(
                    Panel::new()
                        .width(width)
                        .height(height)
                        .no_outline()
                        .radius(size::TILE_RADIUS)
                        .surface(t.surface),
                ),
            )
            .child(
                Pad::all(edge)
                    .child(Pad::all(edge).child(inner(ring_inner(width), ring_inner(height)))),
            )
    } else {
        stack.child(Pad::all(edge).child(inner(width, height)))
    };
    boxed(stack)
}

/// The name line under a tile, on the left edge of its picture.
fn under_tile(caption: impl schnellui::widgets::View) -> AnyView {
    boxed(
        Pad::insets(schnellui::layout::EdgeInsets {
            left: size::RING_WIDTH,
            ..schnellui::layout::EdgeInsets::default()
        })
        .child(caption),
    )
}

/// The scanner's picture in a viewfinder: a thin ring of `ring` round it and, a gap away, a
/// bracket at each corner in the text's ink, so "the whole code is visible" has a frame to
/// fill. Pictures draw over every box, so the marks lie outside the picture, not on it.
fn viewfinder(
    t: &Theme,
    ring: schnellui::scene::Color,
    width: f32,
    height: f32,
    inner: impl schnellui::widgets::View,
) -> AnyView {
    let edge = crate::theme::SCAN_CORNER_WIDTH;
    let gap = crate::theme::scan_corner_gap();
    let (outer_w, outer_h) = (
        crate::theme::scan_framed(width),
        crate::theme::scan_framed(height),
    );
    let long = crate::theme::SCAN_CORNER;
    let ink = t.text;
    // One corner: a bar along the top or bottom edge and one along the side, in a box as
    // large as the whole frame that puts them where `across` and `down` say.
    let corner = |across: Align, down: Justify| {
        let bar = |w: f32, h: f32| {
            Panel::new()
                .width(w)
                .height(h)
                .padding(space::none())
                .no_outline()
                .radius(space::none())
                .surface(ink)
        };
        Stack::new()
            .size(outer_w, outer_h)
            .child(
                Column::new()
                    .size(outer_w, outer_h)
                    .align(across)
                    .justify(down)
                    .child(bar(long, edge)),
            )
            .child(
                Column::new()
                    .size(outer_w, outer_h)
                    .align(across)
                    .justify(down)
                    .child(bar(edge, long)),
            )
    };
    boxed(
        Stack::new()
            .size(outer_w, outer_h)
            .child(
                Pad::all(edge + gap - size::RING_WIDTH).child(
                    // Square like the scanner's picture inside it.
                    Panel::new()
                        .width(ringed(width))
                        .height(ringed(height))
                        .no_outline()
                        .radius(space::none())
                        .surface(ring),
                ),
            )
            .child(corner(Align::Start, Justify::Start))
            .child(corner(Align::End, Justify::Start))
            .child(corner(Align::Start, Justify::End))
            .child(corner(Align::End, Justify::End))
            .child(Pad::all(edge + gap).child(inner)),
    )
}

/// The tile of someone whose camera is off: their avatar on a quiet ground.
#[allow(clippy::too_many_arguments)]
fn avatar_tile(
    ui: &Ui,
    t: &Theme,
    name: &str,
    shown: &str,
    p: &CallParticipant,
    heard: Option<gacast_core::Volume>,
    (width, height): (f32, f32),
    room: Room,
) -> AnyView {
    // The quiet ground is hardly a step off the card, in light and in dark (1.2:1): a
    // hairline gives the tile its edge, as a speaking tile has its ring.
    // A speaking tile has the green ring instead: a hairline inside it doubled the edge.
    let ground = Panel::new()
        .radius(size::TILE_RADIUS)
        .surface(t.surface_muted);
    // The edge is the muted text thinned over the ground, as the round call controls have it,
    // at 3 to 1: the separator's hairline was 1.2 to 1 and the tile a pale blur on the card.
    let ground = if p.speaking {
        ground.no_outline()
    } else {
        ground.outline(crate::theme::tint_edge(t.text_muted, t.surface_muted))
    };
    // The ring follows the tile: small on a thumbnail next to a shared screen, large on the
    // tiles of a wide window.
    let ring = if width < crate::theme::thumb_tile_below() {
        size::ring()
    } else if width < size::screen_w() {
        size::tile_ring()
    } else {
        size::tile_ring_max()
    };
    // A tile of a narrow card can be lower than the disc: the disc keeps a small gap inside.
    let ring = ring
        .min(height - space::xs() - space::xs())
        .max(space::none());
    let face = Column::new()
        .size(width, height)
        .align(Align::Center)
        .justify(Justify::Center)
        .child(avatar_disc(
            t,
            &space_initials(name),
            p.user.as_str(),
            p.speaking,
            ring,
        ));
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Start)
            .child(ring_around(t, p.speaking, width, height, |w, h| {
                boxed(
                    Stack::new()
                        .size(w, h)
                        .child(ground.width(w).height(h))
                        .child(face.size(w, h)),
                )
            }))
            .child(under_tile(label(ui, t, shown, Some(p), heard, width, room))),
    )
}

/// Our own name under our tile, with "(you)" after it, so the own tile is found at a glance.
fn own_name(ui: &Ui, name: &str) -> String {
    ui.f("video.own_name", &[("name", &name)])
}

/// One live picture with its name under it.
#[allow(clippy::too_many_arguments)]
fn picture_tile(
    ui: &Ui,
    t: &Theme,
    spot: PictureSpot,
    mirrored: bool,
    alt: String,
    caption: AnyView,
    speaking: bool,
    (width, height): (f32, f32),
    letterbox: bool,
) -> AnyView {
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Start)
            .child(ring_around(t, speaking, width, height, |w, h| {
                boxed(live_image_rounded(
                    ui,
                    spot,
                    mirrored,
                    alt,
                    w,
                    h,
                    letterbox,
                    size::TILE_RADIUS,
                ))
            }))
            .child(under_tile(caption)),
    )
}

/// The tiles of a call: the large ones, the others, and the sizes the window gives them.
struct Arrangement {
    large: Vec<TileId>,
    small: Vec<TileId>,
    sizes: crate::stage::Stage,
}

/// How many small tiles `call` has and whether one block is large: what its sizes follow.
pub(crate) fn tile_counts(call: &PanelCall) -> (usize, bool) {
    let (large, _, count) = pick(call);
    (count, !large.is_empty())
}

/// Which tiles of `call` are large and which small, and their sizes.
fn arrange(call: &PanelCall) -> Arrangement {
    let (large, small, count) = pick(call);
    let shared = !large.is_empty();
    let theater = matches!(call.layout, RoomLayout::Theater { .. });
    let sizes = match call.stage {
        Some(stage) if theater => crate::stage::theater(stage, count, shared),
        Some(stage) => crate::stage::layout(stage, count, shared),
        None => crate::stage::stacked(call.stacked, count, shared),
    };
    Arrangement {
        large,
        small,
        sizes,
    }
}

/// The large tiles of `call`, the small ones and how many the sizes count.
fn pick(call: &PanelCall) -> (Vec<TileId>, Vec<TileId>, usize) {
    // Ours is one device of ours. Another device of the same user is a participant like any
    // other. While our device is not known, the user decides.
    let mine =
        |p: &CallParticipant| is_own_device(call.me.as_deref(), call.me_device.as_deref(), p);
    let own = call.participants.iter().find(|p| mine(p));
    let screens: Vec<TileId> = call
        .participants
        .iter()
        .filter(|p| p.screen && !mine(p))
        .map(|p| TileId::Screen {
            user: p.user.as_str().to_owned(),
            device: p.device.clone(),
        })
        .collect();
    let mut people: Vec<TileId> = Vec::new();
    if call.camera_on || own.is_some() {
        people.push(TileId::Own);
    }
    people.extend(
        call.participants
            .iter()
            .filter(|p| !mine(p))
            .map(|p| TileId::Person {
                user: p.user.as_str().to_owned(),
                device: p.device.clone(),
            }),
    );
    // While someone shares a screen, or a tile was clicked, one block is large and the
    // people are thumbnails, so the large one and the people fit above the timeline. Beside
    // the chat, and in theater mode, the sizes follow the window.
    let focus = call.focus.clone();
    match &focus {
        Some(focus) => {
            let small: Vec<TileId> = screens
                .into_iter()
                .chain(people)
                .filter(|tile| tile != focus)
                .collect();
            let count = small.len();
            (vec![focus.clone()], small, count)
        }
        None => (screens, people, call.participants.len()),
    }
}

/// Whether the call stacked over the chat is too crowded for its card's share of the height:
/// a large tile does not fit beside or over the people, so all of them are small. The card
/// starts folded then, as in a window too low for a row of thumbnails.
pub(super) fn crowded(call: &PanelCall) -> bool {
    if call.layout != RoomLayout::Stacked {
        return false;
    }
    // A large tile that is one more tile of the grid folds the card only when that grid is
    // too high for the card's share: a grid of two rows of readable tiles shows the call,
    // where a folded card in a narrow window showed nobody's face.
    let Arrangement {
        large,
        small,
        sizes,
    } = arrange(call);
    sizes.together && crate::stage::overflows(call.stacked, &sizes, large.len() + small.len())
}

/// The video grid of the open call: screen shares first and large, then one tile per device,
/// ours first: the mirrored picture while our camera is on, our avatar while it is off.
/// Without any picture it is a grid of avatars. A tile the user clicked is the one large tile,
/// and every other one, screens too, is a thumbnail under or beside it. A click on any tile
/// makes it the large one; a click on the large one gives every tile its own size again.
/// `None` when there is nobody and nothing to show.
pub(super) fn grid(ui: &Ui, t: &Theme, call: &PanelCall) -> Option<AnyView> {
    if call.participants.is_empty() && !has_video(call) {
        return None;
    }
    let Arrangement {
        mut large,
        mut small,
        sizes,
    } = arrange(call);
    // A box too small for a large tile has it as the first tile of the grid.
    if sizes.together {
        large.append(&mut small);
        small = large;
        large = Vec::new();
    }
    let shared = !large.is_empty();
    if shared && sizes.chips {
        return Some(chips_block(ui, t, call, &large, &small, sizes));
    }
    let theater = matches!(call.layout, RoomLayout::Theater { .. });
    let (tile, per_row) = (sizes.tile, sizes.per_row);
    // Stacked over the chat, and in theater mode, the people stand beside a large tile, not
    // under it: the sizes say where they go.
    let beside = shared && sizes.beside;
    // Every block of tiles starts on the line of the card's title: centered, a screen and
    // the row of people under or beside it each had a left edge of their own.
    let mut column = Column::new().gap(space::m()).align(Align::Start);
    for id in &large {
        if let Some(view) = tile_view(ui, t, call, id, sizes.screen) {
            column = column.child(view);
        }
    }
    if call.sharing {
        column = column.child(muted(t, ui.t("video.sharing_now")));
    }
    let tiles: Vec<AnyView> = small
        .iter()
        .filter_map(|id| tile_view(ui, t, call, id, tile))
        .collect();
    // In theater mode the tiles are one block in the middle of the card, and a row that is
    // not full stands in the middle of its block: at the left it left a blank column. Beside
    // a large tile the people are a grid that starts at its left edge, so a last tile alone
    // stands under the first column and not in the middle of a hole.
    // Beside a large tile the rows of people spread over its height, so the names under the
    // last row stand on the line of the large tile's name: rows packed at the top ended
    // short of it, and the two lines of names were staggered.
    let rows = small.len().div_ceil(per_row.max(1));
    // Stacked over the chat the sizes already make the rows as high as the screen, so they
    // are packed: spread, a person's tile short of that left a hole between the rows.
    let row_gap = if theater && beside && large.len() == 1 && !call.sharing && rows > 1 {
        let line = |height: f32| ringed(height) + space::xs() + label_line();
        let spare = line(sizes.screen.1) - rows as f32 * line(tile.1);
        (spare / (rows - 1) as f32).max(space::m())
    } else {
        space::m()
    };
    // Under a screen as wide as the card beside the chat, a row of people that ends short of
    // the screen's right edge stands under its middle: at the left it left a blank strip at
    // the card's right end.
    let wide = call.layout == RoomLayout::Beside && shared;
    // Beside the chat without a large tile, a last row that is not full stands in the middle
    // of the grid, as in theater mode: under the first column it left a hole at the right.
    let grid_wide = call.layout == RoomLayout::Beside && !shared;
    // Beside a large tile in theater mode a last row that is not full stands in the middle of
    // the people's block too: under the first column it left an empty cell beside it.
    let mut people = Column::new()
        .gap(row_gap)
        .align(if theater || wide || grid_wide {
            Align::Center
        } else {
            Align::Start
        });
    if wide {
        people = people.width(ringed(sizes.screen.0));
    } else if grid_wide {
        people = people.width(crate::theme::tiles_row(
            per_row.clamp(1, small.len().max(1)),
            tile.0,
        ));
    }
    let mut tiles = tiles.into_iter().peekable();
    while tiles.peek().is_some() {
        let mut row = Row::new().gap(space::s()).align(Align::Start);
        for tile in tiles.by_ref().take(per_row) {
            row = row.child(tile);
        }
        people = people.child(row);
    }
    let block: AnyView = if beside {
        // In theater mode the people stand level with the large tile's middle: at its top a
        // short column of them left a band of 100 px and more empty under it, beside the
        // stage. Stacked over the chat they end level with its foot, so their names stand on
        // the line of the large tile's name: at its top they left a band under them and two
        // lines of names.
        boxed(
            Row::new()
                .gap(space::l())
                .align(if theater { Align::Center } else { Align::End })
                .justify(Justify::Start)
                .child(column)
                .child(people),
        )
    } else {
        boxed(column.child(people))
    };
    // Over the chat too the tiles are one block in the middle of the card: at its left, a
    // block whose tiles are as high as the card's share allows left a band of the card empty
    // at its right. Beside the chat as well, where a screen the height keeps narrower than
    // the card stands over a row as wide as it.
    Some(boxed(
        Row::new()
            .justify(Justify::Center)
            .align(Align::Start)
            .child(block),
    ))
}

/// The large tile with the people as name chips beside it in one column, or under it in rows,
/// as `sizes` says: a card too small for their tiles. Tiles 64 px wide showed no face and
/// kept the screen small. A chip says who it is, whether they speak and whether they are
/// muted, and a click makes them the large tile, as a tile's click does.
fn chips_block(
    ui: &Ui,
    t: &Theme,
    call: &PanelCall,
    large: &[TileId],
    small: &[TileId],
    sizes: crate::stage::Stage,
) -> AnyView {
    let mut column = Column::new().gap(space::m()).align(Align::Start);
    for id in large {
        if let Some(view) = tile_view(ui, t, call, id, sizes.screen) {
            column = column.child(view);
        }
    }
    if call.sharing {
        column = column.child(muted(t, ui.t("video.sharing_now")));
    }
    let mut people = Column::new().gap(space::s()).align(Align::Start);
    let mut chips = small
        .iter()
        .filter_map(|id| chip_view(ui, t, call, id, sizes.tile.0))
        .peekable();
    while chips.peek().is_some() {
        let mut row = Row::new().gap(space::s()).align(Align::Center);
        for chip in chips.by_ref().take(sizes.per_row.max(1)) {
            row = row.child(chip);
        }
        people = people.child(row);
    }
    // Beside the large tile the column of chips stands level with its middle; under it the
    // rows start on its left edge, as every block of the card does.
    let block: AnyView = if sizes.beside {
        boxed(
            Row::new()
                .gap(space::l())
                .align(Align::Center)
                .child(column)
                .child(people),
        )
    } else {
        boxed(column.child(people))
    };
    boxed(
        Row::new()
            .justify(Justify::Center)
            .align(Align::Start)
            .child(block),
    )
}

/// The name chip of `id`, `width` wide: a small avatar, or the screen's glyph, the name,
/// the waveform while they speak and the struck microphone while they are muted. A click
/// makes it the large tile; a right click opens its volume menu, as on a tile. `None` when
/// it is gone from the call.
fn chip_view(ui: &Ui, t: &Theme, call: &PanelCall, id: &TileId, width: f32) -> Option<AnyView> {
    let mine =
        |p: &CallParticipant| is_own_device(call.me.as_deref(), call.me_device.as_deref(), p);
    let find = |user: &str, device: &str| {
        call.participants
            .iter()
            .find(|p| p.user.as_str() == user && p.device == device)
    };
    let (shown, person, glyph) = match id {
        TileId::Own => {
            let p = call.participants.iter().find(|p| mine(p));
            (
                p.map_or_else(|| ui.t("video.own_camera"), |p| own_name(ui, &who(p))),
                p,
                MdIcon::outlined("videocam", outlined::ICON_VIDEOCAM),
            )
        }
        TileId::Person { user, device } => {
            let p = find(user, device)?;
            (
                who(p),
                Some(p),
                MdIcon::outlined("videocam", outlined::ICON_VIDEOCAM),
            )
        }
        TileId::Screen { user, device } => {
            let p = find(user, device)?;
            (
                ui.f("video.screen_tile", &[("who", &who(p))]),
                None,
                MdIcon::outlined("screen_share", outlined::ICON_SCREEN_SHARE),
            )
        }
    };
    let edge = crate::theme::chip_avatar();
    let high = crate::theme::chip_h();
    let lead: AnyView = match person {
        Some(p) => avatar_disc(
            t,
            &space_initials(&who(p)),
            p.user.as_str(),
            p.speaking,
            edge,
        ),
        None => boxed(glyph.size(size::glyph_small()).color(t.text_muted)),
    };
    let mut row = Row::new()
        .width(width)
        .height(high)
        .gap(space::xs())
        .align(Align::Center)
        .child(Column::new().width(space::none()))
        .child(lead)
        .child(
            Flex::new()
                .grow(crate::theme::GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .child(
                    schnellui::widgets::Text::new(shown)
                        .size(text::caption())
                        .ellipsis(),
                ),
        );
    if let Some(p) = person {
        if p.speaking {
            row = row.child(icon_marker(
                MdIcon::outlined("graphic_eq", outlined::ICON_GRAPHIC_EQ),
                &ui.t("call.speaking"),
                t.positive,
            ));
        }
        if p.muted {
            row = row.child(muted_badge(t, &ui.t("call.muted")));
        }
    }
    row = row.child(Column::new().width(space::none()));
    let face = Panel::new()
        .padding(space::none())
        .width(width)
        .height(high)
        .radius(size::ROUND)
        .surface(t.surface_muted)
        .outline(crate::theme::tint_edge(t.text_muted, t.surface_muted));
    let name = tile_name(ui, call, id);
    let words = ui.f("video.focus", &[("name", &name)]);
    let (click_ui, clicked) = (ui.clone(), id.clone());
    let button = crate::views::common::button(words.clone())
        .icon_only()
        .tooltip(words)
        .appearance(ButtonAppearance::Ghost)
        .width(width)
        .height(high)
        .on_click(move || click_ui.focus_tile(clicked.clone()));
    let chip =
        Stack::new()
            .size(width, high)
            .child(face)
            .child(row)
            .child(crate::ui::AnyViewRef::new(
                ui.kept_ref(&id.kept_key()),
                boxed(schnellui::widgets::ThemeProvider::new(
                    tile_theme(t),
                    button,
                )),
            ));
    Some(match super::call_volume::menu(ui, call, id) {
        Some((title, menu)) => boxed(crate::ui::AnyViewRef::new(
            ui.kept_ref(&format!("{}/volume", id.kept_key())),
            schnellui::widgets::DragSource::new(title)
                .child(chip)
                .context_menu(menu),
        )),
        None => boxed(chip),
    })
}

/// A shape of the hovered tile's marks as an icon: the wash, a square stretched to the
/// picture, or the disc behind the enlarge glyph.
#[derive(Clone, Copy)]
struct TileMark(bool);

impl schnellui::icons::IconSource for TileMark {
    fn id(&self) -> schnellui::icons::IconId {
        schnellui::icons::IconId::new("gacast", "tile_mark", if self.0 { "wash" } else { "dot" })
    }

    fn svg(&self) -> &'static str {
        if self.0 {
            crate::theme::TILE_WASH_SVG
        } else {
            crate::theme::TILE_DOT_SVG
        }
    }
}

/// The marks of a tile under the pointer, over its picture `width` by `high`: a thin dark
/// wash over the picture and, in its top right corner, the enlarge glyph on a dark disc (the
/// shrink glyph on the large tile the user clicked). They have a color only while `hot`.
/// The outline alone round a hovered tile was hardly seen.
fn hover_marks(
    hot: schnellui::signal::Signal<bool>,
    focused: bool,
    width: f32,
    high: f32,
) -> AnyView {
    use crate::theme::shown_if;
    use schnellui::scene::Color;
    let wash = crate::theme::tile_hover_wash();
    let (dot, ink) = crate::theme::tile_corner_mark();
    let shown = move |color: Color| move || shown_if(hot.get(), color);
    let edge = crate::theme::tile_corner_dot();
    let glyph = if focused {
        MdIcon::outlined("close_fullscreen", outlined::ICON_CLOSE_FULLSCREEN)
    } else {
        MdIcon::outlined("open_in_full", outlined::ICON_OPEN_IN_FULL)
    };
    let corner = Stack::new()
        .size(edge, edge)
        .child(
            schnellui::icons::Icon::new(TileMark(false))
                .size(edge)
                .color(shown_if(false, wash))
                .reactive_attr(Attribute::Color, shown(dot)),
        )
        .child(
            Row::new()
                .size(edge, edge)
                .justify(Justify::Center)
                .align(Align::Center)
                .child(
                    glyph
                        .size(size::glyph_small())
                        .color(shown_if(false, wash))
                        .reactive_attr(Attribute::Color, shown(ink)),
                ),
        );
    boxed(
        Stack::new()
            .size(width, high)
            .child(
                schnellui::icons::Icon::new(TileMark(true))
                    .size_xy(width, high)
                    .color(shown_if(false, wash))
                    .reactive_attr(Attribute::Color, shown(wash)),
            )
            .child(
                Column::new()
                    .size(width, high)
                    .align(Align::End)
                    .justify(Justify::Start)
                    .child(Pad::all(space::s()).child(corner)),
            ),
    )
}

/// What a tile of the call shows: its picture with the picture's name, or `None` while it
/// shows an avatar.
struct Shown {
    spot: PictureSpot,
    mirrored: bool,
    alt: String,
    /// A screen keeps its own shape inside the tile; a camera fills it.
    letterbox: bool,
}

/// The picture of `id` in `call`, if it shows one.
fn picture_of(ui: &Ui, call: &PanelCall, id: &TileId) -> Option<Shown> {
    let person = |user: &str, device: &str| {
        call.participants
            .iter()
            .find(|p| p.user.as_str() == user && p.device == device)
    };
    match id {
        TileId::Own => call.camera_on.then(|| Shown {
            spot: PictureSpot::Own(PictureKind::Camera),
            mirrored: true,
            alt: ui.t("video.own_camera"),
            letterbox: false,
        }),
        TileId::Person { user, device } => {
            let p = person(user, device).filter(|p| p.camera)?;
            Some(Shown {
                spot: PictureSpot::Participant {
                    user: user.clone(),
                    device: device.clone(),
                    kind: PictureKind::Camera,
                },
                mirrored: false,
                alt: ui.f("video.camera_tile", &[("who", &who(p))]),
                letterbox: false,
            })
        }
        TileId::Screen { user, device } => {
            let p = person(user, device)?;
            Some(Shown {
                spot: PictureSpot::Participant {
                    user: user.clone(),
                    device: device.clone(),
                    kind: PictureKind::Screen,
                },
                mirrored: false,
                alt: ui.f("video.screen_tile", &[("who", &who(p))]),
                letterbox: true,
            })
        }
    }
}

/// The tile that fills the window when nothing is focused: the first with a picture, a shared
/// screen before a camera, and someone else's before our own.
pub(super) fn first_picture(ui: &Ui, call: &PanelCall) -> Option<TileId> {
    let (large, small, _) = pick(call);
    let with_picture: Vec<TileId> = large
        .into_iter()
        .chain(small)
        .filter(|id| has_picture(ui, call, id))
        .collect();
    with_picture
        .iter()
        .find(|id| !matches!(id, TileId::Own))
        .or(with_picture.first())
        .cloned()
}

/// Whether the tile `id` shows a picture, not an avatar.
pub(super) fn has_picture(ui: &Ui, call: &PanelCall, id: &TileId) -> bool {
    picture_of(ui, call, id).is_some()
}

/// The name of the tile `id`: its picture's name, else the person's. Our own tile is our
/// name with "(you)", camera or not.
pub(super) fn tile_name(ui: &Ui, call: &PanelCall, id: &TileId) -> String {
    if !matches!(id, TileId::Own)
        && let Some(picture) = picture_of(ui, call, id)
    {
        return picture.alt;
    }
    let mine =
        |p: &CallParticipant| is_own_device(call.me.as_deref(), call.me_device.as_deref(), p);
    match id {
        TileId::Own => call
            .participants
            .iter()
            .find(|p| mine(p))
            .map_or_else(|| ui.t("video.own_camera"), |p| own_name(ui, &who(p))),
        TileId::Person { user, device } | TileId::Screen { user, device } => call
            .participants
            .iter()
            .find(|p| p.user.as_str() == user && p.device == *device)
            .map(who)
            .unwrap_or_default(),
    }
}

/// The tile of `id` at `size`, with a button over it that makes it the large one, or gives
/// every tile its own size again while it is. `None` when the tile is gone from the call.
fn tile_view(
    ui: &Ui,
    t: &Theme,
    call: &PanelCall,
    id: &TileId,
    size: (f32, f32),
) -> Option<AnyView> {
    let mine =
        |p: &CallParticipant| is_own_device(call.me.as_deref(), call.me_device.as_deref(), p);
    let own = call.participants.iter().find(|p| mine(p));
    // Someone else's tile has a volume button at the end of its line, and the name gives it
    // room.
    // A tile keeps the button, the way to the person's volume the pointer finds, while its
    // name keeps room beside it and the marks: the speaking mark goes first (see `label`).
    // A tile too narrow for both keeps its line for the name: its menu still opens with a
    // right click or the menu key.
    let marks = tile_marks(call, id) as f32 * (size::glyph_nav() + space::s());
    let volume = super::call_volume::menu(ui, call, id).filter(|_| {
        size.0 >= size::thumb_h()
            && size.0 - more_edge() - space::xs() - marks >= crate::theme::tile_name_least()
    });
    let room = Room {
        reserve: if volume.is_some() {
            more_edge() + space::xs()
        } else {
            space::none()
        },
    };
    let face = match (id, picture_of(ui, call, id)) {
        (TileId::Screen { user, device }, Some(picture)) => {
            let name = picture.alt.clone();
            let heard = call
                .participants
                .iter()
                .find(|p| p.user.as_str() == user && p.device == *device)
                .map(|p| super::call_volume::heard(call, &p.user, gacast_core::CallAudio::Screen));
            picture_tile(
                ui,
                t,
                picture.spot,
                picture.mirrored,
                picture.alt,
                label(ui, t, &name, None, heard, size.0, room),
                false,
                size,
                picture.letterbox,
            )
        }
        (TileId::Own, Some(picture)) => picture_tile(
            ui,
            t,
            picture.spot,
            picture.mirrored,
            picture.alt,
            // Under the own name, as the own tile without a camera is: the picture's
            // accessible name still says whose camera it is.
            label(
                ui,
                t,
                &own.map_or_else(|| ui.t("video.own_camera"), |p| own_name(ui, &who(p))),
                own,
                None,
                size.0,
                room,
            ),
            own.is_some_and(|p| p.speaking),
            size,
            picture.letterbox,
        ),
        (TileId::Own, None) => {
            let p = own?;
            let name = who(p);
            avatar_tile(ui, t, &name, &own_name(ui, &name), p, None, size, room)
        }
        (TileId::Person { user, device }, picture) => {
            let p = call
                .participants
                .iter()
                .find(|p| p.user.as_str() == user && p.device == *device)?;
            let name = who(p);
            let heard = Some(super::call_volume::heard(
                call,
                &p.user,
                gacast_core::CallAudio::Microphone,
            ));
            match picture {
                Some(picture) => picture_tile(
                    ui,
                    t,
                    picture.spot,
                    picture.mirrored,
                    picture.alt,
                    label(ui, t, &name, Some(p), heard, size.0, room),
                    p.speaking,
                    size,
                    picture.letterbox,
                ),
                None => avatar_tile(ui, t, &name, &name, p, heard, size, room),
            }
        }
        (TileId::Screen { .. }, None) => return None,
    };
    let focused = call.focus.as_ref() == Some(id);
    let name = tile_name(ui, call, id);
    let words = if focused {
        ui.f("video.unfocus", &[("name", &name)])
    } else {
        ui.f("video.focus", &[("name", &name)])
    };
    // The picture and the line under it, as the tile has them.
    let (width, height) = (ringed(size.0), ringed(size.1) + space::xs() + label_line());
    let (click_ui, clicked) = (ui.clone(), id.clone());
    // A tile too narrow for "Not encrypted" beside the name shows the struck lock alone: its
    // tooltip says it in words.
    let unencrypted = size.0 <= size::thumb_w() + size::thumb_h()
        && match id {
            TileId::Person { user, device } => call
                .participants
                .iter()
                .any(|p| p.user.as_str() == user && p.device == *device && !p.encrypted),
            TileId::Own => own.is_some_and(|p| !p.encrypted),
            TileId::Screen { .. } => false,
        };
    let tip = if unencrypted {
        ui.f("video.tip_unencrypted", &[("action", &words)])
    } else {
        words.clone()
    };
    // The tooltip says what a click does, with the whole name: under a narrow tile a long
    // name ends in an ellipsis. The button takes the name line too, so the pointer on a
    // cut name shows it whole.
    // A speaking tile's button stands inside the green ring, so its outline under the pointer
    // lies in the gap and the ring keeps its green.
    let speaking = tile_speaking(call, id);
    let inset = if speaking {
        size::RING_WIDTH
    } else {
        space::none()
    };
    let button = crate::views::common::button(words.clone())
        .icon_only()
        .tooltip(tip)
        // Inside the tile, over the picture's foot: under the tile it covered the tile
        // below and the neighbours' names. The name line stays clear of it.
        .tooltip_side(schnellui::widgets::TooltipSide::Inside)
        .tooltip_gap(space::xs() + label_line())
        .appearance(ButtonAppearance::Ghost)
        .width(width - inset - inset)
        .height(height - inset)
        .on_click(move || click_ui.focus_tile(clicked.clone()));
    // The button has the tile's corners, so the wash under the pointer and the keyboard's
    // ring follow them. A stack stretches what lies in it: the column lets the button keep
    // the picture's height, so the tooltip is measured from the picture's foot.
    let hot = schnellui::signal::create_signal(false);
    let mut tile = Stack::new()
        .size(width, height)
        .child(face)
        // Inside the ring, so a speaker's green ring keeps its color.
        .child(Pad::all(size::RING_WIDTH).child(hover_marks(hot, focused, size.0, size.1)))
        .child(
            Column::new()
                .size(width, height)
                .align(Align::Start)
                .justify(Justify::Start)
                .child(
                    Pad::insets(schnellui::layout::EdgeInsets {
                        left: inset,
                        top: inset,
                        ..schnellui::layout::EdgeInsets::default()
                    })
                    .child(crate::ui::AnyViewRef::new(
                        ui.kept_ref(&id.kept_key()),
                        boxed(schnellui::widgets::ThemeProvider::new(
                            tile_theme(t),
                            // Under the pointer the tile darkens and shows the enlarge glyph
                            // in its corner. The area is the button: a control with a
                            // tooltip is lifted into a layer of its own, and an area round
                            // the whole tile counted the pointer on it as covered.
                            schnellui::widgets::HoverWithin::new(button)
                                .on_change(move |inside| hot.set(inside)),
                        )),
                    )),
                ),
        );
    if let Some((title, menu)) = volume {
        // Over the tile's own button, at the end of the name's line: a container is
        // transparent to the pointer, so the rest of the tile still takes its click.
        tile = tile.child(
            Column::new()
                .size(width, height)
                .align(Align::End)
                .justify(Justify::End)
                .child(
                    Pad::insets(schnellui::layout::EdgeInsets {
                        right: size::RING_WIDTH,
                        ..schnellui::layout::EdgeInsets::default()
                    })
                    .child(volume_button(ui, t, id, title, menu)),
                ),
        );
    }
    // Someone else's tile has a volume menu: a right click anywhere on it opens it, and the
    // menu key or Shift+F10 on its button, which sits inside. Its kept reference lets the
    // open menu follow the tile when a slider's move rebuilds the call.
    Some(match super::call_volume::menu(ui, call, id) {
        Some((title, menu)) => boxed(crate::ui::AnyViewRef::new(
            ui.kept_ref(&format!("{}/volume", id.kept_key())),
            schnellui::widgets::DragSource::new(title)
                .child(tile)
                .context_menu(menu),
        )),
        None => boxed(tile),
    })
}

/// Whether the person or our own device behind tile `id` speaks, so its tile wears the ring.
fn tile_speaking(call: &PanelCall, id: &TileId) -> bool {
    match id {
        TileId::Own => call
            .participants
            .iter()
            .any(|p| is_own_device(call.me.as_deref(), call.me_device.as_deref(), p) && p.speaking),
        TileId::Person { user, device } => call
            .participants
            .iter()
            .any(|p| p.user.as_str() == user && p.device == *device && p.speaking),
        TileId::Screen { .. } => false,
    }
}

/// The theme of the button over a tile: under the pointer and while pressed one thin outline
/// in the text's ink round the tile, and nothing else. A white wash lay on the ring alone,
/// since a picture draws over every box, and turned a speaker's green pale. The keyboard's
/// ring is the toolkit's own.
fn tile_theme(t: &Theme) -> Theme {
    let lift = schnellui::widgets::InteractionStyle {
        background: None,
        foreground: None,
        border: Some(t.text),
    };
    let mut theme = *t;
    theme.interactions.hover = lift;
    theme.interactions.active = lift;
    if let Some(button) = theme.component_interactions.button.as_mut() {
        button.hover = lift;
        button.active = lift;
    }
    theme
}

/// The button at the end of the line under someone else's tile that opens the volume
/// `menu`: the pointer and the keyboard both find it, where the right click alone was found by
/// nobody who did not know of it.
fn volume_button(
    ui: &Ui,
    t: &Theme,
    id: &TileId,
    title: String,
    menu: schnellui::widgets::ContextMenu,
) -> AnyView {
    let edge = more_edge();
    boxed(
        Stack::new()
            .size(edge, edge)
            .child(
                Row::new()
                    .size(edge, edge)
                    .justify(Justify::Center)
                    .align(Align::Center)
                    .child(
                        MdIcon::outlined("volume_up", outlined::ICON_VOLUME_UP)
                            .size(size::glyph_small())
                            .color(t.text),
                    ),
            )
            .child(crate::ui::AnyViewRef::new(
                ui.kept_ref(&format!("{}/volume-button", id.kept_key())),
                // In the card's own theme: the menu it opens takes the button's, and a round
                // one made a round menu.
                crate::views::common::button(title.clone())
                    .icon_only()
                    .tooltip(title)
                    .appearance(ButtonAppearance::Ghost)
                    .width(edge)
                    .height(edge)
                    .menu(menu),
            )),
    )
}

/// The focused tile's picture filling the box the call has, with its way back above it.
/// `None` when the tile shows no picture.
pub(super) fn full_picture(ui: &Ui, call: &PanelCall) -> Option<(String, AnyView)> {
    let id = call.focus.as_ref()?;
    let picture = picture_of(ui, call, id)?;
    let (width, height) = call.stage?;
    let alt = picture.alt.clone();
    // Whatever its shape, the whole picture shows: a camera of another shape than the window
    // gets bars, as a screen does.
    let image = live_image(
        ui,
        picture.spot,
        picture.mirrored,
        picture.alt,
        width as f32,
        height as f32,
        true,
    );
    Some((alt, boxed(image)))
}

/// The cameras of the QR scanner as a radio list, the chosen one checked and marked "in use".
pub(super) fn camera_picker(ui: &Ui, t: &Theme, video: &VideoSettings) -> AnyView {
    if video.cameras.is_empty() {
        return muted(t, ui.t("video.none"));
    }
    // Named in a caption, as every radio group of a form is, so the list does not read as
    // more of the picture's text.
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Start)
        .child(super::common::caption(ui.t("call.camera")));
    if video.camera.is_none() {
        column = column.child(muted(t, ui.t("video.first")));
    }
    let choices = video
        .cameras
        .iter()
        .map(|camera| {
            let on = video.camera.as_ref() == Some(camera);
            let (click_ui, pick) = (ui.clone(), camera.clone());
            Choice {
                swatch: None,
                split: false,
                name: ui.f("video.camera_named", &[("device", camera)]),
                label: camera.clone(),
                detail: on.then(|| super::calls::device_detail(ui, &ui.t("call.in_use"))),
                on,
                pick: Box::new(move || click_ui.dispatch(Command::SelectCamera(pick.clone()))),
            }
        })
        .collect();
    // Air over the caption, as a form's captions have, so it stands off the picture.
    boxed(
        schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
            top: space::xs(),
            ..schnellui::layout::EdgeInsets::default()
        })
        .child(column.child(radio_list_keyed(
            ui,
            t,
            call_names::CAMERA,
            &ui.t("call.camera"),
            false,
            choices,
        ))),
    )
}

/// Profile, the camera part: the picker and the preview the user can turn on.
pub(super) fn camera_section(
    ui: &Ui,
    t: &Theme,
    video: &VideoSettings,
    open: Option<crate::ui::DevicePick>,
    preview: bool,
    preview_error: Option<&str>,
) -> AnyView {
    let toggle_ui = ui.clone();
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        // A dropdown like the microphone's and the speakers'. The scanner keeps its radio
        // list: it sits in a narrow panel where an open list would cover the picture.
        .child(super::calls::devices(
            ui,
            t,
            &video.cameras,
            video.camera.as_deref(),
            crate::ui::DevicePick::Camera,
            open,
        ));
    if video.camera.is_none() && !video.cameras.is_empty() {
        column = column.child(muted(t, ui.t("video.first")));
    }
    // With no camera there is nothing to show and nothing that turns one on: the button and
    // the note about when the camera runs stay away until one shows up. A preview that runs
    // can still be turned off.
    let no_camera = video.cameras.is_empty() && !preview;
    if no_camera {
        if let Some(error) = preview_error {
            column = column.child(error_line(t, error));
        }
        return boxed(column);
    }
    column = column.child(
        Row::new().child(
            crate::views::common::button(ui.t(if preview {
                "video.hide_preview"
            } else {
                "video.show_preview"
            }))
            .appearance(ButtonAppearance::Outline)
            .on_click(move || toggle_ui.dispatch(Command::PreviewCamera(!preview))),
        ),
    );
    if let Some(error) = preview_error {
        column = column.child(error_line(t, error));
    }
    column = column.child(muted_wrapped(t, ui.t("video.camera_note")));
    if !preview {
        return boxed(column);
    }
    // The preview stands beside the controls where the card has room, and under them where
    // it has not: under them in a wide card it left the card's right half empty, and the
    // picture jumped in under the button that turned it on.
    boxed(
        Row::new()
            .wrap()
            .gap(space::l())
            .align(Align::Start)
            .child(column.width(size::device_pick()))
            // Rounded as a call's tiles are: it is the picture the others will see there.
            .child(live_image_rounded(
                ui,
                PictureSpot::Preview,
                true,
                ui.t("video.preview"),
                size::preview_w(),
                size::preview_h(),
                false,
                size::TILE_RADIUS,
            )),
    )
}

/// The camera view of the QR scanner: the picture with a frame guide, the cameras to pick
/// from, and why it failed, if it did. The caller adds its own way out.
pub(super) fn scan_view(ui: &Ui, t: &Theme, key: &ScanKey) -> AnyView {
    scan_view_within(ui, t, key, crate::theme::scan_framed(size::scan_w()))
}

/// Like `scan_view`, for a parent `room` wide: the picture and its ring shrink to fit, and keep
/// their shape.
pub(super) fn scan_view_within(ui: &Ui, t: &Theme, key: &ScanKey, room: f32) -> AnyView {
    let width = size::scan_w()
        .min(crate::theme::scan_frame_inner(room))
        .max(space::none());
    let height = width * size::scan_h() / size::scan_w();
    let picture = live_image(
        ui,
        PictureSpot::Scanner,
        false,
        ui.t("video.scan_view"),
        width,
        height,
        false,
    );
    // Images draw over every box, so the frame guide is a ring around the picture, in the
    // grey of a field's outline, with a viewfinder's corners over it: in the accent it read
    // as keyboard focus, and a flat grey slab gave the code nothing to line up with.
    let frame = viewfinder(t, t.outline, width, height, picture);
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Start)
        // The instruction is in body text, as the emoji comparison's is.
        .child(super::common::body_wrapped(ui.t("video.scan_hint")))
        .child(frame);
    if let Some(error) = &key.error {
        column = column.child(error_line(t, &ui.why(error)));
    }
    if let Some(refusal) = &key.refusal {
        column = column.child(error_line(t, &ui.why(refusal)));
    }
    // While the camera runs, a line under the picture says the scanner is at work: a picture
    // alone did not say whether anything was looking at it.
    if key.error.is_none() && key.refusal.is_none() && !key.video.cameras.is_empty() {
        column = column.child(super::common::loading_line(t, ui.t("video.scan_looking")));
    }
    boxed(column.child(camera_picker(ui, t, &key.video)))
}

/// gacast's own picker of what to share, for platforms that list screens and windows.
pub(super) fn screen_picker(ui: &Ui, t: &Theme, sources: &[ScreenSource]) -> AnyView {
    let (cancel_ui, share_ui) = (ui.clone(), ui.clone());
    // What is chosen. A click on a card chooses it, and Share sends the choice, so a slip of
    // the pointer shows nobody the wrong window.
    let choice = ui.inner.sig.screen_choice;
    if choice
        .get()
        .is_some_and(|chosen| !sources.iter().any(|s| s.id == chosen))
    {
        choice.set(None);
    }
    // A card per source: a preview area with what kind it is, the name under it. The core
    // gives no picture of a source, so the area shows a screen or a window.
    // The cards start at the dialog's left edge, under the title and the line above them.
    let mut list = Row::new()
        .width(dialog_body())
        .gap(space::s())
        .align(Align::Start)
        .justify(Justify::Start)
        .wrap();
    for source in sources {
        let (id, mine) = (source.id.clone(), source.id.clone());
        // The border of the chosen card: an accent panel between two fills of the preview
        // area, the lower one of the card's full size and the upper one a border's width
        // smaller. The panel has no size until the card is chosen, so every card has the same
        // size and the border lies inside it. It follows the choice without the card being
        // built again, so the keyboard stays on the card.
        let ring_w = move || {
            if choice.get().as_ref() == Some(&mine) {
                crate::theme::picker_tile_w()
            } else {
                space::none()
            }
        };
        let mine = source.id.clone();
        let ring_h = move || {
            if choice.get().as_ref() == Some(&mine) {
                crate::theme::picker_tile_h()
            } else {
                space::none()
            }
        };
        // The fill of the chosen card: the selection's tint inside the border, as a chosen
        // setup card has. With the border alone the chosen card read as a focus ring.
        let (inner_w, inner_h) = (
            crate::theme::picker_tile_w() - size::BADGE_RING - size::BADGE_RING,
            crate::theme::picker_tile_h() - size::BADGE_RING - size::BADGE_RING,
        );
        let mine = source.id.clone();
        let tint_w = move || {
            if choice.get().as_ref() == Some(&mine) {
                inner_w
            } else {
                space::none()
            }
        };
        let mine = source.id.clone();
        let tint_h = move || {
            if choice.get().as_ref() == Some(&mine) {
                inner_h
            } else {
                space::none()
            }
        };
        // The fill of a selected room row, a step stronger than the wash under the pointer:
        // with the list's row tint the chosen card and a card under the pointer looked alike.
        let tint = crate::theme::selected_row_fill(t).unwrap_or(t.selection);
        // A filled check in the chosen card's corner says it in one more way than color.
        let mine = source.id.clone();
        let accent = t.accent;
        let check = move || {
            if choice.get().as_ref() == Some(&mine) {
                accent
            } else {
                crate::theme::CLEAR
            }
        };
        // The chosen card's screen or window glyph takes the accent too; the others keep the
        // muted ink.
        let mine = source.id.clone();
        let quiet = t.text_muted;
        let glyph_ink = move || {
            if choice.get().as_ref() == Some(&mine) {
                accent
            } else {
                quiet
            }
        };
        let name = ui.m(&source.name);
        let glyph = if source.name.id() == "video.source_screen" {
            MdIcon::outlined("desktop_windows", outlined::ICON_DESKTOP_WINDOWS)
        } else {
            MdIcon::outlined("web_asset", outlined::ICON_WEB_ASSET)
        };
        let card_height = crate::theme::picker_tile_h() + space::xl();
        let face = Column::new()
            .width(crate::theme::picker_tile_w())
            .gap(space::xs())
            .align(Align::Start)
            .child(
                Stack::new()
                    .size(crate::theme::picker_tile_w(), crate::theme::picker_tile_h())
                    // A card is a control, so it has the outline's edge as every control
                    // has; the chosen card's accent border lies over it.
                    .child(
                        Panel::new()
                            .width(crate::theme::picker_tile_w())
                            .height(crate::theme::picker_tile_h())
                            .outline(t.outline)
                            .frame(size::HAIRLINE)
                            .radius(size::ROW_RADIUS)
                            .surface(t.surface_muted),
                    )
                    .child(
                        // A stack stretches its children. The row and the column keep the
                        // ring at its own size, which is none until the card is chosen.
                        Column::new().align(Align::Start).child(
                            Row::new().align(Align::Start).child(
                                Panel::new()
                                    .padding(space::none())
                                    .no_outline()
                                    .radius(size::ROW_RADIUS)
                                    .surface(t.accent)
                                    .child(
                                        Column::new()
                                            .reactive_attr(Attribute::MinWidth, ring_w)
                                            .reactive_attr(Attribute::MinHeight, ring_h),
                                    ),
                            ),
                        ),
                    )
                    .child(
                        Pad::all(size::BADGE_RING).child(
                            Panel::new()
                                .width(
                                    crate::theme::picker_tile_w()
                                        - size::BADGE_RING
                                        - size::BADGE_RING,
                                )
                                .height(
                                    crate::theme::picker_tile_h()
                                        - size::BADGE_RING
                                        - size::BADGE_RING,
                                )
                                .no_outline()
                                .radius(size::ROW_RADIUS)
                                .surface(t.surface_muted),
                        ),
                    )
                    .child(
                        Pad::all(size::BADGE_RING).child(
                            Column::new().align(Align::Start).child(
                                Row::new().align(Align::Start).child(
                                    Panel::new()
                                        .padding(space::none())
                                        .no_outline()
                                        .radius(size::ROW_RADIUS)
                                        .surface(tint)
                                        .child(
                                            Column::new()
                                                .reactive_attr(Attribute::MinWidth, tint_w)
                                                .reactive_attr(Attribute::MinHeight, tint_h),
                                        ),
                                ),
                            ),
                        ),
                    )
                    .child(
                        Column::new()
                            .size(crate::theme::picker_tile_w(), crate::theme::picker_tile_h())
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(
                                glyph
                                    .size(crate::theme::picker_glyph())
                                    .color(t.text_muted)
                                    .reactive_attr(Attribute::Color, glyph_ink),
                            ),
                    )
                    .child(
                        Column::new()
                            .size(crate::theme::picker_tile_w(), crate::theme::picker_tile_h())
                            .align(Align::End)
                            .justify(Justify::Start)
                            .child(
                                Pad::all(space::s()).child(
                                    MdIcon::outlined_filled(
                                        "check_circle",
                                        outlined::filled::ICON_CHECK_CIRCLE,
                                    )
                                    .size(size::glyph())
                                    .reactive_attr(Attribute::Color, check),
                                ),
                            ),
                    ),
            )
            .child(
                Row::new().width(crate::theme::picker_tile_w()).child(
                    Flex::new().shrink(SHRINK).child(
                        schnellui::widgets::Text::new(name.clone())
                            .size(text::body())
                            .ellipsis(),
                    ),
                ),
            );
        list = list.child(
            Stack::new()
                .size(crate::theme::picker_tile_w(), card_height)
                .child(face)
                .child(
                    crate::views::common::button(ui.f("video.share_source", &[("source", &name)]))
                        .icon_only()
                        .appearance(ButtonAppearance::Ghost)
                        .width(crate::theme::picker_tile_w())
                        .height(card_height)
                        .on_click(move || choice.set(Some(id.clone()))),
                ),
        );
    }
    // Beside the buttons, while nothing is chosen, why Share waits. Once a card is chosen its
    // border, tint and check say what goes out: a line that named it again said nothing new.
    // The capture backend gives a name and nothing else, no picture, so the cards show what
    // kind each source is.
    let nothing = ui.t("video.picker_none");
    let waits = super::common::muted_dynamic(t, move || {
        if choice.get().is_some() {
            String::new()
        } else {
            nothing.clone()
        }
    });
    let body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        .child(super::common::body_wrapped(ui.t("video.picker_hint")))
        .child(list)
        // A second gap over the buttons, so the tiles' names do not read as the footer's.
        .child(Column::new().height(space::none()))
        .child(crate::views::common::dialog_footer(
            dialog_body(),
            Some(waits),
            vec![
                boxed(
                    crate::views::common::cancel_button(ui.t("video.picker_cancel"))
                        .display(ui.t("dialog.cancel"))
                        .on_click(move || {
                            choice.set(None);
                            cancel_ui.dispatch(Command::StopScreenShare);
                        }),
                ),
                // Share has nothing to send until a card is chosen.
                boxed(
                    crate::views::common::button(ui.t("video.picker_share"))
                        .on_click(move || {
                            if let Some(id) = choice.get() {
                                choice.set(None);
                                share_ui.dispatch(Command::StartScreenShare(Some(id)));
                            }
                        })
                        .reactive_attr(Attribute::Disabled, move || choice.get().is_none()),
                ),
            ],
        ));
    boxed(
        crate::views::common::dialog_shell(ui, t, ui.t("video.picker_title"))
            .persistent()
            .child(titled(ui.t("video.picker_title"), body)),
    )
}
