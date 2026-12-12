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
    /// The box is too small for a large tile beside or over the people: the large tile is
    /// one more tile of the grid, at the people's size. A large tile as wide as the card over
    /// a row of people ran past the card's share and pushed the composer out of the window.
    pub together: bool,
    /// The people are name chips beside or under the large tile, not tiles: as tiles they
    /// were narrower than `CHIP_AT`, and a strip of pictures 64 px wide showed nobody's
    /// face while it kept the large tile small. `tile` is then a chip's size.
    pub chips: bool,
}

/// Whether a window this wide puts the chat beside the call. A side panel beside the room
/// takes its width off first: see `Ui::room_layout`.
#[must_use]
pub fn beside(window_width: f32) -> bool {
    window_width >= size::CALL_WIDE
}

/// Width of the room's pane in a window `window_width` wide with the room list beside it and
/// no side panel: the window less the rail and the list.
#[must_use]
pub fn bare_pane(window_width: f32) -> f32 {
    window_width - size::sidebar() - size::room_list()
}

/// Width of the call's column beside the chat in a room pane `pane` wide while the chat has
/// `size::chat_side()`: the pane less its padding, the chat, the rule between the two and
/// the gaps beside the rule. The pane is what the window leaves the room: an open side panel
/// narrows it. Taken from the window, the column of a call with Search open at 2400 was the
/// panel's 560 pixels wider than it is, and its tiles ran over the room list and the chat and
/// pushed the panel out of the window.
fn beside_column(pane: f32) -> f32 {
    pane - 2.0 * space::l() - 2.0 * space::l() - size::RULE - size::chat_side()
}

/// Share of `size::chat_side()` the chat beside a call keeps at least when the call's tiles
/// want more width: a message line still holds a sentence, and the composer its buttons.
const CHAT_LEAST: f32 = 0.8;

/// The least width of the chat beside a call. See `CHAT_LEAST`.
#[must_use]
pub fn chat_least() -> f32 {
    (size::chat_side() * CHAT_LEAST).floor()
}

/// How the call and the chat share a wide window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    /// The box the call's tiles get, in whole steps.
    pub stage: (u32, u32),
    /// Width of the call's card, its padding in.
    pub card: u32,
    /// Width of the chat's column.
    pub chat: u32,
}

/// The height the tiles of `s` take: `tiles` people, under a `large` tile or not.
fn used_height(s: &Stage, tiles: usize, large: bool) -> f32 {
    let rows = tiles.max(1).div_ceil(s.per_row.max(1)) as f32;
    let people = rows * (s.tile.1 + RING + CAPTION) + (rows - 1.0) * space::m();
    if large {
        s.screen.1 + RING + CAPTION + space::m() + people
    } else {
        people
    }
}

/// How a window of `window`, whose room pane is `pane` wide, splits between the call and the
/// chat beside it, for `tiles`
/// people under a `large` tile or not. A column whose tiles are as wide as it is and leave
/// height under them takes width from the chat, a step at a time while the tiles grow and
/// still fit the height, down to `CHAT_LEAST` of the chat's width. A card of the column's
/// height with its tiles capped by the width left a band of 100 to 180 pixels empty under
/// them at 1600 by 900 and 1920 by 1080.
#[must_use]
pub fn beside_split(window: (f32, f32), pane: f32, tiles: usize, large: bool) -> Split {
    let base = stage_box(window, pane);
    let height = base.1 as f32;
    let give = size::chat_side() - chat_least();
    let mut last = layout(base, tiles, large);
    let mut taken = 0.0;
    let mut extra = STEP_WIDE;
    while extra <= give {
        // People without a large tile, each as wide as a shared screen's least size, are
        // large enough: the chat keeps its width. At 1920 by 1080 three avatars took a fifth
        // of the chat to grow from 470 to 545 pixels.
        if !large && last.tile.0 >= size::screen_w() {
            break;
        }
        let wider = layout((base.0 + extra as u32, base.1), tiles, large);
        if used_height(&wider, tiles, large) > height {
            break;
        }
        // Only for tiles that grow: a grid capped by the height gives the chat nothing.
        if wider.tile.0 > last.tile.0 || wider.screen.0 > last.screen.0 {
            taken = extra;
            last = wider;
        }
        extra += STEP_WIDE;
    }
    Split {
        stage: (base.0 + taken as u32, base.1),
        card: (beside_column(pane) + taken).max(0.0).floor() as u32,
        chat: (size::chat_side() - taken).floor() as u32,
    }
}

/// Height of the call card beside the chat in a window of `window`: from under the room's bar
/// to where the composer ends.
#[must_use]
pub fn beside_card(window: (f32, f32)) -> u32 {
    (window.1 - stacked_above() - space::l()).max(0.0).floor() as u32
}

/// The box the tiles of the call card beside the chat get in a window of `window` whose room
/// pane is `pane` wide, in whole steps.
#[must_use]
pub fn stage_box(window: (f32, f32), pane: f32) -> (u32, u32) {
    // The column less the card's padding.
    let width = beside_column(pane) - 2.0 * space::l();
    // The card's height less its padding, its title line with the gap under it, and the
    // call's controls under the tiles with the gap over them. The controls stand under the
    // tiles, where the eye is: in the dock alone they were far off at the window's left
    // corner, and the card had a blank band where they now stand.
    let height = beside_card(window) as f32
        - 2.0 * space::l()
        - size::header()
        - space::m()
        - controls_high();
    let step = |v: f32, by: f32| ((v.max(0.0) / by).floor() * by) as u32;
    (step(width, STEP_WIDE), step(height, STEP))
}

