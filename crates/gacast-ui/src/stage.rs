//! Sizes of the call's tiles when the call has the middle of a wide window and the chat sits
//! beside it. The sizes follow the window, in steps, so a resize rebuilds the call card only
//! when a step is crossed.

use crate::theme::{size, space};

/// Aspect of every picture, 16 to 9.
const ASPECT: f32 = 16.0 / 9.0;
/// The window's height is rounded down to this before the tiles are sized.
const STEP: f32 = 40.0;
/// The same for the width. It is finer, so a shared screen is as wide as the card but for a
/// few pixels.
const STEP_WIDE: f32 = 8.0;
/// Room a tile needs beyond its picture: the speaking ring on both sides.
const RING: f32 = 2.0 * size::RING_WIDTH;
/// Room under a picture for its caption and the gap above it.
const CAPTION: f32 = 24.0;
/// Room the header above the card and the card's own title take.
const ABOVE: f32 = 150.0;
/// The widest a camera tile gets, however large the window is.
const TILE_MAX: f32 = 640.0;
/// Most tiles in one row of a call without a shared screen.
const MAX_PER_ROW: usize = 4;

/// What the grid draws with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stage {
    /// A shared screen's picture.
    pub screen: (f32, f32),
    /// A person's picture.
    pub tile: (f32, f32),
    /// People in one row.
    pub per_row: usize,
    /// The people stand beside the large tile, not under it.
    pub beside: bool,
}

/// Whether a window this wide puts the chat beside the call.
#[must_use]
pub fn beside(window_width: f32) -> bool {
    window_width >= size::CALL_WIDE
}

/// The box the tiles of the call card get in a window of `window`, in whole steps.
#[must_use]
pub fn stage_box(window: (f32, f32)) -> (u32, u32) {
    let width = window.0
        - size::sidebar()
        - size::room_list()
        - 2.0 * space::l()
        // The gap on each side of the rule between the call and the chat, and the rule.
        - 2.0 * space::l()
        - size::RULE
        - size::chat_side()
        - 2.0 * space::l();
    let height = window.1 - 2.0 * space::l() - ABOVE - 2.0 * space::l();
    let step = |v: f32, by: f32| ((v.max(0.0) / by).floor() * by) as u32;
    (step(width, STEP_WIDE), step(height, STEP))
}

/// Least height the chat keeps under the call in theater mode: a few messages and the
/// composer.
const THEATER_CHAT: f32 = 200.0;
/// Share of the height the call takes in theater mode while the chat shows under it.
pub const THEATER_SHARE: f32 = 0.7;

/// Height around the tiles of a call in theater mode: the room's bar, the pane's and the
/// card's padding, the card's title and its row of controls, and the gaps between them.
fn theater_around() -> f32 {
    2.0 * space::l()
        + size::header()
        + space::s()
        + 2.0 * space::l()
        + size::header()
        + 2.0 * space::m()
        + size::call_button()
}

/// The box the tiles get in theater mode: the call has the window right of the rail, less
/// `dock` for a panel docked beside it, and the chat under it while `chat`. In whole steps.
#[must_use]
pub fn theater_box(window: (f32, f32), dock: f32, chat: bool) -> (u32, u32) {
    let width =
        window.0 - size::sidebar() - dock - 2.0 * space::l() - size::GUTTER - 2.0 * space::l();
    let mut height = window.1 - theater_around();
    if chat {
        height = (height * THEATER_SHARE).min(height - THEATER_CHAT - space::s());
    }
    let step = |v: f32, by: f32| ((v.max(0.0) / by).floor() * by) as u32;
    (step(width, STEP_WIDE), step(height, STEP))
}

/// Height of the bar over a picture that fills the window: the call's controls and the air
/// over and under them.
#[must_use]
pub fn full_bar() -> f32 {
    size::call_button() + 2.0 * space::s()
}

/// The size of one picture that fills the window, less `dock` for a panel docked beside it
/// and the bar over the picture with its way back. The rail and the pane's padding are gone.
#[must_use]
pub fn full_box(window: (f32, f32), dock: f32) -> (u32, u32) {
    let width = window.0 - dock;
    let height = window.1 - full_bar();
    let step = |v: f32, by: f32| ((v.max(0.0) / by).floor() * by) as u32;
    (step(width, STEP_WIDE), step(height, STEP_WIDE))
}

/// Height of what a stacked call leaves beside its shared screen: the room's bar, the card's
/// title and caption, the composer, and at least a few messages. A window
/// taller than this and the fixed screen gives the screen the rest.
const STACKED_AROUND: f32 = 480.0;

/// The share of the window's height a stacked call with a shared screen takes in a narrow
/// window, where the people stand under the screen.
const NARROW_SHARE: f32 = 0.5;
/// Height of what such a card has around its screen: the room's bar, the card's padding and
/// title, the screen's caption and the row of people under it.
const NARROW_AROUND: f32 = 233.0;

/// Width of the call card's content while the call is stacked over the chat in a window of
/// `window`, with a side panel open or not. Under `size::NARROW` a side panel takes the
/// pane's place, so the card has the pane's width.
#[must_use]
pub fn stacked_room(window: (f32, f32), docked: bool) -> u32 {
    let dock = if docked && window.0 >= size::NARROW {
        size::dock() + size::RULE
    } else {
        space::none()
    };
    // The room's column: the pane less its padding and the strip of the timeline's
    // scrollbar, never wider than the column the messages read in. The card's padding is
    // inside it.
    let column = (window.0
        - size::sidebar()
        - size::room_list()
        - size::RULE
        - dock
        - 2.0 * space::l()
        - size::GUTTER)
        .min(size::reading());
    let width = column - 2.0 * space::l();
    width.max(0.0).floor() as u32
}

/// The size of a shared screen while the call is stacked over the chat in a window of
/// `window`, with a side panel open or not: as wide as the card, but no higher than the window
/// leaves once the chat has its share, and never smaller than the fixed size. Both are in whole steps.
#[must_use]
pub fn stacked_screen(window: (f32, f32), docked: bool) -> (u32, u32) {
    let room = stacked_room(window, docked);
    if room == 0 {
        return (size::screen_w() as u32, size::screen_h() as u32);
    }
    // A card too narrow for the people beside the screen has them under it, and the screen
    // takes the card's width, however small.
    if !stacked_beside(room) {
        let width = room as f32 - RING;
        // The card keeps to about half of a low window, so the chat under it has a few
        // messages and the composer.
        let high = (window.1 - STACKED_AROUND).min(window.1 * NARROW_SHARE - NARROW_AROUND);
        let width = width.min(high.max(size::thumb_h()) * ASPECT);
        let width = (width / STEP_WIDE).floor() * STEP_WIDE;
        return (
            width.max(0.0) as u32,
            (width / ASPECT).max(0.0).floor() as u32,
        );
    }
    let width = room as f32 - RING - beside_people();
    let width = width.min((window.1 - STACKED_AROUND) * ASPECT);
    let width = ((width / STEP_WIDE).floor() * STEP_WIDE).max(size::screen_w());
    (width as u32, (width / ASPECT).floor() as u32)
}

/// The sizes when the call is stacked over the chat: a shared screen is `screen`, and the
/// people share the card's width `room` out, so their row ends where the card's content ends.
/// They never get larger than the fixed tile, nor smaller than a thumbnail beside a screen.
/// The share of the window's height the people's tiles may take while the call is stacked
/// over the chat, so the chat under them keeps most of the pane.
pub const STACKED_SHARE: f32 = 0.4;