/// Least height the chat keeps under the call in theater mode: three messages and the
/// composer. With 200 pixels a window of 1600 by 900 showed a message and a half under the
/// call, the first one half gone under the card's edge.
const THEATER_CHAT: f32 = 300.0;
/// Share of the height the call takes in theater mode while the chat shows under it.
pub const THEATER_SHARE: f32 = 0.6;

/// Height around the tiles of a call in theater mode: the room's bar, the pane's and the
/// card's padding, the card's title and its row of controls, with the word under each control
/// while `labels`, and the gaps between them.
fn theater_around(labels: bool) -> f32 {
    2.0 * space::l()
        + size::header()
        + space::s()
        + 2.0 * space::l()
        + size::header()
        + 2.0 * space::m()
        + controls_tall(labels)
}

/// Height of the call's controls, with the word under each while `labels`.
fn controls_tall(labels: bool) -> f32 {
    if labels {
        controls_high()
    } else {
        size::call_button()
    }
}

/// Whether the chat keeps its least height under a theater call in a window of `window`, with
/// the words under the controls while `labels`.
fn theater_chat_room(window: (f32, f32), labels: bool) -> bool {
    window.1 <= 0.0
        || window.1 - theater_around(labels) - THEATER_CHAT - space::s()
            >= size::screen_h() + RING + CAPTION
}

/// Whether the controls of a theater call in a window of `window` have their words under
/// them: always without the chat under the call, and with it while the chat keeps its least
/// height. Where they do not fit, the tooltips name the controls. Without the words a window
/// of 1280 by 800 kept the chat under the call; with them it lost it.
#[must_use]
pub fn theater_labels(window: (f32, f32), chat: bool) -> bool {
    !chat || theater_chat_room(window, true)
}

/// Least height of a window whose picture that fills it has the words under the controls of
/// its bar. Lower, the words took a picture's height that a low window has least of.
const FULL_WORDS_HIGH: f32 = 600.0;

/// Whether the bar over a picture that fills a window of `window` has the words under its
/// controls. See `FULL_WORDS_HIGH`.
#[must_use]
pub fn full_labels(window: (f32, f32)) -> bool {
    window.1 <= 0.0 || window.1 >= FULL_WORDS_HIGH
}

/// Whether a window of `window` gives theater mode a use: under `theme::list_folds()` the
/// room list is folded already and the call has the pane's width, and theater mode there
/// took the list's button out of the room's bar and left the people a strip too narrow for
/// their names.
#[must_use]
pub fn theater_fits(window: (f32, f32)) -> bool {
    // No window yet, as in a test that builds the view alone: nothing to measure.
    window.0 <= 0.0 || window.0 >= crate::theme::list_folds()
}

/// Whether theater mode's chat fits under the call in a window of `window`: the tiles keep the
/// height of a shared screen's least size over the chat's least height. In a lower window
/// theater mode is the call alone: with the chat under it the composer ran out of the window.
#[must_use]
pub fn theater_chat_fits(window: (f32, f32)) -> bool {
    theater_chat_room(window, false)
}

/// The box the tiles get in theater mode: the call has the window right of the rail, less
/// `dock` for a panel docked beside it, and the chat under it while `chat`. In whole steps.
#[must_use]
pub fn theater_box(window: (f32, f32), dock: f32, chat: bool) -> (u32, u32) {
    let width =
        window.0 - size::sidebar() - dock - 2.0 * space::l() - size::GUTTER - 2.0 * space::l();
    let mut height = window.1 - theater_around(theater_labels(window, chat));
    if chat {
        height = (height * THEATER_SHARE).min(height - THEATER_CHAT - space::s());
    }
    let step = |v: f32, by: f32| ((v.max(0.0) / by).floor() * by) as u32;
    (step(width, STEP_WIDE), step(height, STEP))
}

/// Height of the call's controls under its tiles: the round buttons and the word under each.
#[must_use]
pub fn controls_high() -> f32 {
    size::call_button() + space::xs() + size::typing_line()
}

/// Height of the bar over a picture that fills the window: the call's controls, with the
/// word under each while `labels`, the air over and under them, and the line of people.
#[must_use]
pub fn full_bar(labels: bool) -> f32 {
    space::l() + controls_tall(labels) + space::s() + full_people_line() + space::s()
}

/// Height of the line of people under the bar over a picture that fills the window: a
/// caption's line or a mark beside it, whichever is higher.
#[must_use]
pub fn full_people_line() -> f32 {
    crate::theme::chip_avatar()
        .max(size::glyph_nav())
        .max(size::typing_line())
}

/// The size of one picture that fills the window, less `dock` for a panel docked beside it
/// and the bar over the picture with its way back. The rail and the pane's padding are gone.
#[must_use]
pub fn full_box(window: (f32, f32), dock: f32) -> (u32, u32) {
    let width = window.0 - dock;
    let height = window.1 - full_bar(full_labels(window));
    let step = |v: f32, by: f32| ((v.max(0.0) / by).floor() * by) as u32;
    (step(width, STEP_WIDE), step(height, STEP_WIDE))
}

/// Height over the call card while it is stacked over the chat: the pane's padding, the
/// room's bar with the gap and the rule under it, and the gap under the rule.
fn stacked_above() -> f32 {
    space::l() + size::header() + space::m() + size::RULE + space::s()
}

/// Height under the messages of the chat under a stacked call: the line of who is typing, the
/// rule, the gap under it, the composer and the pane's padding.
const CHAT_BAR: f32 = 114.0;