/// The sizes when the call is stacked over the chat: see [`stacked`]. In a window `tall` high
/// (0 when not known) the `people` tiles take at most [`STACKED_SHARE`] of it.
#[must_use]
pub fn stacked_in(shared: bool, screen: (u32, u32), room: u32, tall: u32, people: usize) -> Stage {
    let mut stage = stacked(shared, screen, room);
    // A card too narrow for the fixed thumbnails puts everyone in as few rows as tiles of at
    // least half a thumbnail allow, so the people do not push the chat out of the window.
    let narrow = room > 0
        && (shared && !stacked_beside(room)
            || !shared && (room as f32) < size::TILES_PER_ROW as f32 * (size::thumb_w() + RING));
    if narrow {
        let room_w = room as f32;
        let fill = |per_row: usize| {
            ((room_w - (per_row as f32 - 1.0) * space::s()) / per_row as f32 - RING).floor()
        };
        let least = size::thumb_w() / 2.0;
        let mut per_row = people.clamp(1, MAX_PER_ROW);
        while per_row > 1 && fill(per_row) < least {
            per_row -= 1;
        }
        let w = fill(per_row).min(size::thumb_w()).max(space::none());
        stage.tile = (w, (w / ASPECT).floor());
        stage.per_row = per_row;
        if shared {
            return narrow_beside(&stage, room_w, people).unwrap_or(stage);
        }
        return stage;
    }
    if shared {
        return if stage.beside && room > 0 {
            balanced_beside(&stage, room as f32, people).unwrap_or(stage)
        } else {
            stage
        };
    }
    if tall == 0 {
        return stage;
    }
    let rows = people.max(1).div_ceil(stage.per_row) as f32;
    let high = ((tall as f32 * STACKED_SHARE - (rows - 1.0) * space::s()) / rows - RING).floor();
    let w = (high * ASPECT)
        .floor()
        .min(stage.tile.0)
        .max(size::thumb_w());
    stage.tile = (w, (w / ASPECT).floor());
    stage
}

/// A screen in a narrow stacked card is kept low, so the chat under the card keeps its share
/// of the window, and is then much narrower than the card: the people under it left a blank
/// strip beside it as wide as the screen was short of the card. When the people fit beside
/// the screen, in the height the screen and the row under it took together, the screen gets
/// that row's height back and grows, and the people fill the strip. `None` when that gives
/// the screen too little more, or the people too little room.
fn narrow_beside(under: &Stage, room: f32, people: usize) -> Option<Stage> {
    let people = people.max(1);
    let rows_under = people.div_ceil(under.per_row.max(1)) as f32;
    // The height the screen with its people under it takes: the card keeps it.
    let high = under.screen.1
        + RING
        + CAPTION
        + space::m()
        + rows_under * (under.tile.1 + RING + CAPTION)
        + (rows_under - 1.0) * space::m();
    // The people keep a thumbnail's size at least: smaller, the names under the tiles were
    // cut to a letter or two beside their marks and volume button.
    let least = size::thumb_w();
    let by_height = ((high - RING - CAPTION) * ASPECT).floor();
    let mut best: Option<(f32, f32, usize)> = None;
    for per_row in 1..=people.min(MAX_PER_ROW) {
        let rows = people.div_ceil(per_row) as f32;
        let gaps = (per_row as f32 - 1.0) * space::s();
        // The largest tile the rows fit in the height.
        let tallest = (((high - (rows - 1.0) * space::m()) / rows - RING - CAPTION) * ASPECT)
            .floor()
            .min(size::tile_w());
        if tallest < least {
            continue;
        }
        // The tile that leaves the screen all the height allows, if that is no smaller than
        // the least; else the least, and the screen takes what is left of the width.
        let leaves =
            ((room - RING - space::l() - by_height - gaps) / per_row as f32 - RING).floor();
        let tile = leaves.max(least).min(tallest);
        let screen =
            (room - RING - space::l() - per_row as f32 * (tile + RING) - gaps).min(by_height);
        let screen = (screen / STEP_WIDE).floor() * STEP_WIDE;
        if best.is_none_or(|(s, t, _)| screen > s || screen == s && tile > t) {
            best = Some((screen, tile, per_row));
        }
    }
    let (screen, tile, per_row) = best?;
    if screen < under.screen.0 * BESIDE_GAIN {
        return None;
    }
    Some(Stage {
        screen: (screen, (screen / ASPECT).floor()),
        tile: (tile, (tile / ASPECT).floor()),
        per_row,
        beside: true,
    })
}

/// The people beside a shared screen in a stacked card, sized so their rows are as high as
/// the screen with its caption and their columns end at the card's edge. The screen gives up
/// width until both meet: with the screen at its widest the people were small tiles packed
/// at its top, or spread over its height with a hole between their rows. The card gets lower
/// too, and the chat under it keeps more of the pane. The screen stays as wide as `under`
/// allows at most, and the people never get smaller than a thumbnail. `None` when no number
/// of columns gives that.
fn balanced_beside(under: &Stage, room: f32, people: usize) -> Option<Stage> {
    let people = people.max(1);
    let widest = under.screen.0;
    let mut best: Option<(f32, f32, usize)> = None;
    for per_row in 1..=people.min(BESIDE_PER_ROW) {
        let (rows, cols) = (people.div_ceil(per_row) as f32, per_row as f32);
        // What the screen and the people's tiles share of the card's width.
        let share = room - RING - space::l() - (cols - 1.0) * space::s() - cols * RING;
        // The screen at which the people's rows end on the screen's caption line:
        // rows * (tile / ASPECT + RING + CAPTION) + (rows - 1) * m == screen / ASPECT + RING
        // + CAPTION, with tile = (share - screen) / cols.
        let even = (rows * share / cols + ASPECT * (rows - 1.0) * (RING + CAPTION + space::m()))
            / (1.0 + rows / cols);
        let mut screen = (even.min(widest) / STEP_WIDE).floor() * STEP_WIDE;
        let fit = |screen: f32| {
            let line = screen / ASPECT + RING + CAPTION;
            let by_height = ((line - (rows - 1.0) * space::m()) / rows - RING - CAPTION) * ASPECT;
            let by_width = (share - screen) / cols;
            by_height.min(by_width).min(size::tile_w()).floor()
        };
        let mut tile = fit(screen);
        // Tiles at their largest leave the screen the rest of the width.
        if tile >= size::tile_w() {
            screen = ((share - cols * tile).min(widest) / STEP_WIDE).floor() * STEP_WIDE;
            tile = fit(screen);
        }
        if tile < size::thumb_w() || screen < size::screen_w() {
            continue;
        }
        if best.is_none_or(|(s, t, _)| screen > s || screen == s && tile > t) {
            best = Some((screen, tile, per_row));
        }
    }
    let (screen, tile, per_row) = best?;
    Some(Stage {
        screen: (screen, (screen / ASPECT).floor()),
        tile: (tile, (tile / ASPECT).floor()),
        per_row,
        beside: true,
    })
}

/// How much wider the screen must get before the people move beside it: for a few pixels
/// more the people are better as one row under it.
const BESIDE_GAIN: f32 = 1.2;

#[must_use]
pub fn stacked(shared: bool, screen: (u32, u32), room: u32) -> Stage {
    let fill = |width: f32, per_row: usize| {
        ((width - (per_row as f32 - 1.0) * space::s()) / per_row as f32 - RING).floor()
    };
    let room_w = room as f32;
    // How many thumbnails fit across the card: a narrow card wraps its people into more
    // rows instead of running past its edge.
    let fits = |most: usize| {
        if room_w <= 0.0 {
            return most;
        }
        (((room_w + space::s()) / (size::thumb_w() + RING + space::s())).floor() as usize)
            .clamp(1, most)
    };
    if shared && !stacked_beside(room) {
        let per_row = fits(MAX_PER_ROW);
        let w = fill(room_w, per_row).clamp(size::thumb_w().min(room_w - RING), size::thumb_w());
        return Stage {
            screen: (screen.0 as f32, screen.1 as f32),
            tile: (w, (w / ASPECT).floor()),
            per_row,
            beside: false,
        };
    }
    if !shared && room_w > 0.0 {
        let per_row = fits(size::TILES_PER_ROW);
        let w = fill(room_w, per_row).min(size::tile_w());
        return Stage {
            screen: (screen.0 as f32, screen.1 as f32),
            tile: (w, (w / ASPECT).floor()),
            per_row,
            beside: false,
        };
    }
    let room = room_w;
    let tile = if shared {
        let mut w = size::thumb_w();
        if room > 0.0 {
            let left = room - screen.0 as f32 - RING - space::l();
            w = fill(left, BESIDE_PER_ROW).clamp(size::thumb_w(), size::tile_w());
        }
        (w, (w / ASPECT).floor())
    } else {
        let mut w = size::tile_w();
        if room > 0.0 {
            w = fill(room, size::TILES_PER_ROW).min(size::tile_w());
        }
        (w, (w / ASPECT).floor())
    };
    Stage {
        screen: (screen.0 as f32, screen.1 as f32),
        tile,
        per_row: if shared {
            BESIDE_PER_ROW
        } else {
            size::TILES_PER_ROW
        },
        beside: shared,
    }
}