/// Height of the stacked card around its tiles: its padding, the title line and the gap under
/// it. A card under `size::call_mark_inline` wide has its encryption line under the title.
/// The row of the call's controls under the tiles is not counted: it comes out of the chat's
/// part.
fn stacked_chrome(window_width: f32) -> f32 {
    let title = size::header() - space::m();
    let mark = if window_width < size::call_mark_inline() {
        space::xs() + size::typing_line()
    } else {
        space::none()
    };
    2.0 * space::l() + title + mark + space::m()
}

/// How much wider a shared screen, or the tile the user clicked, is than the people beside or
/// under it at least, so the large tile always reads as the large one.
const LARGE_OVER: f32 = 2.0;

/// How close two sizes of the people are, at least, to count as the same size.
const CLOSE: f32 = 0.9;

/// How much of the largest tiles a grid with fewer rows keeps, at least, to be taken instead.
const FEWER_ROWS: f32 = 0.9;

/// People this many thumbnails wide read well: an arrangement that gives them more gives the
/// large tile less, so past it the larger large tile wins.
const ENOUGH: f32 = 1.25;

/// The tiles of a stacked card are never narrower than this: a name and its marks still fit
/// under them.
fn least_tile() -> f32 {
    size::thumb_w() / 2.0
}

/// The people beside or under a large tile are never narrower than this: a face still reads
/// in it, and the name and a mark beside it fit under it. Narrower, at 73 pixels, faces were
/// blots and the names under a row of three ran together. A box too small for people this
/// wide beside its large tile has the large tile as one more tile of the grid.
fn people_least() -> f32 {
    (size::thumb_w() * PEOPLE_LEAST).floor()
}

/// Share of a thumbnail's width the people next to a large tile keep at least.
const PEOPLE_LEAST: f32 = 0.95;

/// Whether `tiles` people `per_row` to a row make full rows: one row, or rows of the same
/// length. A last row shorter than the others left a tile alone between the columns over it,
/// or a hole beside it, and the grid read as broken.
fn full_rows(tiles: usize, per_row: usize) -> bool {
    tiles <= per_row || tiles.is_multiple_of(per_row)
}

/// Whether the grid of `s` for `tiles` tiles runs past the height of `stage`: its tiles are
/// at their least and still need more rows than the box has room for. `s` is a grid of
/// equal tiles, which has [`together_box`].
#[must_use]
pub fn overflows(stage: (u32, u32), s: &Stage, tiles: usize) -> bool {
    let rows = tiles.max(1).div_ceil(s.per_row.max(1)) as f32;
    rows * (s.tile.1 + RING + CAPTION) + (rows - 1.0) * space::m()
        > together_box(stage).1 as f32 + 1.0
}

/// The box a grid of equal tiles gets in the stacked card's box `stage`: the same box. A
/// quarter higher, four tiles of a 760 by 700 window left the chat about 100 pixels.
fn together_box(stage: (u32, u32)) -> (u32, u32) {
    stage
}

/// Height of one row of the least tiles with their names.
fn least_row() -> f32 {
    (least_tile() / ASPECT).floor() + RING + CAPTION
}

/// The box the tiles of a call stacked over the chat get in a window of `window` whose room
/// pane is `pane` wide: the card's content width, and the card's share of the height less its
/// title. A window too low for that has the height of one row of the least tiles, which the
/// user gets by opening the card [`stacked_short`] folds. The height is in whole steps.
#[must_use]
pub fn stacked_box(window: (f32, f32), pane: f32) -> (u32, u32) {
    // The room's column: the pane less its padding and the strip of the timeline's
    // scrollbar, never wider than the column the messages read in. The card's padding is
    // inside it.
    let column = (pane - 2.0 * space::l() - size::GUTTER).min(size::reading());
    let width = (column - 2.0 * space::l()).max(0.0).floor();
    // Floored to a step before the least row's height, which a step down would cut.
    let high = ((stacked_share(window) / STEP_WIDE).floor() * STEP_WIDE).max(least_row().ceil());
    (width as u32, high.max(0.0) as u32)
}

/// The height between the room's bar and the composer in a window of `window`, which the
/// stacked card and the chat under it share.
fn stacked_between(window: (f32, f32)) -> f32 {
    window.1 - stacked_above() - CHAT_BAR - crate::theme::gap_under_call_card()
}

/// The height from the card's top to the rule over the composer in a window of `window`: the
/// card and the messages under it, with the gap under the card and the line of who is typing,
/// which read as part of the messages.
fn stacked_pane(window: (f32, f32)) -> f32 {
    stacked_between(window) + crate::theme::gap_under_call_card() + size::typing_line()
}

/// The height the messages under a stacked card keep at least in a window of `window`, from
/// the card's foot to the rule over the composer: a share of [`stacked_pane`], and never less
/// than `CHAT_KEPT`. With the card's controls taken from the chat, a window of 760 by 700
/// kept about 100 pixels of messages.
fn stacked_chat(window: (f32, f32)) -> f32 {
    (stacked_pane(window) * CHAT_SHARE).max(CHAT_KEPT)
}

/// Share of the height between the room's bar and the composer the chat under a stacked card
/// keeps at least. The card has the rest: while it is open the video comes first, and the
/// chat is a click away by folding it or by theater mode.
pub const CHAT_SHARE: f32 = 0.3;

/// Least height of the chat under a stacked card, about three messages.
const CHAT_KEPT: f32 = 160.0;

/// The height the stacked card leaves its tiles in a window of `window`: all the chat does
/// not keep, less the card's title and its row of controls with the gap over it.
fn stacked_share(window: (f32, f32)) -> f32 {
    stacked_pane(window)
        - stacked_chat(window)
        - stacked_chrome(window.0)
        - space::m()
        - controls_high()
}