/// Whether a stacked card `room` wide puts the people beside a shared screen: there is room
/// for the fixed screen and the thumbnails. `0` is a card of the fixed sizes, which has.
#[must_use]
pub fn stacked_beside(room: u32) -> bool {
    room == 0 || room as f32 - RING - beside_people() >= size::screen_w()
}

/// Thumbnails to a row beside a shared screen while the call is stacked over the chat. Beside
/// the screen, not under it, the people take none of the chat's height.
pub const BESIDE_PER_ROW: usize = 2;

/// How much larger the people's tiles in rows under a shared screen must be than in one row:
/// rows only a few pixels larger stood in the card's left half and left its right half empty.
const ROWS_GAIN: f32 = 1.25;

/// Width of the people beside a stacked shared screen and the gap between the two.
fn beside_people() -> f32 {
    BESIDE_PER_ROW as f32 * (size::thumb_w() + RING)
        + (BESIDE_PER_ROW as f32 - 1.0) * space::s()
        + space::l()
}

/// The sizes in theater mode. A large tile, a shared screen or the tile the user clicked, is as
/// high as `stage` allows and the `tiles` others stand beside it in the width it leaves, one or
/// two to a row: a theater box is much wider than high, and a row under the large tile took
/// its height. Without a large tile it is the grid of [`layout`].
#[must_use]
pub fn theater(stage: (u32, u32), tiles: usize, large: bool) -> Stage {
    if !large {
        return layout(stage, tiles, false);
    }
    let (width, height) = (stage.0 as f32, stage.1 as f32);
    let tiles = tiles.max(1);
    let by_height = (height - RING - CAPTION) * ASPECT;
    let screen_w = (width - RING - beside_people())
        .min(by_height)
        .max(size::screen_w())
        .floor();
    let screen = (screen_w, (screen_w / ASPECT).floor());
    // The people have the width right of the large tile and its whole height.
    let left = width - screen_w - RING - space::l();
    let mut best = (0.0_f32, 1);
    for per_row in 1..=BESIDE_PER_ROW.min(tiles) {
        let rows = tiles.div_ceil(per_row) as f32;
        let by_width = (left - (per_row as f32 - 1.0) * space::s()) / per_row as f32 - RING;
        let by_height = ((height - (rows - 1.0) * space::m()) / rows - RING - CAPTION) * ASPECT;
        // As large as the room beside the large tile allows, so no column stays empty
        // there. Never larger than the large tile itself.
        let tile_w = by_width.min(by_height).min(TILE_MAX).min(screen_w);
        if tile_w > best.0 {
            best = (tile_w, per_row);
        }
    }
    let (tile_w, per_row) = best;
    let tile_w = tile_w.max(size::thumb_w() / 2.0).floor();
    Stage {
        screen,
        tile: (tile_w, (tile_w / ASPECT).floor()),
        per_row,
        beside: true,
    }
}

/// The largest tiles that fit `tiles` people into `stage`. With a shared screen the screen
/// takes the room and the people are a row of thumbnails under it.
#[must_use]
pub fn layout(stage: (u32, u32), tiles: usize, shared: bool) -> Stage {
    let (width, height) = (stage.0 as f32, stage.1 as f32);
    let tiles = tiles.max(1);
    if shared {
        let thumbs = size::thumb_h() + RING + CAPTION + space::m();
        let room = (height - thumbs - CAPTION - RING).max(size::screen_h());
        let screen_w = (width - RING).min(room * ASPECT).max(size::screen_w());
        let screen_h = (screen_w / ASPECT).floor();
        // A screen as wide as the card leaves height under it. The people get it: their
        // thumbnails grow until the row fills the height or the screen's width, so the row
        // ends where the screen ends, up to half the screen's height. They never get smaller
        // than a thumbnail.
        let left = height - screen_h - RING - CAPTION - space::m() - RING - CAPTION;
        let in_row = (screen_w + RING - (tiles as f32 - 1.0) * space::s()) / tiles as f32 - RING;
        let thumb_h = left
            .min(in_row / ASPECT)
            .min(screen_h / 2.0)
            .max(size::thumb_h())
            .floor();
        // Where the screen's width sets the size, the row takes all of it: a width rounded
        // from the rounded height ended a few pixels short of the screen's edges.
        // A row a few pixels short of it takes them too: the pictures are a hair wider than
        // 16 to 9, which nobody sees, and the row's edge meets the screen's.
        let by_height = (thumb_h * ASPECT).floor().max(size::thumb_w());
        let thumb_w = if in_row >= size::thumb_w() && in_row - by_height < space::s() {
            in_row.floor()
        } else {
            by_height
        };
        let fit = ((width + space::s()) / (thumb_w + RING + space::s())).floor() as usize;
        // The height under the screen for the people's rows. Where two or more rows of
        // larger tiles fit in it, they take it: one row of small tiles left a band of the
        // column empty under the card.
        let under = height - screen_h - RING - CAPTION - space::m();
        let mut rows_of = None;
        for per_row in 1..tiles.min(MAX_PER_ROW) {
            let rows = tiles.div_ceil(per_row) as f32;
            let by_width =
                (screen_w + RING - (per_row as f32 - 1.0) * space::s()) / per_row as f32 - RING;
            let by_height = ((under - (rows - 1.0) * space::m()) / rows - RING - CAPTION) * ASPECT;
            let w = by_width
                .min(by_height)
                .min(screen_w / 2.0)
                .min(TILE_MAX)
                .floor();
            if w >= thumb_w * ROWS_GAIN && rows_of.is_none_or(|(best, _)| w > best) {
                rows_of = Some((w, per_row));
            }
        }
        if let Some((w, per_row)) = rows_of {
            return Stage {
                screen: (screen_w.floor(), screen_h),
                tile: (w, (w / ASPECT).floor()),
                per_row,
                beside: false,
            };
        }
        return Stage {
            screen: (screen_w.floor(), screen_h),
            tile: (thumb_w, thumb_h),
            per_row: fit.max(size::THUMBS_PER_ROW),
            beside: false,
        };
    }
    let mut best = (size::tile_w(), 1);
    for per_row in 1..=tiles.min(MAX_PER_ROW) {
        let rows = tiles.div_ceil(per_row) as f32;
        let by_width = (width - (per_row as f32 - 1.0) * space::s()) / per_row as f32 - RING;
        let by_height = ((height - (rows - 1.0) * space::m()) / rows - RING - CAPTION) * ASPECT;
        let tile_w = by_width.min(by_height).min(TILE_MAX);
        if tile_w > best.0 {
            best = (tile_w, per_row);
        }
    }
    let (tile_w, per_row) = if best.0 > size::tile_w() {
        best
    } else {
        (size::tile_w(), size::TILES_PER_ROW)
    };
    Stage {
        screen: (size::screen_w(), size::screen_h()),
        tile: (tile_w.floor(), (tile_w / ASPECT).floor()),
        per_row,
        beside: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_card_puts_its_people_in_few_rows() {
        for width in [628.0, 760.0] {
            let room = stacked_room((width, 600.0), false);
            for shared in [false, true] {
                let screen = stacked_screen((width, 600.0), false);
                let s = stacked_in(shared, screen, room, 600, 4);
                let wide =
                    s.per_row as f32 * (s.tile.0 + RING) + (s.per_row as f32 - 1.0) * space::s();
                assert!(
                    wide <= room as f32 + 1.0,
                    "{width} {shared}: {s:?} in {room}"
                );
                assert!(4usize.div_ceil(s.per_row) <= 2, "{width} {shared}: {s:?}");
            }
        }
    }

    #[test]
    fn a_low_screen_in_a_wide_enough_card_has_the_people_beside_it() {
        // A card that is not wide enough for the fixed screen and the people beside it, in a
        // window low enough that the screen is kept low: far narrower than the card.
        let (room, screen) = (600, (208, 117));
        let under = stacked(true, screen, room);
        assert!(!under.beside);
        for people in 1..=6 {
            let s = stacked_in(true, screen, room, 700, people);
            let what = format!("{people}: {s:?}");
            assert!(s.beside, "{what}");
            assert!(s.screen.0 >= screen.0 as f32 * BESIDE_GAIN, "{what}");
            assert!(s.tile.0 >= size::thumb_w(), "{what}");
            // Screen and people side by side inside the card.
            let wide = s.screen.0
                + RING
                + space::l()
                + s.per_row as f32 * (s.tile.0 + RING)
                + (s.per_row as f32 - 1.0) * space::s();
            assert!(wide <= room as f32 + 1.0, "{what}");
            // No higher than the screen and the people under it were.
            let rows_under = people.div_ceil(under.per_row) as f32;
            let was = screen.1 as f32
                + RING
                + CAPTION
                + space::m()
                + rows_under * (under.tile.1 + RING + CAPTION)
                + (rows_under - 1.0) * space::m();
            let rows = people.div_ceil(s.per_row) as f32;
            let people_high = rows * (s.tile.1 + RING + CAPTION) + (rows - 1.0) * space::m();
            assert!(s.screen.1 + RING + CAPTION <= was + 1.0, "{what}");
            assert!(people_high <= was + 1.0, "{what}");
        }
    }

    #[test]
    fn a_narrow_card_wraps_its_people_and_keeps_them_inside() {
        for width in [628.0, 700.0, 760.0, 900.0] {
            let room = stacked_room((width, 600.0), false);
            for shared in [false, true] {
                let screen = stacked_screen((width, 600.0), false);
                let s = stacked(shared, screen, room);
                if shared && !stacked_beside(room) {
                    assert!(s.screen.0 + RING <= room as f32 + 1.0, "{width}: {s:?}");
                }
                if !shared || !stacked_beside(room) {
                    let wide = s.per_row as f32 * (s.tile.0 + RING)
                        + (s.per_row as f32 - 1.0) * space::s();
                    assert!(
                        wide <= room as f32 + 1.0,
                        "{width} {shared}: {s:?} in {room}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_small_window_stacks_and_a_wide_one_puts_the_chat_beside() {
        assert!(!beside(1100.0));
        assert!(beside(size::CALL_WIDE));
    }

    #[test]
    fn theater_gives_the_call_more_than_the_wide_window_and_the_chat_its_share() {
        let window = (1600.0, 900.0);
        let wide = stage_box(window);
        let theater = theater_box(window, 0.0, true);
        let alone = theater_box(window, 0.0, false);
        assert!(theater.0 > wide.0, "{theater:?} {wide:?}");
        assert!(alone.1 > theater.1, "{alone:?} {theater:?}");
        assert!(900.0 - theater_around() - theater.1 as f32 >= THEATER_CHAT);
        assert!(theater_box(window, size::dock(), true).0 < theater.0);
    }

    #[test]
    fn in_theater_the_people_stand_beside_the_large_tile_inside_the_box() {
        for window in [(1100.0, 700.0), (1600.0, 900.0), (1920.0, 1080.0)] {
            for chat in [true, false] {
                let stage = theater_box(window, 0.0, chat);
                for tiles in 1..=6 {
                    let s = theater(stage, tiles, true);
                    let rows = tiles.div_ceil(s.per_row) as f32;
                    let people = s.per_row as f32 * (s.tile.0 + RING)
                        + (s.per_row as f32 - 1.0) * space::s();
                    let what = format!("{window:?} {chat} {tiles}: {s:?} in {stage:?}");
                    assert!(
                        s.screen.0 + RING + space::l() + people <= stage.0 as f32 + 1.0,
                        "{what}"
                    );
                    if stage.1 as f32 >= size::screen_h() + RING + CAPTION {
                        assert!(
                            s.screen.1 + RING + CAPTION <= stage.1 as f32 + 1.0,
                            "{what}"
                        );
                    }
                    let high = rows * (s.tile.1 + RING + CAPTION) + (rows - 1.0) * space::m();
                    if s.tile.0 > size::thumb_w() / 2.0 {
                        assert!(high <= stage.1 as f32 + 1.0, "{what}");
                    }
                }
            }
        }
        // A window wide enough gives the large tile more than the wide layout does.
        let window = (1920.0, 1080.0);
        let wide = layout(stage_box(window), 3, true);
        let alone = theater(theater_box(window, 0.0, false), 3, true);
        assert!(alone.screen.0 > wide.screen.0, "{alone:?} {wide:?}");
    }

    #[test]
    fn a_full_picture_fills_the_window_right_of_the_rail() {
        let (w, h) = full_box((1600.0, 900.0), 0.0);
        assert!(w as f32 > 1600.0 - size::sidebar() - 3.0 * space::l());
        assert!((h as f32) < 900.0 - size::call_button());
    }

    #[test]
    fn the_box_moves_in_steps() {
        assert_eq!(stage_box((1693.0, 900.0)), stage_box((1696.0, 910.0)));
        assert_ne!(stage_box((1693.0, 900.0)), stage_box((1773.0, 900.0)));
    }

    #[test]
    fn tiles_fit_their_box_and_beat_the_stacked_size() {
        let stage = stage_box((1920.0, 1080.0));
        for tiles in 1..=9 {
            let s = layout(stage, tiles, false);
            let rows = tiles.div_ceil(s.per_row) as f32;
            let wide = s.per_row as f32 * (s.tile.0 + RING) + (s.per_row as f32 - 1.0) * space::s();
            let high = rows * (s.tile.1 + RING + CAPTION) + (rows - 1.0) * space::m();
            assert!(wide <= stage.0 as f32 + 1.0, "{tiles}: {s:?}");
            assert!(high <= stage.1 as f32 + 1.0, "{tiles}: {s:?}");
            assert!(s.tile.0 >= size::tile_w(), "{tiles}: {s:?}");
        }
        assert!(layout(stage, 2, false).tile.0 > 2.0 * size::tile_w());
    }

    #[test]
    fn a_shared_screen_takes_the_room_and_leaves_a_row_of_thumbnails() {
        let stage = stage_box((1920.0, 1080.0));
        let s = layout(stage, 4, true);
        assert!(s.screen.0 > 2.0 * size::screen_w(), "{s:?}");
        assert!(s.screen.0 <= stage.0 as f32);
        let high = s.screen.1 + RING + CAPTION + space::m() + s.tile.1 + RING + CAPTION;
        assert!(high <= stage.1 as f32 + 1.0, "{s:?}");
        assert!(
            s.tile.0 >= size::thumb_w() && s.tile.1 >= size::thumb_h(),
            "{s:?}"
        );
        assert!(s.tile.1 <= s.screen.1 / 2.0, "{s:?}");
        let wide = 4.0 * (s.tile.0 + RING) + 3.0 * space::s();
        assert!(wide <= stage.0 as f32 + 1.0, "{s:?}");
    }

    #[test]
    fn the_people_under_a_screen_grow_into_the_height_the_screen_leaves() {
        // A card much higher than a screen of its width is: the thumbnails take the rest.
        let s = layout((800, 800), 3, true);
        assert!(s.tile.1 > size::thumb_h(), "{s:?}");
        // A card with no height to spare keeps the thumbnail size.
        let tight = layout((800, 400), 3, true);
        assert_eq!(tight.tile, (size::thumb_w(), size::thumb_h()));
    }
}