/// Whether a window of `window` is too low for the stacked card's tiles beside the chat: its
/// share is less than a row of thumbnails. The card starts folded there, and the chat has the
/// pane; one click opens it.
#[must_use]
pub fn stacked_short(window: (f32, f32)) -> bool {
    // The controls' row counts here: it comes out of the chat's part, and in a low window
    // the chat kept a message and a half beside an open card.
    // The card needs a row of thumbnails with their names, or it starts folded: at 900 by
    // 600 the people were tiles of 75 by 40 with their names cut, and the chat under the
    // card kept a message and a half. The share has the controls' row taken out already.
    stacked_share(window) < size::thumb_h() + RING + CAPTION + space::l()
}

/// The sizes of a call stacked over the chat, in the box `stage` of [`stacked_box`], with
/// `tiles` people's tiles and a `large` one or not: a shared screen or the tile the user
/// clicked.
///
/// Without a large tile the people are the grid of the largest tiles that fit the box. With
/// one, the people stand beside it or in rows under it, whichever leaves them larger tiles
/// while the large tile is at least twice as wide; the large tile then takes the rest of the
/// box. A shared screen in a small card was once a thumbnail beside people of its size.
#[must_use]
pub fn stacked(stage: (u32, u32), tiles: usize, large: bool) -> Stage {
    let (width, height) = (stage.0 as f32, stage.1 as f32);
    let tiles = tiles.max(1);
    let least = least_tile();
    let row = |w: f32| (w / ASPECT).floor() + RING + CAPTION;
    let rows_high = |w: f32, rows: f32| rows * row(w) + (rows - 1.0) * space::m();
    let rows_wide = |w: f32, per_row: f32| per_row * (w + RING) + (per_row - 1.0) * space::s();
    if !large {
        let fit = |per_row: usize| {
            let rows = tiles.div_ceil(per_row) as f32;
            let by_width = (width - (per_row as f32 - 1.0) * space::s()) / per_row as f32 - RING;
            let by_height = ((height - (rows - 1.0) * space::m()) / rows - RING - CAPTION) * ASPECT;
            by_width.min(by_height).min(TILE_MAX)
        };
        let largest = (1..=tiles).map(fit).fold(0.0_f32, f32::max);
        // Fewer rows where their tiles are hardly smaller: the card is lower and the chat
        // keeps more. Two rows of tiles a pixel larger than one row left a tile alone under
        // the others. Of as many rows, the larger tiles: four tiles three to a row left the
        // fourth alone under tiles smaller than two to a row gave.
        let per_row = fewest_rows(tiles, tiles, &fit, largest);
        let mut best = (fit(per_row), per_row);
        // A box too low for the least tiles keeps them as many to a row as its width takes:
        // the card grows past its share in rows, never past the pane's edge.
        if best.0 < least {
            let fits = ((width + space::s()) / (least + RING + space::s())).floor() as usize;
            best.1 = fits.clamp(1, tiles);
        }
        let w = best.0.max(least).floor();
        return Stage {
            screen: (size::screen_w(), size::screen_h()),
            tile: (w, (w / ASPECT).floor()),
            per_row: best.1,
            beside: false,
            together: false,
            chips: false,
        };
    }
    let least = people_least();
    // The large tile's width for people of width `w`, `per_row` to a row, beside it or under
    // it; `None` where they do not fit the box.
    let large_for = |w: f32, per_row: usize, beside: bool| -> Option<f32> {
        let rows = tiles.div_ceil(per_row) as f32;
        let (wide, high) = (rows_wide(w, per_row as f32), rows_high(w, rows));
        if wide > width || high > height {
            return None;
        }
        let large = if beside {
            (width - RING - space::l() - wide).min((height - RING - CAPTION) * ASPECT)
        } else {
            let left = height - high - space::m() - RING - CAPTION;
            (width - RING).min(left * ASPECT)
        };
        Some(large.floor())
    };
    // Each arrangement gives the people the largest tiles that keep the large tile large
    // enough. People up to a size that reads well come first; past it, the larger large tile
    // wins, and the people grow as far as that leaves them room.
    let enough = size::thumb_w() * ENOUGH;
    let mut best: Option<(f32, f32, usize, bool)> = None;
    // Whether the best so far fills the large tile's height and has full rows.
    let mut best_rank = (false, false);
    for beside in [true, false] {
        let most = tiles.min(MAX_PER_ROW);
        for per_row in 1..=if beside { most } else { tiles } {
            // Full rows only, beside the large tile and under it.
            if !full_rows(tiles, per_row) {
                continue;
            }
            let mut w = width.min(TILE_MAX).floor();
            while w >= least {
                if large_for(w, per_row, beside).is_some_and(|large| large >= w * LARGE_OVER) {
                    break;
                }
                w -= 1.0;
            }
            if w < least {
                continue;
            }
            let kept = w.min(enough).floor();
            let Some(large) = large_for(kept, per_row, beside) else {
                continue;
            };
            // People about as large either way: the larger large tile wins. Three people
            // in one row three pixels wider than in two rows took 60 pixels off the tile the
            // user clicked, and left a band of the card empty under the row.
            // About as large either way, rows that stand as high as the large tile beside
            // them win first, then rows without a gap: one row of three people beside a tile
            // twice their height left a band of the card empty under them, and two to a row
            // beside a screen left the third person alone under the other two in a narrow
            // card, where one row under the screen keeps them together at the same size.
            let rank = (
                !beside
                    || rows_high(kept, tiles.div_ceil(per_row) as f32)
                        >= FILLS * ((large / ASPECT).floor() + RING + CAPTION),
                tiles <= per_row || tiles.is_multiple_of(per_row),
            );
            let better = best.is_none_or(|(bw, bl, ..)| {
                let bw = bw.min(enough).floor();
                if kept >= bw * CLOSE && bw >= kept * CLOSE {
                    if rank == best_rank {
                        large > bl
                    } else {
                        rank > best_rank
                    }
                } else {
                    kept > bw
                }
            });
            if better {
                // The people grow while the large tile keeps its size.
                let mut grown = kept;
                while grown < w
                    && large_for(grown + 1.0, per_row, beside).is_some_and(|l| l >= large)
                {
                    grown += 1.0;
                }
                best = Some((grown, large, per_row, beside));
                best_rank = rank;
            }
        }
    }
    // A box too low for people that wide keeps the large tile and has the people as name
    // chips beside it or under it: a strip of tiles 64 px wide showed no face, and kept the
    // screen at 128 px. Only fall back to chips when readable people tiles do not fit at all.
    if best.is_none()
        && let Some(chips) = chips(width, height, tiles)
    {
        return chips;
    }
    // A box too small for that has the large tile as one of the grid, at the people's size:
    // a large tile as wide as the card over a row of people ran far past the card's share
    // and pushed the composer out of the window.
    let Some((w, screen, per_row, beside)) = best else {
        return Stage {
            together: true,
            ..stacked(together_box(stage), tiles + 1, false)
        };
    };
    Stage {
        screen: (screen, (screen / ASPECT).floor()),
        tile: (w, (w / ASPECT).floor()),
        per_row,
        beside,
        together: false,
        chips: false,
    }
}

/// People's tiles narrower than this beside or under a large tile are name chips instead.
const CHIP_AT: f32 = 110.0;

/// The sizes with the `tiles` people as name chips in a box `width` by `height`, beside
/// the large tile in one column or under it in rows, whichever leaves the large tile wider.
/// The large tile is as large as the rest of the box allows. `None` where it would be no
/// larger than two of the least tiles.
fn chips(width: f32, height: f32, tiles: usize) -> Option<Stage> {
    let (chip_h, gap) = (crate::theme::chip_h(), space::s());
    let (most, least) = (crate::theme::chip_most(), crate::theme::chip_least());
    let n = tiles.max(1);
    // Beside: one column of chips as wide as a chip gets, the large tile as high as the box.
    let column = n as f32 * chip_h + (n as f32 - 1.0) * gap;
    let beside = (column <= height - RING - CAPTION).then(|| {
        (width - RING - space::l() - most)
            .min((height - RING - CAPTION) * ASPECT)
            .floor()
    });
    // Under: rows of chips that share the width, as many to a row as keep their least width.
    let per_row = (((width + gap) / (least + gap)).floor().max(1.0) as usize).min(n);
    let rows = n.div_ceil(per_row) as f32;
    let strip = rows * chip_h + (rows - 1.0) * gap;
    let under = (width - RING)
        .min((height - strip - space::m() - RING - CAPTION) * ASPECT)
        .floor();
    let shared = ((width - (per_row as f32 - 1.0) * gap) / per_row as f32)
        .min(most)
        .floor();
    let (large, beside, per_row, chip_w) = match beside {
        Some(large) if large >= under => (large, true, 1, most),
        _ => (under, false, per_row, shared),
    };
    (large >= least_tile() * LARGE_OVER).then(|| Stage {
        screen: (large, (large / ASPECT).floor()),
        tile: (chip_w, chip_h),
        per_row,
        beside,
        together: false,
        chips: true,
    })
}

/// How much larger the people's tiles in rows under a shared screen must be than in one row:
/// rows only a few pixels larger stood in the card's left half and left its right half empty.
/// In theater mode, how close to the largest tiles a way to set the people is, at least, to
/// be taken for its full rows or its fewer rows.
const ROWS_GAIN: f32 = 1.25;

/// How high the people beside a large tile stand, at least, as a share of the large tile, for
/// their rows to count as filling its height.
const FILLS: f32 = 0.75;

/// The sizes in theater mode. A large tile, a shared screen or the tile the user clicked, is as
/// high as `stage` allows and the `tiles` others stand beside it in the width it leaves: a
/// theater box is much wider than high, and a row under the large tile took its height.
/// Without a large tile it is the grid of [`layout`].
///
/// Each way to set the people in rows gives them tiles as large as the height allows, as long
/// as the large tile stays `LARGE_OVER` times as wide; the large tile takes the width they
/// leave, up to the height. Of the ways whose tiles are within `ROWS_GAIN` of the largest,
/// one whose rows fill the large tile's height wins, then one with full rows, then the one
/// with the fewest rows. A screen as wide as the box less two thumbnails left three people a
/// narrow column spread over a height they did not fill. Three people in one row beside a
/// screen twice their height left a band of the card empty under them: two rows fill it,
/// the third person in the middle under the other two.
#[must_use]
pub fn theater(stage: (u32, u32), tiles: usize, large: bool) -> Stage {
    if !large {
        return layout(stage, tiles, false);
    }
    let (width, height) = (stage.0 as f32, stage.1 as f32);
    let tiles = tiles.max(1);
    // The widest the large tile gets: as high as the box.
    let screen_most = ((height - RING - CAPTION) * ASPECT)
        .max(size::screen_w())
        .floor();
    // (people's width, people to a row, rows, the large tile's width)
    let ways: Vec<(f32, usize, usize, f32)> = (1..=MAX_PER_ROW.min(tiles))
        .map(|per_row| {
            let (per, rows) = (per_row as f32, tiles.div_ceil(per_row));
            let fill =
                (((height - (rows as f32 - 1.0) * space::m()) / rows as f32 - RING - CAPTION)
                    * ASPECT)
                    .min(TILE_MAX);
            // The width the large tile and the people share.
            let room = width - RING - space::l() - per * RING - (per - 1.0) * space::s();
            let w = fill
                .min((room / (per + LARGE_OVER)).max((room - screen_most) / per))
                .min(screen_most / LARGE_OVER)
                .floor();
            (w, per_row, rows, screen_most.min(room - per * w).floor())
        })
        // Full rows only: two people over a third alone in the middle under them stood
        // between the columns, and under the first column the third left a hole.
        .filter(|&(_, per_row, _, _)| full_rows(tiles, per_row))
        .collect();
    let largest = ways.iter().map(|w| w.0).fold(0.0_f32, f32::max);
    let full = |&(_, per_row, rows, _): &(f32, usize, usize, f32)| {
        rows == 1 || tiles.is_multiple_of(per_row)
    };
    // Whether the people's rows stand about as high as the large tile beside them.
    let fills = |&(w, _, rows, screen): &(f32, usize, usize, f32)| {
        let rows = rows as f32;
        let people = rows * ((w / ASPECT).floor() + RING + CAPTION) + (rows - 1.0) * space::m();
        people >= FILLS * ((screen / ASPECT).floor() + RING + CAPTION)
    };
    let (tile_w, per_row, _, screen_w) = ways
        .iter()
        // Rows as high as the large tile count though their tiles are smaller, while they
        // stay wider than `CHIP_AT`: one row of people half the screen's height beside it
        // left a band of the card empty over them and under them.
        .filter(|w| w.0 * ROWS_GAIN >= largest || (fills(w) && w.0 >= CHIP_AT))
        .min_by(|a, b| {
            fills(b)
                .cmp(&fills(a))
                .then(full(b).cmp(&full(a)))
                .then(a.2.cmp(&b.2))
                .then(b.0.total_cmp(&a.0))
        })
        .copied()
        .unwrap_or((space::none(), 1, 1, screen_most));
    let tile_w = tile_w.max(size::thumb_w() / 2.0).floor();
    Stage {
        screen: (screen_w, (screen_w / ASPECT).floor()),
        tile: (tile_w, (tile_w / ASPECT).floor()),
        per_row,
        beside: true,
        together: false,
        chips: false,
    }
}

/// The widths of a shared screen and of the `tiles` people in one row under it that are as
/// wide as each other and fill `height`, where the row under a screen of `screen_w` has
/// only the height `left` for tiles that would be `in_row` wide. `None` where the row
/// fills the screen's width already, or where people that wide would be larger than a tile
/// gets or than half the screen.
fn balanced(
    height: f32,
    screen_w: f32,
    tiles: usize,
    left: f32,
    in_row: f32,
) -> Option<(f32, f32)> {
    if tiles < 2 || left >= in_row / ASPECT {
        return None;
    }
    let n = tiles as f32;
    let gaps = (n - 1.0) * space::s();
    // The screen's and the row's pictures, each as high as its width allows, fill what the
    // captions, the rings and the gap between the two leave.
    let free = (height - 2.0 * (RING + CAPTION) - space::m()) * ASPECT;
    let wide = ((free + RING - (RING - gaps) / n) / (1.0 + 1.0 / n)).floor();
    let tile = ((wide + RING - gaps) / n - RING).floor();
    (wide < screen_w
        && wide >= size::screen_w()
        && tile >= size::thumb_w()
        && tile <= TILE_MAX
        && tile <= wide / 2.0)
        .then_some((wide, tile))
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
            if !full_rows(tiles, per_row) {
                continue;
            }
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
                together: false,
                chips: false,
            };
        }
        // A row the height keeps narrower than the screen: the screen gives up width until
        // the row under it is as wide. The two blocks share their edges, and the people grow
        // more than the screen shrinks. At 2560 by 1440 the screen ran the card's width over
        // a row that ended 160 pixels short at each side.
        if let Some((screen_w, thumb_w)) = balanced(height, screen_w, tiles, left, in_row) {
            return Stage {
                screen: (screen_w, (screen_w / ASPECT).floor()),
                tile: (thumb_w, (thumb_w / ASPECT).floor()),
                per_row: tiles,
                beside: false,
                together: false,
                chips: false,
            };
        }
        return Stage {
            screen: (screen_w.floor(), screen_h),
            tile: (thumb_w, thumb_h),
            per_row: fit.max(size::THUMBS_PER_ROW),
            beside: false,
            together: false,
            chips: false,
        };
    }
    let fit = |per_row: usize| {
        let rows = tiles.div_ceil(per_row) as f32;
        let by_width = (width - (per_row as f32 - 1.0) * space::s()) / per_row as f32 - RING;
        let by_height = ((height - (rows - 1.0) * space::m()) / rows - RING - CAPTION) * ASPECT;
        by_width.min(by_height).min(TILE_MAX)
    };
    let most = tiles.min(MAX_PER_ROW);
    let largest = (1..=most).map(fit).fold(0.0_f32, f32::max);
    // Fewer rows where their tiles are hardly smaller, as over the chat: three people one
    // under the other, a few pixels larger than two to a row, filled the column's left half
    // and left its right half empty.
    let per_row = fewest_rows(tiles, most, &fit, largest);
    let best = (fit(per_row), per_row);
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
        together: false,
        chips: false,
    }
}

/// Of the ways to set `tiles` tiles up to `most` to a row whose tiles `fit` makes within
/// `FEWER_ROWS` of `largest`, the one with the fewest rows, and of those the largest tiles.
fn fewest_rows(tiles: usize, most: usize, fit: &dyn Fn(usize) -> f32, largest: f32) -> usize {
    (1..=most)
        .filter(|&per_row| fit(per_row) >= largest * FEWER_ROWS)
        .min_by(|&a, &b| {
            tiles
                .div_ceil(a)
                .cmp(&tiles.div_ceil(b))
                .then(fit(b).total_cmp(&fit(a)))
        })
        .unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The width and height the people of `s` take, `tiles` of them.
    fn people(s: &Stage, tiles: usize) -> (f32, f32) {
        let rows = tiles.div_ceil(s.per_row) as f32;
        let per_row = s.per_row.min(tiles) as f32;
        if s.chips {
            (
                per_row * s.tile.0 + (per_row - 1.0) * space::s(),
                rows * s.tile.1 + (rows - 1.0) * space::s(),
            )
        } else {
            (
                per_row * (s.tile.0 + RING) + (per_row - 1.0) * space::s(),
                rows * (s.tile.1 + RING + CAPTION) + (rows - 1.0) * space::m(),
            )
        }
    }

    const WINDOWS: [(f32, f32); 7] = [
        (628.0, 480.0),
        (720.0, 560.0),
        (760.0, 700.0),
        (900.0, 600.0),
        (1100.0, 700.0),
        (1280.0, 800.0),
        (1340.0, 1000.0),
    ];

    /// The room pane of a window, with the room list beside it.
    fn pane(window: (f32, f32)) -> f32 {
        window.0 - size::sidebar() - size::room_list()
    }

    #[test]
    fn a_stacked_card_keeps_its_tiles_inside_its_box() {
        for window in WINDOWS {
            let stage = stacked_box(window, pane(window));
            let (width, height) = (stage.0 as f32, stage.1 as f32);
            for tiles in 1..=8 {
                for large in [false, true] {
                    let s = stacked(stage, tiles, large);
                    let what = format!("{window:?} {tiles} {large}: {s:?} in {stage:?}");
                    assert!(s.tile.0 >= least_tile(), "{what}");
                    // A large tile that does not fit is one more tile of the grid.
                    let together = s.together;
                    assert!(!together || large, "{what}");
                    let (wide, high) = people(&s, tiles + usize::from(together));
                    if !large || together {
                        assert!(wide <= width + 1.0, "{what}");
                        // A grid of equal tiles has its own, higher box.
                        let height = if together {
                            together_box(stage).1 as f32
                        } else {
                            height
                        };
                        if s.tile.0 > least_tile() {
                            assert!(high <= height + 1.0, "{what}");
                        }
                        continue;
                    }
                    let screen_high = s.screen.1 + RING + CAPTION;
                    if s.beside {
                        assert!(
                            s.screen.0 + RING + space::l() + wide <= width + 1.0,
                            "{what}"
                        );
                        assert!(screen_high.max(high) <= height + 1.0, "{what}");
                    } else if s.tile.0 > least_tile() {
                        assert!(s.screen.0 + RING <= width + 1.0, "{what}");
                        assert!(screen_high + space::m() + high <= height + 1.0, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_stacked_large_tile_never_runs_past_the_box() {
        // 720 by 560 gave a screen as wide as the card over a row of people: twice the box's
        // height, and the composer was pushed out of the window.
        for window in WINDOWS {
            let stage = stacked_box(window, pane(window));
            for tiles in 1..=6 {
                let s = stacked(stage, tiles, true);
                if s.together {
                    continue;
                }
                let high = if s.beside {
                    s.screen.1 + RING + CAPTION
                } else {
                    s.screen.1 + RING + CAPTION + space::m() + people(&s, tiles).1
                };
                assert!(
                    high <= stage.1 as f32 + 1.0,
                    "{window:?} {tiles}: {s:?} in {stage:?}"
                );
            }
        }
        let window = (720.0, 560.0);
        assert!(stacked(stacked_box(window, pane(window)), 4, true).together);
    }

    #[test]
    fn a_clicked_tile_takes_the_room_people_hardly_need() {
        // Three people in one row a few pixels wider than in two rows left the clicked tile
        // hardly larger than them.
        // Since every row is full, the three stand in one row beside it, and the box's
        // height, not the people, sets how wide it is.
        let window = (1100.0, 700.0);
        let s = stacked(stacked_box(window, pane(window)), 3, true);
        assert!(s.screen.0 >= LARGE_OVER * s.tile.0, "{s:?}");
        assert_eq!(s.per_row, 3, "{s:?}");
    }

    #[test]
    fn a_stacked_screen_is_larger_than_the_people() {
        for window in WINDOWS {
            let stage = stacked_box(window, pane(window));
            for tiles in 1..=6 {
                let s = stacked(stage, tiles, true);
                // Together, the screen is one tile of the grid, as large as the people; with
                // chips, `s.tile` is a name chip width rather than a video tile.
                if !s.together && !s.chips && s.tile.0 > least_tile() {
                    assert!(
                        s.screen.0 >= LARGE_OVER * s.tile.0,
                        "{window:?} {tiles}: {s:?} in {stage:?}"
                    );
                }
            }
        }
        // In a window of 1100 by 700 the screen is about 300 pixels wide: with the card held
        // to three fifths of the height it was 177, too small to read a shared screen.
        let window = (1100.0, 700.0);
        let s = stacked(stacked_box(window, pane(window)), 4, true);
        assert!(s.screen.0 >= 2.5 * size::thumb_w(), "{s:?}");
    }

    #[test]
    fn a_stacked_card_leaves_the_chat_its_share() {
        for window in WINDOWS {
            let stage = stacked_box(window, pane(window));
            let pane = stacked_pane(window);
            let card = stage.1 as f32 + stacked_chrome(window.0) + space::m() + controls_high();
            if !stacked_short(window) {
                // The messages keep 30% and 160 pixels at least.
                let chat = pane - card;
                assert!(
                    chat + 1.0 >= (pane * CHAT_SHARE).max(CHAT_KEPT),
                    "{window:?}: {stage:?}"
                );
            }
        }
        assert!(stacked_short((628.0, 480.0)));
        assert!(stacked_short((900.0, 600.0)));
        assert!(!stacked_short((1024.0, 640.0)));
        assert!(!stacked_short((1100.0, 700.0)));
    }

    #[test]
    fn beside_the_chat_the_call_takes_width_while_its_tiles_grow_into_the_height() {
        for window in [(1360.0, 800.0), (1600.0, 900.0), (1920.0, 1080.0)] {
            for tiles in 1..=6 {
                for large in [false, true] {
                    let split = beside_split(window, bare_pane(window.0), tiles, large);
                    let s = layout(split.stage, tiles, large);
                    let what = format!("{window:?} {tiles} {large}: {split:?} {s:?}");
                    assert!(split.chat as f32 >= chat_least(), "{what}");
                    assert!(split.chat as f32 <= size::chat_side(), "{what}");
                    assert!(
                        split.stage.0 as f32 <= split.card as f32 - 2.0 * space::l(),
                        "{what}"
                    );
                    if (split.chat as f32) < size::chat_side() {
                        assert!(
                            used_height(&s, tiles, large) <= split.stage.1 as f32,
                            "{what}"
                        );
                    }
                }
            }
        }
        // A shared screen as wide as the call's column left a band under the people at
        // 1600 by 900: the column grows into it.
        assert!(
            (beside_split((1600.0, 900.0), bare_pane(1600.0), 3, true).chat as f32)
                < size::chat_side()
        );
    }

    #[test]
    fn theater_mode_needs_a_window_with_room_for_it() {
        assert!(!theater_fits((628.0, 480.0)));
        assert!(theater_fits((1280.0, 800.0)));
        assert!(!theater_chat_fits((900.0, 600.0)));
        assert!(theater_chat_fits((1280.0, 800.0)));
    }

    #[test]
    fn a_small_window_stacks_and_a_wide_one_puts_the_chat_beside() {
        assert!(!beside(1100.0));
        assert!(beside(size::CALL_WIDE));
    }

    #[test]
    fn beside_the_chat_the_tiles_keep_to_a_pane_a_side_panel_narrowed() {
        for window in [(1920.0, 1080.0), (2400.0, 1300.0), (2560.0, 1440.0)] {
            let pane = bare_pane(window.0) - crate::theme::dock_for(window.0);
            for tiles in 1..=6 {
                for large in [false, true] {
                    let split = beside_split(window, pane, tiles, large);
                    let s = layout(split.stage, tiles, large);
                    let what = format!("{window:?} {tiles} {large}: {split:?} {s:?}");
                    // The card, the rule, the chat and the gaps fit the pane.
                    let row = split.card as f32 + 2.0 * space::l() + size::RULE + split.chat as f32;
                    assert!(row <= pane - 2.0 * space::l() + 1.0, "{what}");
                    // The tiles' box is the card's, less its padding.
                    assert!(
                        split.stage.0 as f32 <= split.card as f32 - 2.0 * space::l(),
                        "{what}"
                    );
                }
            }
        }
    }

    #[test]
    fn theater_gives_the_call_more_than_the_wide_window_and_the_chat_its_share() {
        let window = (1600.0, 900.0);
        let wide = stage_box(window, bare_pane(window.0));
        let theater = theater_box(window, 0.0, true);
        let alone = theater_box(window, 0.0, false);
        assert!(theater.0 > wide.0, "{theater:?} {wide:?}");
        assert!(alone.1 > theater.1, "{alone:?} {theater:?}");
        assert!(
            900.0 - theater_around(theater_labels(window, true)) - theater.1 as f32 >= THEATER_CHAT
        );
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
        let wide = layout(stage_box(window, bare_pane(window.0)), 3, true);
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
        assert_eq!(
            stage_box((1693.0, 880.0), bare_pane(1693.0)),
            stage_box((1696.0, 890.0), bare_pane(1696.0))
        );
        assert_ne!(
            stage_box((1693.0, 900.0), bare_pane(1693.0)),
            stage_box((1773.0, 900.0), bare_pane(1773.0))
        );
    }

    #[test]
    fn tiles_fit_their_box_and_beat_the_stacked_size() {
        let stage = stage_box((1920.0, 1080.0), bare_pane(1920.0));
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
        let stage = stage_box((1920.0, 1080.0), bare_pane(1920.0));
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
        // A card with no height to spare: the screen gives up width until the row of people
        // under it is as wide as it, and the people are never smaller than thumbnails.
        let tight = layout((800, 400), 3, true);
        assert!(tight.tile.0 >= size::thumb_w(), "{tight:?}");
        assert!(tight.screen.0 < 800.0 - RING, "{tight:?}");
        let (row, _) = people(&tight, 3);
        let screen = tight.screen.0 + RING;
        assert!(
            (row - screen).abs() <= 4.0,
            "{tight:?}: row {row}, screen {screen}"
        );
        let high = tight.screen.1 + RING + CAPTION + space::m() + tight.tile.1 + RING + CAPTION;
        assert!(high <= 400.0, "{tight:?}: {high}");
    }
}
