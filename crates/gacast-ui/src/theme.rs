//! The only place for colors, spacing, radii, type sizes and fixed sizes.
//!
//! Views never write a color or a size literal. They read a token from here, or
//! a color field of the schnellui [`Theme`] the window runs under.
//! A test fails when a view file contains a numeric or color literal.
//!
//! The tokens are not constants. They are fields of a [`Layout`], and `space::s()`,
//! `text::body()` and `size::row()` read the layout the window shows now. A [`Layout`] is a
//! colour set plus the spacing, type and fixed sizes, and [`LayoutId`] names the built-in ones.
//! The [`crate::Ui`] installs its layout for the thread it lives on, so a view reads it the way
//! it reads the theme, without a handle. Switching the layout rebuilds the window.

use std::cell::RefCell;

use schnellui::ThemeMode;
use schnellui::scene::Color;
use schnellui::widgets::{
    ComponentInteractions, InteractionStates, InteractionStyle, Shape, SpotlightStyle, Theme,
};

/// Ultramarine on a dark page, lightened only as far as it must be: it is link text on the
/// dark surface (4.5:1) and the fill under the dark ink of a filled button. A paler blue made
/// the filled buttons and the unread pills look washed out.
pub const ACCENT_DARK: Color = Color::rgb(0x7A, 0x8B, 0xFF);
/// Ultramarine on a light page. The accent is blue so it never sits next to the green and red
/// that say whether something is encrypted or verified and get mistaken for one of them.
pub const ACCENT_LIGHT: Color = Color::rgb(0x1B, 0x3B, 0xCB);

/// The fill of the hang-up button in every layout: a saturated red that white reads on at
/// 5.7 to 1. Made from a dark layout's light attention color, the fill came out maroon and
/// looked disabled.
pub const HANG_UP: Color = Color::rgb(0xC6, 0x28, 0x28);
/// The ground behind a picture that fills the window: the black of the bars a picture of
/// another shape gets, so the bars and the ground are one.
pub const STAGE: Color = Color::rgb(0x00, 0x00, 0x00);
/// Dark modules of a QR code. Both palettes use the pair below: a scanner
/// reads dark modules on a light ground, so the code does not follow the
/// window into dark mode. The ink is the light palette's text color.
pub const QR_INK: Color = Color::rgb(0x10, 0x15, 0x28);
/// The light ground and quiet zone of a QR code: the light palette's surface.
pub const QR_PAPER: Color = Color::rgb(0xFF, 0xFF, 0xFF);

/// What a dialog lays over a dark window: black. A scrim in the text color would lighten a
/// dark window. Strong enough that its bright parts, a video tile or a filled button, drop
/// well under the dialog. The views take [`scrim`], which picks by the theme. At 77% the
/// words behind a dialog still read about as clearly as the dialog's own, whose navy card is
/// close to the dimmed page; at 85% they recede and the card's edge stands out.
pub const SCRIM: Color = Color::rgba(0x00, 0x00, 0x00, 0xD8);
/// What a dialog lays over a light window: the rail's own ink, so the page behind turns a dim
/// blue-grey and the rail stays as dark as it was. A lighter navy lifted the rail, which then
/// looked lit behind the dialog. The renderer mixes in linear light, where 88% leaves a white
/// page at about two fifths of its brightness. At 83% the messages behind a short dialog still
/// read as clearly as the dialog's own words and pulled the eye away from it.
const SCRIM_LIGHT: Color = Color::rgba(0x08, 0x0B, 0x19, 0xE0);

/// Whether `t` is light text on a dark ground.
#[must_use]
pub fn is_dark(t: &Theme) -> bool {
    let sum = |c: Color| u16::from(c.r) + u16::from(c.g) + u16::from(c.b);
    sum(t.text) > sum(t.page)
}

/// The height of a tall form's loading body in a window `window_h` high: the form's height
/// less the air over and under it, so the dialog opens at the size it keeps.
#[must_use]
pub fn loading_body(window_h: f32) -> f32 {
    (room_form_height(window_h) - 2.0 * space::m()).max(size::status_line())
}

/// How far a button beside a person's large avatar stands down, so it sits on the avatar's
/// middle with its top fixed.
#[must_use]
pub fn beside_avatar_drop() -> f32 {
    ((size::PERSON_AVATAR - size::field()) / 2.0).max(space::none())
}

/// The ink of a glyph whose button is switched off: halfway from the muted text to the
/// ground, as the toolkit pales the label of a switched-off button.
#[must_use]
pub fn off_ink(t: &Theme) -> Color {
    let mid = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
    Color::rgb(
        mid(t.text_muted.r, t.surface.r),
        mid(t.text_muted.g, t.surface.g),
        mid(t.text_muted.b, t.surface.b),
    )
}

/// What lies over a list whose rows answer the last search while the next one runs: the
/// page's own color, two thirds strong, so the old rows read as on their way out.
#[must_use]
pub fn stale_veil(t: &Theme) -> Color {
    Color {
        a: STALE_VEIL,
        ..t.page
    }
}
const STALE_VEIL: u8 = 0xAA;

/// What a dialog lays over the whole window behind it, the rail included.
#[must_use]
pub fn scrim(t: &Theme) -> Color {
    if is_dark(t) { SCRIM } else { SCRIM_LIGHT }
}

/// The ground of the room list column. In a dark window it is halfway between the rail and
/// the page, so the columns step up from the rail to the list, the page and the cards. In a
/// light window it is halfway between the page and the white of the cards: a tone of its
/// own, on which the white filter field and a white panel still stand out.
#[must_use]
pub fn list_surface(t: &Theme) -> Color {
    let mid = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
    if !is_dark(t) {
        return Color::rgb(
            mid(t.surface.r, t.page.r),
            mid(t.surface.g, t.page.g),
            mid(t.surface.b, t.page.b),
        );
    }
    let strip = current(|l| l.rail.strip);
    Color::rgb(
        mid(strip.r, t.page.r),
        mid(strip.g, t.page.g),
        mid(strip.b, t.page.b),
    )
}

/// The ink for text on `fill`, a pill or a badge in any color: the dark ink or white,
/// whichever reads better.
#[must_use]
pub fn ink_on(fill: Color) -> Color {
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    if schnellui::widgets::contrast_ratio(QR_INK, fill)
        >= schnellui::widgets::contrast_ratio(white, fill)
    {
        QR_INK
    } else {
        white
    }
}

/// A fill made from `accent` that carries small bold text, and the ink for that text. An
/// accent that white reads on is used as it is. A pale accent keeps the dark ink only when the
/// pair reaches 7:1, because thin dark digits on a mid tone look washed out at 12px. Any other
/// accent is deepened, its strongest channel kept, until white reads on it at 4.5:1.
#[must_use]
pub fn strong_fill(accent: Color) -> (Color, Color) {
    use schnellui::widgets::contrast_ratio;
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    if contrast_ratio(white, accent) >= 4.5 {
        return (accent, white);
    }
    if contrast_ratio(QR_INK, accent) >= 7.0 {
        return (accent, QR_INK);
    }
    white_ink_fill(accent)
}

/// `color` darkened, its strongest channel kept, until white reads on it at 4.5 to 1, with
/// white as the ink: a saturated fill in a dark layout too, where a light tint with dark ink
/// looked softer than the buttons around it. The hang-up button has it.
#[must_use]
pub fn white_ink_fill(accent: Color) -> (Color, Color) {
    use schnellui::widgets::contrast_ratio;
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    if contrast_ratio(white, accent) >= 4.5 {
        return (accent, white);
    }
    let top = accent.r.max(accent.g).max(accent.b);
    let mut percent = 96_u16;
    loop {
        let scale = |c: u8| {
            if c == top && percent >= 40 {
                c
            } else {
                (u16::from(c) * percent.min(100) / 100) as u8
            }
        };
        let fill = Color::rgb(scale(accent.r), scale(accent.g), scale(accent.b));
        if contrast_ratio(white, fill) >= 4.5 || percent <= 4 {
            return (fill, white);
        }
        percent -= 4;
    }
}

/// The amber of a caution: advice to be careful, such as keeping an exported file safe or
/// a room without encryption. Red stays for what failed, an identity that changed and what
/// takes something away, so the user tells "something broke" from "take care". 5.5:1 or
/// more on the cards, the muted surface and the caution's own tint in every layout.
#[must_use]
pub fn caution(t: &Theme) -> Color {
    if !is_dark(t) {
        Color::rgb(0x7A, 0x4F, 0x00)
    } else if t.page == Color::rgb(0x00, 0x00, 0x00) {
        Color::rgb(0xFF, 0xD4, 0x79)
    } else if t.page.r > t.page.b {
        Color::rgb(0xE8, 0xC4, 0x6A)
    } else {
        Color::rgb(0xE6, 0xB4, 0x50)
    }
}

/// `t` with the caution's amber in place of the attention red, for a view that draws a
/// warning with the attention color: the same box, mark and tint, in amber.
#[must_use]
pub fn cautioned(t: &Theme) -> Theme {
    Theme {
        attention: caution(t),
        ..*t
    }
}

/// Fill and words of a member badge, "Verified" or "Identity changed": a thin tint of
/// `accent` on `ground` with the words in `accent`, stepped toward the text color until they
/// read at `MARK_INK` on the tint. Both marks are this kind of pill and differ in hue.
#[must_use]
pub fn mark_tint(t: &Theme, accent: Color, ground: Color) -> (Color, Color) {
    use schnellui::widgets::contrast_ratio;
    let alpha = if is_dark(t) {
        MARK_TINT_DARK
    } else {
        MARK_TINT
    };
    // A dark layout's attention color is a light salmon, whose thin tint over the blue
    // ground read as a dull mauve. There the fill is the hang-up red, laid thicker, as on a
    // muted call control, so the warning keeps its red.
    let fill = if is_dark(t) && accent == t.attention {
        laid_over(
            Color::rgba(HANG_UP.r, HANG_UP.g, HANG_UP.b, OFF_TINT_DARK),
            ground,
        )
    } else {
        laid_over(Color::rgba(accent.r, accent.g, accent.b, alpha), ground)
    };
    let steps = 10_u32;
    let toward = |a: u8, b: u8, step: u32| {
        ((u32::from(a) * (steps - step) + u32::from(b) * step) / steps) as u8
    };
    for step in 0..=steps {
        let ink = Color::rgb(
            toward(accent.r, t.text.r, step),
            toward(accent.g, t.text.g, step),
            toward(accent.b, t.text.b, step),
        );
        if contrast_ratio(ink, fill) >= MARK_INK {
            return (fill, ink);
        }
    }
    (fill, t.text)
}

/// How much of the hang-up red the fill of a muted control has in a dark layout, of 255.
const OFF_TINT_DARK: u8 = 0x70;

/// How much of its color the fill of a calm member badge has on a light ground, of 255.
const MARK_TINT: u8 = 0x26;
/// Contrast the words of a tinted mark reach on its tint. The marks are small and bold, so
/// they keep a margin over the 4.5 to 1 of body text: 7 to 1, as small bold letters drawn
/// between pixels measure a good step under their color (6 to 1 measured near 4 to 1).
const MARK_INK: f32 = 7.0;
/// Strength of the edge of a tinted control: its glyph's color at this alpha over its fill.
/// Strong enough for 3:1 on the page, so a muted control's edge is not the weakest of the row.
const TINT_EDGE: u8 = 0xB3;

/// The edge of a tinted control, a call button that is muted or sends the camera: its
/// glyph's color thinned over its fill, so the disc has an edge as the neutral ones have.
#[must_use]
pub fn tint_edge(ink: Color, fill: Color) -> Color {
    laid_over(Color::rgba(ink.r, ink.g, ink.b, TINT_EDGE), fill)
}
/// The same on a dark ground.
const MARK_TINT_DARK: u8 = 0x38;

/// Fill and digits of an unread pill, a filled round answer button and a selected rail entry
/// in the window's palette.
#[must_use]
pub fn badge(t: &Theme) -> (Color, Color) {
    strong_fill(t.accent)
}

/// Fill and ink of the rail's open entry's plate and of the mark on its rim: made from the
/// rail's accent, so they follow the layout like the rest of the rail.
#[must_use]
pub fn rail_badge() -> (Color, Color) {
    strong_fill(current(|l| l.rail.accent))
}

/// Fill and digits of the rail's unread count and of a space's unread dot: a red apart from
/// the accent, with white digits at 4.5:1 or more. In the accent they were the hue of the open
/// entry's plate and bar, and a count beside the open entry read as part of it.
#[must_use]
pub fn rail_unread() -> (Color, Color) {
    white_ink_fill(RAIL_UNREAD)
}
/// See [`rail_unread`].
const RAIL_UNREAD: Color = Color::rgb(0xE5, 0x3E, 0x3E);

/// The least contrast between two panes side by side that keeps them apart with no rule.
/// At 1.07 the room list and the chat of the dark layouts ran into each other.
pub const PANE_STEP: f32 = 1.15;

/// The least contrast between the rail and the room list beside it that keeps them apart with
/// no rule. The rail is a narrow strip, so it needs a clearer step than two panes.
pub const RAIL_STEP: f32 = 1.2;

/// Whether a panel on the muted ground inside a card needs a hairline to stand apart from
/// the card: in a dark layout where the two are close, as in high contrast where both are
/// near black. On a light card the muted ground is step enough.
#[must_use]
pub fn inset_needs_edge(t: &Theme) -> bool {
    is_dark(t) && schnellui::widgets::contrast_ratio(t.surface_muted, t.surface) < INSET_STEP
}

/// The fill of the selected row of a list where the theme's selection is hardly a step off
/// the list's ground, as on high contrast's black: the selection stepped toward the accent
/// until the row's edge reads at 3 to 1 on the list, while the text on it keeps 4.5 to 1.
/// `None` where the selection reads as it is.
#[must_use]
pub fn selected_row_fill(t: &Theme) -> Option<Color> {
    use schnellui::widgets::contrast_ratio;
    let ground = list_surface(t);
    if !is_dark(t) || contrast_ratio(t.selection, ground) >= SELECTION_STEP {
        return None;
    }
    let steps = 20_u32;
    let toward = |a: u8, b: u8, step: u32| {
        ((u32::from(a) * (steps - step) + u32::from(b) * step) / steps) as u8
    };
    let mut best = t.selection;
    for step in 1..=steps {
        let fill = Color::rgb(
            toward(t.selection.r, t.accent.r, step),
            toward(t.selection.g, t.accent.g, step),
            toward(t.selection.b, t.accent.b, step),
        );
        if contrast_ratio(t.text, fill) < 4.5 {
            break;
        }
        best = fill;
        if contrast_ratio(fill, ground) >= SELECTED_ROW_EDGE {
            break;
        }
    }
    Some(best)
}

/// The edge of a selected row in a dark layout whose fill stays under 3 to 1 on the list, as on
/// high contrast's black, where white words on it cap how far it can lift: the outline's
/// grey, so the selection holds without the bar, and the keyboard's accent ring on the row
/// still differs from it by color. `None` where the fill alone reads.
#[must_use]
pub fn selected_row_edge(t: &Theme) -> Option<Color> {
    use schnellui::widgets::contrast_ratio;
    let fill = selected_nav_fill(t);
    // High contrast frames the selected row in its text color: its navy fill was hard to see
    // on the black list. Elsewhere only where the fill had to be lifted: the fill and the
    // accent bar at the row's left edge mark it, as in the light layout, and a dark-only
    // frame made the two layouts show the selection differently.
    if is_high_contrast(t) {
        return Some(t.text);
    }
    (is_dark(t)
        && selected_row_fill(t).is_some()
        && contrast_ratio(fill, list_surface(t)) < SELECTED_ROW_EDGE)
        .then_some(t.outline)
}

/// The least contrast between the selection fill and a dark list that marks the row as it
/// is.
const SELECTION_STEP: f32 = 1.5;

/// The contrast a lifted selection fill reaches against the list: the least for a shape
/// that has to be seen.
const SELECTED_ROW_EDGE: f32 = 3.0;

/// The least contrast between a dark card and a panel inside it that keeps them apart with
/// no hairline.
const INSET_STEP: f32 = 1.25;

/// A level of a meter at its top: levels and marks run from 0 to this.
pub const LEVEL_FULL: f32 = 100.0;

/// No paint at all, for a part that only takes room.
pub const CLEAR: Color = Color::rgba(0x00, 0x00, 0x00, 0x00);

/// The hues avatars without a picture take. Each is mixed into the surface, so the initials
/// keep the text color's contrast in a light and in a dark window.
/// Eight, so neighbours in a list of a few rows seldom share one.
const AVATAR_HUES: [Color; 8] = [
    Color::rgb(0x3B, 0x6F, 0xE0),
    Color::rgb(0x8A, 0x4F, 0xD6),
    Color::rgb(0xD0, 0x4F, 0x8B),
    Color::rgb(0xD9, 0x7A, 0x2B),
    Color::rgb(0x2F, 0x9E, 0x7A),
    Color::rgb(0x2B, 0x97, 0xC4),
    Color::rgb(0x7A, 0x8C, 0x1F),
    Color::rgb(0xB0, 0x6A, 0x4A),
];

/// How much of its hue an avatar's disc has on a light surface, of 100.
const AVATAR_HUE: u16 = 44;
/// The same on a dark surface.
const AVATAR_HUE_DARK: u16 = 48;

/// The hue of `seed` in the palette `t`. A warm palette, one whose page has more red than
/// blue as Night has, pulls every hue part of the way to its accent, so the names and discs
/// are not the only cold colors on an amber screen. They stay eight hues apart.
fn person_hue(t: &Theme, seed: &str) -> Color {
    let hue = avatar_hue(seed);
    if t.page.r <= t.page.b {
        return hue;
    }
    let mix =
        |a: u8, b: u8| ((u16::from(a) * (100 - WARM_PULL) + u16::from(b) * WARM_PULL) / 100) as u8;
    Color::rgb(
        mix(hue.r, t.accent.r),
        mix(hue.g, t.accent.g),
        mix(hue.b, t.accent.b),
    )
}

/// How far a warm palette pulls the people's hues to its accent, of 100.
const WARM_PULL: u16 = 30;

/// The hue of `seed`.
fn avatar_hue(seed: &str) -> Color {
    // FNV-1a with a last mix. Ids that differ in a few letters and share a long tail, as the
    // rooms of one server do, landed on one hue with a plain polynomial sum.
    let mut sum = seed.bytes().fold(0x811C_9DC5_u32, |sum, b| {
        (sum ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    sum ^= sum >> 15;
    sum = sum.wrapping_mul(0x2C1B_3C6D);
    sum ^= sum >> 12;
    AVATAR_HUES[sum as usize % AVATAR_HUES.len()]
}

/// The fill of the avatar of `seed` (a user id or a room id): always the same hue for the same
/// seed, so a person keeps their color from the list to the timeline.
pub fn avatar_tint(t: &Theme, seed: &str) -> Color {
    let hue = person_hue(t, seed);
    // More of the hue in a dark window: a pale tint of a dark card is close to the selection
    // and to a row under the pointer, and the disc sank into both.
    let mut share = if is_dark(t) {
        AVATAR_HUE_DARK
    } else {
        AVATAR_HUE
    };
    loop {
        let mix =
            |a: u8, b: u8| ((u16::from(a) * share + u16::from(b) * (100 - share)) / 100) as u8;
        let disc = Color::rgb(
            mix(hue.r, t.surface.r),
            mix(hue.g, t.surface.g),
            mix(hue.b, t.surface.b),
        );
        // A blue disc on the blue of a selected row has no edge. It takes more of its hue
        // until it has one. Another hue alone is not enough there: the disc is lighter or
        // darker than the selection by `SELECTED_EDGE`.
        if share >= 100 || schnellui::widgets::contrast_ratio(disc, t.selection) >= SELECTED_EDGE {
            return disc;
        }
        share = (share + AVATAR_HUE_STEP).min(100);
    }
}

/// How much more of its hue a disc takes at a time while it has no edge on the selection.
const AVATAR_HUE_STEP: u16 = 8;
/// The least contrast between a disc and the selected row under it.
const SELECTED_EDGE: f32 = 1.5;
#[cfg(test)]
/// The least contrast between a disc and the row under it for the eye to find its edge.
const EDGE_CONTRAST: f32 = 1.15;
#[cfg(test)]
/// The least distance of one color channel, of 255, that does the same by hue.
const EDGE_CHANNEL: u8 = 32;

/// Whether a disc in `disc` shows its edge on `ground`: lighter or darker than it, or another
/// hue. One of the two is enough.
#[cfg(test)]
fn has_edge(disc: Color, ground: Color) -> bool {
    let apart = disc
        .r
        .abs_diff(ground.r)
        .max(disc.g.abs_diff(ground.g))
        .max(disc.b.abs_diff(ground.b));
    schnellui::widgets::contrast_ratio(disc, ground) >= EDGE_CONTRAST || apart >= EDGE_CHANNEL
}

/// The letters on the avatar of `seed`: a shade of its hue, moved most of the way to the text
/// color, so they belong to the disc. Where that shade does not reach 4.5:1 on the disc it
/// moves further, down to the text color itself.
pub fn avatar_ink(t: &Theme, seed: &str) -> Color {
    use schnellui::widgets::contrast_ratio;
    let hue = person_hue(t, seed);
    let disc = avatar_tint(t, seed);
    // High contrast holds its text at 7:1, the initials too.
    let need = if current(|l| l.id == LayoutId::HighContrast) {
        7.0
    } else {
        4.5
    };
    let mut percent = 30_u16;
    loop {
        let mix =
            |a: u8, b: u8| ((u16::from(a) * percent + u16::from(b) * (100 - percent)) / 100) as u8;
        let ink = Color::rgb(
            mix(hue.r, t.text.r),
            mix(hue.g, t.text.g),
            mix(hue.b, t.text.b),
        );
        if percent == 0 || contrast_ratio(ink, disc) >= need {
            return ink;
        }
        percent -= 10;
    }
}

/// The ink of a title or label on the selection fill and on the selected settings tab: the
/// accent where it reads on both at 4.5:1 in a light window, else the text color. A dark
/// window asks 7:1: there the pale accent on a mid fill read faint, at 4.55:1 on the tab of
/// the high contrast layout.
#[must_use]
pub fn on_selection(t: &Theme) -> Color {
    use schnellui::widgets::contrast_ratio;
    let floor = if is_dark(t) { 7.0 } else { 4.5 };
    if contrast_ratio(t.accent, t.selection) >= floor
        && contrast_ratio(t.accent, selected_nav_fill(t)) >= floor
    {
        t.accent
    } else {
        t.text
    }
}

/// `hue` mixed with the text color in steps of a tenth until it reads at 5.5:1 on `ground`:
/// a status color such as the green of "In a call" on the selection fill, where the hue alone
/// is about 3:1. 5.5 and not 4.5: the line is small text, and the other greens of the app
/// read at 5.5:1 or more.
#[must_use]
pub fn readable_on(t: &Theme, hue: Color, ground: Color) -> Color {
    use schnellui::widgets::contrast_ratio;
    let mut percent = 100_u16;
    loop {
        let mix =
            |a: u8, b: u8| ((u16::from(a) * percent + u16::from(b) * (100 - percent)) / 100) as u8;
        let ink = Color::rgb(
            mix(hue.r, t.text.r),
            mix(hue.g, t.text.g),
            mix(hue.b, t.text.b),
        );
        if percent == 0 || contrast_ratio(ink, ground) >= 5.5 {
            return ink;
        }
        percent -= 10;
    }
}

/// The color of the name of `seed` (a user id) over a message: always the same hue for the
/// same person, so the eye finds who wrote what. The hue is mixed with the text color in
/// steps until it reaches `SENDER_FLOOR` on the page, on the surface and on a tinted row, so it
/// reads in every layout.
#[must_use]
pub fn sender_ink(t: &Theme, seed: &str) -> Color {
    use schnellui::widgets::contrast_ratio;
    // The hue of the person's avatar, so the name and the disc beside it go together.
    let hue = person_hue(t, seed);
    let mut percent = 100_u16;
    loop {
        let mix =
            |a: u8, b: u8| ((u16::from(a) * percent + u16::from(b) * (100 - percent)) / 100) as u8;
        let ink = Color::rgb(
            mix(hue.r, t.text.r),
            mix(hue.g, t.text.g),
            mix(hue.b, t.text.b),
        );
        // The row whose actions show has a tint under the name, and the row the composer
        // answers a stronger one. The name reads on both.
        let tinted = laid_over(target_tint(t), t.page);
        if percent == 0
            || (contrast_ratio(ink, t.page) >= SENDER_FLOOR
                && contrast_ratio(ink, t.surface) >= SENDER_FLOOR
                && contrast_ratio(ink, tinted) >= SENDER_FLOOR)
        {
            return ink;
        }
        percent -= 10;
    }
}

/// The least contrast a sender's name has on the page, a card and a tinted row. A little over
/// the 4.5 to 1 of body text: a bold name in a hue reads paler than grey ink of the same ratio.
const SENDER_FLOOR: f32 = 5.0;

/// The height of the Invite dialog's list of people: whole rows of a field's height.
#[must_use]
pub fn invite_list() -> f32 {
    (size::dialog_list() / size::field()).floor() * size::field()
}

/// The height of the Invite dialog's search: the field, the gap and the list. The preview of
/// the picked person takes at least this much, so the buttons stay put between the steps.
#[must_use]
pub fn invite_picker() -> f32 {
    size::field() + space::m() + invite_list()
}

/// What a card `outer` wide with `pad` inside its edge leaves for its content.
#[must_use]
pub fn card_inner(outer: f32, pad: f32) -> f32 {
    outer - 2.0 * (pad + size::HAIRLINE)
}

/// The ground of the pinned strip over the timeline: the muted ground a file card has, so
/// the pins read as a block of their own and not as the first messages under them.
#[must_use]
pub fn pinned_ground(t: &Theme) -> Color {
    t.surface_muted
}

/// The faint fill behind the message whose actions show: a thin wash of the ink halfway to
/// the accent, so it has the selection's hue and still stays far lighter than the open
/// room's row. A quote or a file card on that row still stands apart from it. The plain grey
/// of the ink looked dull and heavy beside the periwinkle selection; the bare accent sat close
/// to the user's own reactions and read as a second selection.
#[must_use]
pub fn row_tint(t: &Theme) -> Color {
    // On a dark page the accent alone: halfway to the light ink it greyed the navy, and the
    // row under the pointer read as a grey slab. The accent keeps the page's hue and its
    // saturation at the same step of lightness.
    if is_dark(t) {
        return Color {
            a: ROW_TINT_ALPHA_DARK,
            ..t.accent
        };
    }
    let alpha = ROW_TINT_ALPHA;
    let mid = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
    Color::rgba(
        mid(t.text.r, t.accent.r),
        mid(t.text.g, t.accent.g),
        mid(t.text.b, t.accent.b),
        alpha,
    )
}

/// The fill behind the message the composer replies to or edits: the row tint one and three
/// quarter times as strong, so with the pointer on another row the two do not look alike, and
/// still weaker than the open room's row in the list. The accent rule at its left edge says
/// the rest.
#[must_use]
pub fn target_tint(t: &Theme) -> Color {
    let alpha = if is_dark(t) {
        TARGET_TINT_ALPHA_DARK
    } else {
        TARGET_TINT_ALPHA
    };
    Color::rgba(t.accent.r, t.accent.g, t.accent.b, alpha)
}

/// The accent behind the message the composer answers or edits, on a light page: plainly
/// blue, and still lighter than the open room's row in the list.
const TARGET_TINT_ALPHA: u8 = 0x31;
/// The same on a dark page.
const TARGET_TINT_ALPHA_DARK: u8 = 0x42;

/// How much of the hued ink the fill behind a message with its actions has on a light page:
/// about 1.25:1 from the page, plainly there, and still well under the selection's 1.5:1. At
/// 0x14 it was 1.1:1 and the row under the pointer hardly changed.
const ROW_TINT_ALPHA: u8 = 0x1E;
/// The accent's share of it on a dark page: 1.4:1 from the page, the step the ink's 0x28
/// had, in the page's own hue.
const ROW_TINT_ALPHA_DARK: u8 = 0x38;

/// A dot nobody sees: it keeps a presence dot's room in a row without presence, so the avatars
/// of rows with and without a dot start at one x.
#[must_use]
pub fn no_presence_dot() -> Color {
    Color::TRANSPARENT
}

/// The dot of a presence state: green online, amber away, the muted text color offline. The
/// words always go with it, so the color only repeats them.
#[must_use]
pub fn presence_dot(t: &Theme, kind: gacast_core::PresenceKind) -> Color {
    match kind {
        gacast_core::PresenceKind::Online => t.positive,
        gacast_core::PresenceKind::Unavailable => {
            if is_dark(t) {
                AWAY_DARK
            } else {
                AWAY_LIGHT
            }
        }
        gacast_core::PresenceKind::Offline => t.text_muted,
    }
}

/// The shape of a presence dot, so it does not tell the states apart by color alone: online
/// is a full disc, away a disc with a ring round its core, offline a hollow ring.
#[must_use]
pub fn presence_shape(kind: gacast_core::PresenceKind) -> schnellui::widgets::DotShape {
    use schnellui::widgets::DotShape;
    match kind {
        gacast_core::PresenceKind::Online => DotShape::Filled,
        gacast_core::PresenceKind::Unavailable => DotShape::Ringed,
        gacast_core::PresenceKind::Offline => DotShape::Hollow,
    }
}

/// Amber for away on a dark page.
const AWAY_DARK: Color = Color::rgb(0xF2, 0xB1, 0x3B);
/// Amber for away on a light page, dark enough to stand on white (3:1).
const AWAY_LIGHT: Color = Color::rgb(0xB8, 0x6E, 0x00);

/// Flex weight of a part that takes all leftover space.
pub const GROW: f32 = 1.0;
/// A flex child's share of the overflow it gives up.
pub const SHRINK: f32 = 1.0;
/// The share of a part that keeps its size when the column overflows: none.
pub const KEEP: f32 = 0.0;

macro_rules! tokens {
    (
        $(#[$sdoc:meta])* spaces $Spaces:ident / $space:ident { $($(#[$sd:meta])* $sf:ident = $sv:expr;)* }
        $(#[$tdoc:meta])* texts $Texts:ident / $text:ident { $($(#[$td:meta])* $tf:ident = $tv:expr;)* }
        $(#[$zdoc:meta])* sizes $Sizes:ident / $size:ident { $($(#[$zd:meta])* $zf:ident = $zv:expr;)* }
    ) => {
        $(#[$sdoc])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $Spaces { $(pub $sf: f32,)* }
        impl $Spaces {
            pub const BASE: $Spaces = $Spaces { $($sf: $sv,)* };
            /// The name of every field, in order.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($sf),)*];
            /// The field called `name`.
            #[must_use]
            pub fn get(&self, name: &str) -> Option<f32> {
                $(if name == stringify!($sf) { return Some(self.$sf); })*
                None
            }
            /// Sets the field called `name`. False when there is none.
            pub fn set(&mut self, name: &str, value: f32) -> bool {
                $(if name == stringify!($sf) { self.$sf = value; return true; })*
                false
            }
        }
        $(#[$sdoc])*
        pub mod $space {
            $($(#[$sd])* #[must_use] pub fn $sf() -> f32 { super::current(|l| l.space.$sf) })*
        }
        $(#[$tdoc])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $Texts { $(pub $tf: f32,)* }
        impl $Texts {
            pub const BASE: $Texts = $Texts { $($tf: $tv,)* };
            /// The name of every field, in order.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($tf),)*];
            /// The field called `name`.
            #[must_use]
            pub fn get(&self, name: &str) -> Option<f32> {
                $(if name == stringify!($tf) { return Some(self.$tf); })*
                None
            }
            /// Sets the field called `name`. False when there is none.
            pub fn set(&mut self, name: &str, value: f32) -> bool {
                $(if name == stringify!($tf) { self.$tf = value; return true; })*
                false
            }
        }
        $(#[$tdoc])*
        pub mod $text {
            $($(#[$td])* #[must_use] pub fn $tf() -> f32 { super::current(|l| l.text.$tf) })*
        }
        $(#[$zdoc])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct $Sizes { $(pub $zf: f32,)* }
        impl $Sizes {
            pub const BASE: $Sizes = $Sizes { $($zf: $zv,)* };
            /// The name of every field, in order.
            pub const NAMES: &'static [&'static str] = &[$(stringify!($zf),)*];
            /// The field called `name`.
            #[must_use]
            pub fn get(&self, name: &str) -> Option<f32> {
                $(if name == stringify!($zf) { return Some(self.$zf); })*
                None
            }
            /// Sets the field called `name`. False when there is none.
            pub fn set(&mut self, name: &str, value: f32) -> bool {
                $(if name == stringify!($zf) { self.$zf = value; return true; })*
                false
            }
        }
        $(#[$zdoc])*
        pub mod $size {
            $($(#[$zd])* #[must_use] pub fn $zf() -> f32 { super::current(|l| l.size.$zf) })*

            // The sizes that are not a layout's to change.
            /// Thickness of the ring around a participant's avatar in a call.
            pub const RING_WIDTH: f32 = 2.0;
            /// Thickness of a bar of the microphone meter.
            pub const METER_HEIGHT: f32 = 10.0;
            /// The edge of a drawn check box: the toolkit checkbox's own, so a list of rooms
            /// to grant and the sign-up page's box are one size.
            pub const CHECK_EDGE: f32 = 18.0;
            /// The corners of a call tile: a card's. A live picture has its corners cut to
            /// it, so a tile with a picture and one with an avatar have one shape.
            pub const TILE_RADIUS: f32 = CARD_RADIUS;
            /// How far a slider's track starts in from its box: half its thumb. A meter in a
            /// slider's column stands in by as much, so the two tracks share their ends.
            pub const SLIDER_TRACK_INSET: f32 = 8.0;
            /// Width of the mark on the meter where the voice gate opens.
            pub const METER_MARK: f32 = 3.0;
            /// Width of a color's hex field in the layout editor.
            pub const HEX_WIDTH: f32 = 184.0;
            /// Width of the name of a color in the layout editor, before its hex field: most
            /// names fit on one line, a long one wraps.
            pub const COLOR_NAME: f32 = 144.0;
            /// Width of the layout name field.
            pub const NAME_WIDTH: f32 = 320.0;
            /// Width of the name of a token beside its slider or field.
            pub const TOKEN_LABEL: f32 = 150.0;
            /// Width of the value shown beside a slider.
            pub const TOKEN_VALUE: f32 = 56.0;
            /// A slider's step for sizes in pixels.
            pub const STEP_PX: f32 = 1.0;
            /// A slider's step for factors.
            pub const STEP_FINE: f32 = 0.05;
            /// Rooms the layout editor's preview lists.
            pub const PREVIEW_ROOMS: usize = 3;
            /// Groups of four characters a line of the recovery key shows.
            pub const KEY_GROUPS_PER_LINE: usize = 4;
            /// Round icons the layout editor's preview draws on the rail.
            pub const PREVIEW_DISCS: usize = 3;
            /// Round icons a setup preview draws on its rail: with three the rail set the
            /// card's height, and the Size group did not fit a window 700 pixels high.
            pub const SETUP_PREVIEW_DISCS: usize = 2;
            /// Messages the layout editor's preview shows.
            pub const PREVIEW_MESSAGES: usize = 1;
            /// Edge of a preset color button.
            pub const PRESET: f32 = 28.0;
            /// Corner radius of a card, a banner and a tile.
            pub const CARD_RADIUS: f32 = 10.0;
            /// Corner radius of a list row's selection and of a small chip.
            pub const ROW_RADIUS: f32 = 6.0;
            /// Width of the name column of a name and value line, wide enough for the German
            /// names.
            pub const FACT_NAME: f32 = 150.0;
            /// Width of the ring in the rail's color around an unread pill, so the pill stays
            /// apart from a selected entry that has the pill's own color.
            pub const BADGE_RING: f32 = 2.0;
            /// Edge of a read receipt's avatar under a message: big enough for two initials
            /// at [`receipt_letters`](crate::theme::receipt_letters), 10 px. At 20 and 22 the
            /// letters came out at 7 to 9 px and could not be read.
            pub const RECEIPT_AVATAR: f32 = 24.0;
            /// How many read receipt avatars show under a message before "+n".
            pub const RECEIPTS_SHOWN: usize = 5;
            /// Edge of the avatar at the top of a person's panel.
            pub const PERSON_AVATAR: f32 = 72.0;
            /// Edge of one picture of the verification emoji: large enough to tell seven
            /// pictures apart at a glance.
            pub const SAS_EMOJI: f32 = 52.0;
            /// Size of the emoji inside that box.
            pub const SAS_FACE: f32 = 42.0;
            /// Edge of the large check that says a verification is done.
            pub const VERIFY_DONE: f32 = 56.0;
            /// Width one more letter adds to the pill of a reaction that is letters, not an emoji.
            pub const REACTION_LETTER: f32 = 7.0;
            /// Cells in one row of the emoji picker.
            pub const EMOJI_COLUMNS: usize = 8;
            /// Rows of the emoji picker that show at once.
            pub const EMOJI_ROWS: usize = 6;
            /// Edge of one cell of the emoji picker.
            pub const EMOJI_PICK: f32 = 32.0;
            /// Size of the emoji inside such a cell.
            pub const EMOJI_FACE: f32 = 24.0;
            /// Size of an emoji in the quick reactions over a message: smaller than in the
            /// picker, so each sits in its cell with air around it and reads as its own button.
            pub const QUICK_FACE: f32 = 20.0;
            /// The most emoji the picker remembers as recently used: one row.
            pub const EMOJI_RECENT: usize = EMOJI_COLUMNS;
            /// Height of a line of text over its size.
            pub const LINE: f32 = 1.4;
            /// The most text rows the composer shows before it scrolls.
            pub const COMPOSER_MAX_ROWS: f32 = 6.0;
            /// Edge of a small icon button beside a message: its actions and its reactions.
            /// Short enough that the bar on a group's first row ends above the first line
            /// of its words.
            pub const MESSAGE_ACTION: f32 = 28.0;
            /// Edge of one button of the floating message actions: a target a pointer hits
            /// without aiming, a step over the reaction pills beside it.
            pub const TOOLBAR_ACTION: f32 = 32.0;
            /// Height of a small button inside a row or a line: Retry, Dismiss, the answers
            /// to an invite.
            pub const SMALL: f32 = 28.0;
            /// Width of a reaction pill: the picture and a count of up to three digits.
            pub const REACTION: f32 = 52.0;
            /// Width of the rule in front of the quote of an answered message.
            pub const QUOTE_RULE: f32 = 3.0;
            /// Thickness of the rule down the left edge of a docked side panel.
            pub const RULE: f32 = 1.0;
            /// Thickness of the rules beside "New messages" in the timeline.
            pub const UNREAD_RULE: f32 = 2.0;
            /// The most a picture in a message takes across.
            pub const IMAGE_MAX_W: f32 = 360.0;
            /// The most a picture in a message takes down.
            pub const IMAGE_MAX_H: f32 = 280.0;
            /// The most the picture of a link preview takes across.
            pub const PREVIEW_IMAGE_MAX_W: f32 = 320.0;
            /// The most the picture of a link preview takes down.
            pub const PREVIEW_IMAGE_MAX_H: f32 = 160.0;
            /// Edge of the place of a picture whose sender gave no size.
            pub const IMAGE_UNKNOWN: f32 = 160.0;
            /// Width and height of the place of a video whose sender gave no size: 16 by 9, as
            /// wide as the widest video picture, so it lines up with a video that has a poster.
            pub const VIDEO_UNKNOWN_W: f32 = 360.0;
            pub const VIDEO_UNKNOWN_H: f32 = 203.0;
            /// Edge of the round Play button over a video's picture.
            pub const VIDEO_PLAY: f32 = 48.0;
            /// The most a sticker takes across and down: smaller than a picture.
            pub const STICKER_MAX: f32 = 200.0;
            /// A picture is never drawn larger than its own pixels.
            pub const IMAGE_SCALE_MAX: f32 = 1.0;
            /// Width of the card of a file in a message.
            pub const FILE_CARD: f32 = 340.0;
            /// Width of the seek bar of an audio clip, and of a voice message's waveform.
            pub const AUDIO_SEEK_W: f32 = 220.0;
            /// Height of the seek bar of an audio clip: the tallest bar of a waveform.
            pub const AUDIO_SEEK_H: f32 = 28.0;
            /// Bars a voice message's waveform is drawn with.
            pub const AUDIO_BARS: usize = 40;
            /// Width of one bar of a waveform.
            pub const AUDIO_BAR_W: f32 = 3.0;
            /// Height of the bar of a silent stretch, so it still shows.
            pub const AUDIO_BAR_MIN: f32 = 3.0;
            /// Corner radius of a waveform bar.
            pub const AUDIO_BAR_RADIUS: f32 = 1.5;
            /// Height of a waveform bar whose stretch is `share` of the loudest.
            #[must_use] pub fn audio_bar_h(share: f32) -> f32 { AUDIO_BAR_MIN + share.clamp(0.0, 1.0) * (AUDIO_SEEK_H - AUDIO_BAR_MIN) }
            /// Gap between two bars of a waveform: the bars fill the seek bar's width.
            #[must_use] pub fn audio_bar_gap() -> f32 { (AUDIO_SEEK_W - AUDIO_BARS as f32 * AUDIO_BAR_W) / (AUDIO_BARS - 1) as f32 }
            /// Width of the pill of a reaction whose key has `letters` letters: the pill of
            /// one emoji, and room for every letter past the first two.
            #[must_use] pub fn reaction_w(letters: usize) -> f32 { REACTION + letters.saturating_sub(2) as f32 * REACTION_LETTER }
            /// Padding that centers a small glyph in a message's icon button.
            #[must_use] pub fn message_action_inset() -> f32 { (MESSAGE_ACTION - glyph_small()) / 2.0 }
            /// Messages of one sender this many milliseconds apart or less share one heading.
            pub const GROUP_WINDOW_MS: u64 = 300_000;
            /// Height of the composer's Send button and of the room header's buttons.
            pub const ACTION: f32 = 36.0;
            /// Corner radius of a drawn checkbox, as the toolkit rounds its own.
            pub const CHECK_RADIUS: f32 = 3.0;
            /// Rows the empty composer reserves.
            pub const COMPOSER_ROWS: u32 = 1;
            /// The toolkit's padding above and below the text of a text area.
            pub const AREA_PAD: f32 = 12.0;
            /// Rows the recovery key field reserves.
            pub const KEY_ROWS: u32 = 2;
            /// Emoji in one row of the verification grid when the seven do not fit on one line.
            pub const EMOJI_PER_ROW: usize = 4;
            /// Roundness multiplier that turns a button into a circle.
            pub const ROUND: f32 = 64.0;
            /// Size of the avatar bitmap the adapter decodes (matches gacast-matrix).
            pub const AVATAR_PX: f32 = 64.0;
            /// Letters of a device name a dropdown shows before it cuts the name short.
            pub const DEVICE_NAME: usize = 32;
            /// The longest label, in characters, that fits under an icon of the narrow settings
            /// list at its natural width. A longer one ends in an ellipsis.
            pub const NAV_LABEL: usize = 10;
            /// Room the page keeps free at its right edge for the scrollbar, which paints over content.
            pub const SCROLLBAR: f32 = 16.0;
            /// Width of the strip a list with a steady gutter keeps free at its right edge for its
            /// scrollbar: the toolkit's. What stands beside such a list ends this far from the
            /// pane's edge too, so the rows and their neighbours share one right edge.
            pub const GUTTER: f32 = 12.0;
            /// The small gaps across the rail and the room list of the layout preview: the
            /// rail's padding at each side, the gap between the two, the list's padding at
            /// each side.
            pub const PREVIEW_INSETS: f32 = 5.0;
            /// Room between the top of a message row's hover fill and the sender's name.
            pub const ROW_TOP: f32 = 6.0;
            /// Room between a message row's hover fill and its words below them, and above
            /// the words of a message that continues its sender's group: enough that a row of
            /// one line is as tall as the floating actions, which stand inside its fill.
            pub const ROW_EDGE: f32 = 5.0;
            /// The most letters of the path of a saved file a message shows: a longer one
            /// loses its middle.
            pub const SAVED_PATH: usize = 40;
            /// Window width from which the chat sits beside the call it belongs to: the call
            /// keeps about as much width as the chat beside it.
            pub const CALL_WIDE: f32 = 1360.0;
            /// Camera tiles in one row of the video grid.
            pub const TILES_PER_ROW: usize = 3;
            /// Such tiles in one row.
            pub const THUMBS_PER_ROW: usize = 5;
            /// Window width under which the settings tab list shows icons only, and an open docked
            /// panel takes the room's place as well as the list's: `SIDEBAR + MAIN_BESIDE_DOCK + DOCK`.
            pub const NARROW: f32 = 720.0;
            /// The widest window that still counts as narrow.
            pub const NARROW_MAX: f32 = 719.99;
            /// A viewport width no window has: a view limited to it takes no room and no gap.
            pub const NO_WINDOW: f32 = -1.0;
            /// The least width of a layout card in the setup wizard. Three share a row of the
            /// wizard's column, two in a narrow window, and they stack under that.
            pub const SETUP_CARD: f32 = 200.0;
            /// Width of a thin outline.
            pub const HAIRLINE: f32 = 1.0;
            /// The most layout cards of the setup wizard in one row. Empty cells fill a group's
            /// count up to a multiple of this, so the cards of its last row are as wide as the others.
            pub const SETUP_ROWS_OF: usize = 3;
            /// Edge of a radio mark (schnellui draws it 18 logical pixels wide).
            pub const RADIO: f32 = 18.0;
            /// Rows the Topic field reserves.
            pub const TOPIC_ROWS: u32 = 2;
            /// Smallest passphrase the create dialog accepts.
            pub const MIN_PASSPHRASE: usize = 8;

            /// Height of the composer's Send button: as tall as the empty composer.
            #[must_use] pub fn composer_send() -> f32 { field() - super::space::xs() + super::space::s() }
            /// Height of a status line: one line of body text, rounded up to a whole pixel,
            /// so a line with a spinner and one with an error mark are as tall.
            #[must_use] pub fn status_line() -> f32 { (super::text::body() * LINE).ceil() }
            /// Least room between a button's label and each of its sides.
            #[must_use] pub fn button_pad() -> f32 { super::space::m() + super::space::xs() / 2.0 }
            /// Height of the unread pill on the rail, without its ring.
            #[must_use] pub fn rail_badge() -> f32 { glyph_small() + BADGE_RING }
            /// Edge of the icon over a small label in the narrow settings list: between the
            /// rail's icon and the small one.
            /// Height of the pill in the rail's strip beside a space with unread messages: a
            /// short piece of the selected entry's bar.
            #[must_use] pub fn unread_pill() -> f32 { super::space::s() + super::space::xs() }
            #[must_use] pub fn glyph_nav() -> f32 { (glyph() + glyph_small()) / 2.0 }
            /// Width of the grid of the emoji picker, with room for its scrollbar. No gap
            /// before the bar: with one the cells stood off-centre under the search field.
            #[must_use] pub fn emoji_grid_w() -> f32 { EMOJI_COLUMNS as f32 * EMOJI_PICK + SCROLLBAR }
            /// Height of the grid of the emoji picker when it has `rows` rows: as tall as they
            /// are, up to `EMOJI_ROWS` of them. More rows scroll.
            #[must_use] pub fn emoji_grid_h(rows: usize) -> f32 { rows.min(EMOJI_ROWS) as f32 * EMOJI_PICK }
            /// Pane width under which the composer folds Attach, Location and Poll into one menu.
            #[must_use] pub fn composer_fold() -> f32 { 560.0 }
            /// Below this width of the room's pane, Search, Threads and Settings fold into
            /// the room's menu, so the room's name keeps room to be read.
            #[must_use] pub fn header_fold() -> f32 { 420.0 }
            /// The tallest the composer's text gets before it scrolls.
            #[must_use] pub fn composer_max() -> f32 { COMPOSER_MAX_ROWS * super::text::body() * LINE }
            /// Height of the typing line that lies over the rule above the composer.
            #[must_use] pub fn typing_line() -> f32 { (super::text::caption() * LINE).ceil() }
            /// How far the typing line starts above the composer, so its middle is on the
            /// rule: the gap under the rule and half its own height.
            #[must_use] pub fn typing_lift() -> f32 { (super::space::s() + (typing_line() + HAIRLINE) / 2.0).round() }
            /// How far the composer's buttons stand off the bottom of the field, so they sit
            /// on the middle of the first line of text: the text area is taller than they are.
            #[must_use] pub fn composer_lift() -> f32 {
                ((super::text::body() * LINE + 2.0 * AREA_PAD - ACTION) / 2.0).max(0.0)
            }
            /// How far an error line's mark stands below the line's top, so it sits on the
            /// middle of the first line of words.
            #[must_use] pub fn error_mark_drop() -> f32 {
                ((super::text::body() * LINE - glyph_small()) / 2.0).max(0.0)
            }
            /// Padding that centers a glyph inside a rail icon.
            #[must_use] pub fn glyph_inset() -> f32 { (icon() - glyph()) / 2.0 }
            /// Corner radius that turns a rail icon into a circle.
            #[must_use] pub fn icon_radius() -> f32 { icon() / 2.0 }
            /// Window width under which the rail, the room list, a pane of `main_comfortable` and an
            /// open side panel no longer fit side by side. Under it the panel lies over the right
            /// side of a pane that shows a room or a page, and the list stays.
            #[must_use] pub fn dock_beside() -> f32 { sidebar() + room_list() + main_comfortable() + dock() }
            /// Window width under which the rail, the room list, a pane of `main_beside_dock` and an
            /// open docked panel no longer fit side by side. A pane that shows no room gives its
            /// place to the panel under this.
            #[must_use] pub fn pane_fits() -> f32 { sidebar() + room_list() + main_beside_dock() + dock() }
            /// Window width under which the room list no longer fits beside a docked panel of
            /// `dock_narrow_min`.
            #[must_use] pub fn list_alone() -> f32 { sidebar() + room_list() + dock_narrow_min() }
            /// Window width under which the call card's encryption line leaves its title row
            /// for a line of its own: the room's pane is then narrower than the composer's
            /// fold, and the title, count, mark and fold button no longer fit on one line.
            #[must_use] pub fn call_mark_inline() -> f32 { sidebar() + room_list() + composer_fold() }
            /// The widest window that puts the call card's encryption line on its own line.
            #[must_use] pub fn call_mark_alone() -> f32 { call_mark_inline() - 0.01 }
            /// Padding that centers a glyph inside a call bar control.
            #[must_use] pub fn call_glyph_inset() -> f32 { (call_button() - glyph()) / 2.0 }
            /// Width of the call bar's Leave control: a pill a step wider than the round
            /// controls, so ending the call never reads as one more toggle.
            #[must_use] pub fn call_leave() -> f32 { call_button() + super::space::s() }
            /// The most room above the sign-in and lock card. The card's top stays put from
            /// step to step and only its bottom grows, unless the window is too short for that.
            #[must_use] pub fn auth_top() -> f32 { 4.0 * super::space::l() }
            /// The place of a sign-in step: as tall as the tallest of them, so the card's top
            /// edge stays where it is from step to step and only its foot moves.
            #[must_use] pub fn auth_slot() -> f32 { 33.0 * super::space::l() }
            /// The height of the first sign-in card, whose top is where every step's top stands.
            #[must_use] pub fn auth_typical() -> f32 { 24.0 * super::space::l() }
            /// Height of the bar at the top of the room pane: the room's name and its actions.
            #[must_use] pub fn header() -> f32 { ACTION + super::space::m() }
            /// Height of the bar at the top of the room list, so the rule under it lines up
            /// with the rule under the room pane's bar. The list's padding and gap are
            /// smaller than the pane's, and the bar makes up for both.
            #[must_use] pub fn list_header() -> f32 {
                // The pane has its padding and its bar's gap of `m` over the rule; the list has
                // its padding and its own gap of `s`.
                header() + super::space::l() + super::space::m() - 2.0 * super::space::s()
            }
            /// Padding that centers a glyph in a header's icon button.
            #[must_use] pub fn action_inset() -> f32 { (ACTION - glyph()) / 2.0 }
            /// The least width of a device dropdown: a device card less its padding.
            #[must_use] pub fn device_pick() -> f32 { device_card() - 2.0 * super::space::l() }
        }
    };
}

tokens! {
    /// Spacing scale in logical pixels.
    spaces Spaces / space {
        none = 0.0;
        xs = 4.0;
        s = 8.0;
        m = 12.0;
        l = 16.0;
        xl = 24.0;
        xxl = 32.0;
    }
    /// Type sizes in logical pixels.
    texts Texts / text {
        /// The small text: times, previews, marks, captions. One step under the body, and
        /// never under 12 in the default layout.
        caption = 13.0;
        body = 14.0;
        /// Label of a button, a field and a drop-down.
        control = 14.0;
        lead = 16.0;
        title = 22.0;
        display = 30.0;
    }
    /// Fixed sizes of the window's parts.
    sizes Sizes / size {
        /// Width of the sidebar rail.
        sidebar = 64.0;
        /// Edge of a round sidebar icon.
        icon = 44.0;
        /// Text size inside a sidebar icon.
        icon_text = 15.0;
        /// Edge of a Material icon in the rail and the account menu.
        glyph = 24.0;
        /// Edge of the small icon in a trust marker.
        glyph_small = 16.0;
        /// Padding inside the unread badge.
        badge_pad = 3.0;
        /// Width of the room list column.
        room_list = 264.0;
        /// Edge of the round mark in front of a room or a person in a list row.
        row_mark = 32.0;
        /// Edge of the round mark of a mention suggestion: a short row.
        mention_mark = 24.0;
        /// Edge of the sender's avatar in the timeline.
        message_avatar = 36.0;
        /// Edge of a person's avatar in the member list.
        member_avatar = 32.0;
        /// Height of a room list row: the round mark and air above and under it.
        row = 44.0;
        /// Edge of a sign-in QR code on screen, quiet zone included.
        qr = 264.0;
        /// Width of the login card and of other centered forms.
        form = 380.0;
        /// Width of a dialog.
        dialog = 440.0;
        /// Width of the docked side panel on the right of the window. Beside the room it always
        /// has this much. Under `NARROW` it has the window to itself, next to the rail.
        dock = 320.0;
        /// The least width the docked panel keeps when it has the window to itself (the emoji grid
        /// and the buttons need about this much).
        dock_narrow_min = 300.0;
        /// The least width the main pane keeps in any window.
        main_min = 160.0;
        /// The least width the main pane has beside a docked panel: enough for a message line and
        /// the room's header buttons. A window with less gives the pane's or the list's place to
        /// the panel.
        main_beside_dock = 320.0;
        /// The width a room keeps beside a docked panel while the room list still shows. A
        /// window with less hides the list, so the messages are not squeezed into a strip. At
        /// 480 the list went away in a window of 1100, and moving to another room while the
        /// search results or the members were open took two more clicks; 440 still holds a
        /// line of about 55 letters and the header's buttons.
        main_comfortable = 440.0;
        /// Width of one emoji cell in the verification panel: four of them and their gaps fill
        /// the docked panel's column.
        emoji_cell = 64.0;
        /// Width of the wide content column (explore, profile).
        content = 640.0;
        /// The most width of the column a room (its bar, messages and composer) and a
        /// settings page take in a wide pane: about 90 letters to a line, so a long message
        /// still reads in one sweep. The column stands in the middle of the pane, as the
        /// page column of Home and Explore does.
        reading = 800.0;
        /// Estimated height of a virtual list row before it is measured.
        row_estimate = 56.0;
        /// Height of a control: a one-line text input, a button, a dropdown. One value, so
        /// the controls of one row line up.
        field = 36.0;
        /// Width of the folder field in Profile, Extensions.
        ext_path = 360.0;
        /// Height of the room list in the room picker.
        picker_list = 330.0;
        /// Height of a scrolling list in a dialog with more under it (Forward, Invite, a
        /// space's rooms, a poll's answers, power levels, edit history), so the dialog keeps
        /// its buttons inside the window in every layout.
        dialog_list = 240.0;
        /// Height of the create-poll form's scroll: the question, three answers and the
        /// results choice at once.
        dialog_list_tall = 400.0;
        /// Outer size of a participant's avatar ring in a call.
        ring = 40.0;
        /// Edge of a round control in the call bar: 44 pixels, the target a pointer and a finger
        /// hit without aiming. At 40 the row under the tiles read as small.
        call_button = 44.0;
        /// Outer size of the avatar ring on a call tile without a picture.
        tile_ring = 64.0;
        /// Edge of the round mark in front of an account on the home page.
        account_mark = 36.0;
        /// Width of the participant rows in a call.
        participant = 480.0;
        /// The least width of a device card. Two of them share a row once the page has room for
        /// both, and stack under that.
        device_card = 320.0;
        /// Width of the chat column beside a call: wide enough that the chat reads as half of
        /// the room, not a strip beside the call.
        chat_side = 480.0;
        /// The largest avatar ring on a call tile.
        tile_ring_max = 128.0;
        /// Width of the Call server field.
        call_server = 360.0;
        /// Width of a camera tile in the call's video grid.
        tile_w = 224.0;
        /// Height of a camera tile, about 16 to 9.
        tile_h = 126.0;
        /// Width of a screen share's tile, the large one.
        screen_w = 400.0;
        /// Height of a screen share's tile, 16 to 9.
        screen_h = 225.0;
        /// Width of a camera tile while someone shares a screen: the screen gets the room.
        thumb_w = 120.0;
        /// Height of such a tile, about 16 to 9.
        thumb_h = 68.0;
        /// Width of the camera preview in Profile.
        preview_w = 320.0;
        /// Height of the camera preview in Profile, 16 to 9.
        preview_h = 180.0;
        /// Width of a scanner's camera view.
        scan_w = 320.0;
        /// Height of a scanner's camera view.
        scan_h = 240.0;
        /// Width of the settings tab list with icons and labels.
        settings_tabs = 200.0;
        /// Height of one settings tab.
        tab = 44.0;
        /// Width of the settings tab list when it shows icons only.
        settings_tabs_narrow = 76.0;
        /// Height of one row of a radio list.
        radio_row = 28.0;
        /// Edge of one square of a layout's swatch in the Appearance card.
        swatch = 20.0;
        /// Height of one segment of the setup wizard's progress bar.
        progress_bar = 4.0;
        /// Height of the part of the New room dialog that scrolls.
        room_form = 400.0;
        /// Width of the address field of a public room, between the # and the server.
        room_address = 200.0;
    }
}

/// Shape tokens shared by both palettes.
pub(crate) const SHAPE: Shape = Shape {
    roundness: 2.0,
    density: 1.0,
    frame: 0.0,
    shadow: 0.0,
};

/// How much accent an outline, ghost or link button gets under the pointer, of 255.
const TINT_HOVER: u8 = 0x24;
/// The same on a dark ground, where that tint steps less than 1.25:1 and a Join button on a
/// card showed no change.
const TINT_HOVER_DARK: u8 = 0x30;
/// The wash of a rail entry under the pointer: about a quarter of the rail's light ink over
/// the entry's dark disc. Neutral, not the accent: an accent wash of two fifths read stronger
/// than the selected entry's bar and frame. A sixth was under 10 L* steps on the disc, and
/// only the tooltip showed the entry was under the pointer; at a quarter (1.6:1 on the disc)
/// a reviewer still called it barely visible, and near a third (about 2:1 on the disc of
/// Light and Dark, 1.6:1 on the lighter discs of Night and High contrast) it was still called
/// faint. A stronger fill sinks the entry's letters (two fifths left them 4.1:1 in Night), so
/// the fill stays at about 2.3:1 in Light and Dark and 1.9:1 in Night, where the letters
/// keep 4.6:1 or more, and the entry's edge lights up too ([`RAIL_HOVER_EDGE`]).
const TINT_HOVER_RAIL: u8 = 0x5A;
/// The edge of a rail entry under the pointer: the rail's ink, a little clear, on the entry's
/// own outline. A neutral line on the edge, where the keyboard's ring is the accent a gap
/// outside it, so the two do not look alike.
const RAIL_HOVER_EDGE: u8 = 0xA0;
/// A pressed rail entry: a clear step past its hover.
const TINT_PRESSED_RAIL: u8 = 0x80;
/// The same while pressed.
const TINT_PRESSED: u8 = 0x47;
/// How much of the page's ink a filled button gets under the pointer, of 255. The fill
/// changes its lightness by 8 points of 100 or more in a light and in a dark window.
const FILLED_HOVER: u8 = 0x48;
/// The same while pressed.
const FILLED_PRESSED: u8 = 0x80;
/// The same two on a dark ground. The accent there is pale already, with one channel full,
/// so it takes more of the light ink to move as far.
const FILLED_HOVER_DARK: u8 = 0x80;
const FILLED_PRESSED_DARK: u8 = 0xB8;

pub(crate) const fn interactions(accent: Color, text: Color, wash: Color) -> InteractionStates {
    InteractionStates {
        // A thin wash of the ink and no border, the one a room row gets (`hover_wash`), so a
        // row, a tab and a radio under the pointer take one step in each layout: the tabs and
        // radios once had a fainter wash than the rows (1.17:1 against 1.25:1 in light, 1.2:1
        // against 1.48:1 in dark). It is far weaker than the selection, so it never reads as
        // a second one, and a selected row under the pointer only deepens a little. A border
        // around a hovered row or tab reads as keyboard focus.
        hover: InteractionStyle {
            background: Some(hover_wash(accent, text)),
            foreground: Some(text),
            border: None,
        },
        focus: InteractionStyle::border(accent),
        active: InteractionStyle::background(wash),
    }
}

/// What an outline, ghost or link button does under the pointer and while pressed: a pale
/// accent tint. Grey on such a button reads as disabled.
pub(crate) const fn button_interactions(accent: Color, text: Color) -> InteractionStates {
    // Light text means a dark ground.
    let hover = if text.r as u16 + text.g as u16 + text.b as u16 > 384 {
        TINT_HOVER_DARK
    } else {
        TINT_HOVER
    };
    InteractionStates {
        hover: InteractionStyle {
            background: Some(Color::rgba(accent.r, accent.g, accent.b, hover)),
            foreground: None,
            border: None,
        },
        focus: InteractionStyle::border(accent),
        active: InteractionStyle::background(Color::rgba(
            accent.r,
            accent.g,
            accent.b,
            TINT_PRESSED,
        )),
    }
}

/// What a filled button does under the pointer and while pressed. The wash is the ink of the
/// page, so it darkens the fill on a light page and lightens it on a dark one: an accent wash
/// on an accent fill shows nothing.
pub(crate) const fn filled_button_interactions(accent: Color, text: Color) -> InteractionStates {
    // Light text means a dark ground.
    let (hover, pressed) = if text.r as u16 + text.g as u16 + text.b as u16 > 384 {
        (FILLED_HOVER_DARK, FILLED_PRESSED_DARK)
    } else {
        (FILLED_HOVER, FILLED_PRESSED)
    };
    InteractionStates {
        hover: InteractionStyle {
            background: Some(Color::rgba(text.r, text.g, text.b, hover)),
            foreground: None,
            border: None,
        },
        focus: InteractionStyle::border(accent),
        active: InteractionStyle::background(Color::rgba(text.r, text.g, text.b, pressed)),
    }
}

/// The per-control overrides every palette uses.
pub(crate) const fn components(accent: Color, text: Color) -> ComponentInteractions {
    ComponentInteractions {
        button: Some(button_interactions(accent, text)),
        filled_button: Some(filled_button_interactions(accent, text)),
        editable: Some(editable_interactions(accent, text)),
        ..ComponentInteractions::NONE
    }
}

/// What a text field does under the pointer: its edge darkens from the outline's grey to the
/// ink, so a field shows it can be clicked as a button does. Focus keeps the accent ring. A
/// field with no hover change looked like a label next to buttons that had one.
pub(crate) const fn editable_interactions(accent: Color, text: Color) -> InteractionStates {
    InteractionStates {
        hover: InteractionStyle {
            background: None,
            foreground: None,
            border: Some(text),
        },
        focus: InteractionStyle::border(accent),
        active: InteractionStyle {
            background: None,
            foreground: None,
            border: None,
        },
    }
}

/// The light palette: blue-black ink on cool paper, white cards, the ultramarine accent.
pub const fn light() -> Theme {
    let text = Color::rgb(0x10, 0x15, 0x28);
    // Deep enough that a selected row is plainly more than a row under the pointer, and
    // pale enough that the muted text of a selected row keeps 4.5:1 on it.
    let wash = Color::rgb(0xBC, 0xC9, 0xF8);
    Theme {
        text,
        // 4.5:1 or more on the page, the cards, the muted surface and the selection.
        text_muted: Color::rgb(0x4E, 0x55, 0x6E),
        surface: Color::rgb(0xFF, 0xFF, 0xFF),
        surface_muted: Color::rgb(0xEC, 0xEE, 0xF5),
        // Dark enough that a white card's edge shows on the page (1.3:1), not only its shadow
        // of spacing.
        separator: Color::rgb(0xCB, 0xCF, 0xDC),
        // 3:1 or more on the cards, the page and the muted surface, so a field or an outline
        // button on a raised part of a card still shows its edge. Near 4:1 on the page, as a
        // one-pixel line drawn between pixels comes out lighter than its color: at 3.3:1 the
        // edge of Cancel measured about 2.5:1 on screen.
        outline: Color::rgb(0x73, 0x7A, 0x93),
        accent: ACCENT_LIGHT,
        on_accent: Color::rgb(0xFF, 0xFF, 0xFF),
        selection: wash,
        interactions: interactions(ACCENT_LIGHT, text, wash),
        component_interactions: components(ACCENT_LIGHT, text),
        text_selection: Color::rgb(0xB9, 0xC4, 0xF5),
        // Pale, so the muted label of a disabled filled button still reads on it.
        disabled: Color::rgb(0xE6, 0xE8, 0xEF),
        // 5.6:1 on the page: at 4.6:1 the small "Encrypted" under a room's name only just
        // passed.
        positive: Color::rgb(0x15, 0x70, 0x42),
        attention: Color::rgb(0xB3, 0x26, 0x1E),
        media: Color::rgb(0xC6, 0xCA, 0xD8),
        page: Color::rgb(0xF3, 0xF4, 0xF9),
        shape: SHAPE,
        // Scrim, ring and callout follow the colours above.
        spotlight: SpotlightStyle::AUTO,
    }
}

/// The dark palette: the same ink as the ground, the accent lightened.
pub const fn dark() -> Theme {
    let text = Color::rgb(0xE7, 0xE9, 0xF3);
    let wash = Color::rgb(0x33, 0x40, 0x80);
    Theme {
        text,
        text_muted: Color::rgb(0xAE, 0xB5, 0xCF),
        // Four steps up from the rail's ink: the room list (see `list_surface`), the page,
        // the cards, the raised parts of a card.
        surface: Color::rgb(0x21, 0x28, 0x49),
        surface_muted: Color::rgb(0x2B, 0x33, 0x59),
        separator: Color::rgb(0x39, 0x41, 0x68),
        // 3:1 or more on the page, the cards and the muted surface.
        outline: Color::rgb(0x78, 0x80, 0xA6),
        accent: ACCENT_DARK,
        on_accent: Color::rgb(0x0B, 0x10, 0x30),
        selection: wash,
        interactions: interactions(ACCENT_DARK, text, wash),
        component_interactions: components(ACCENT_DARK, text),
        text_selection: Color::rgb(0x34, 0x41, 0x8A),
        // Dark enough that the muted label of a disabled filled button keeps 4.5:1 on it
        // (4.1:1 on 0x3C425E), and still a step off the page and the cards.
        disabled: Color::rgb(0x32, 0x38, 0x51),
        positive: Color::rgb(0x3F, 0xB9, 0x6E),
        // 5:1 on the cards, so a 13 px warning under a call tile reads, and 4.5:1 or more on
        // the raised rows inside a card ("Not verified" under a session).
        attention: Color::rgb(0xF5, 0x86, 0x80),
        media: Color::rgb(0x3A, 0x40, 0x60),
        page: Color::rgb(0x17, 0x1C, 0x36),
        shape: SHAPE,
        // Scrim, ring and callout follow the colours above.
        spotlight: SpotlightStyle::AUTO,
    }
}

/// High contrast: white on black, every text pair at 7:1 or more (WCAG AAA), light on dark.
pub const fn high_contrast() -> Theme {
    let text = Color::rgb(0xFF, 0xFF, 0xFF);
    let accent = Color::rgb(0xA9, 0xBA, 0xFF);
    let wash = Color::rgb(0x1A, 0x24, 0x70);
    // The keyboard's ring is yellow, the focus color of high contrast schemes: in the
    // accent it looked as it does in Dark, and it was one more pale blue line beside the
    // selection's.
    let ring = HC_FOCUS;
    Theme {
        text,
        // A step under white, so a placeholder does not read as typed text, and still 7:1 on
        // the selection.
        text_muted: Color::rgb(0xBC, 0xC1, 0xD0),
        surface: Color::rgb(0x00, 0x00, 0x00),
        surface_muted: Color::rgb(0x12, 0x14, 0x1E),
        separator: Color::rgb(0x8E, 0x95, 0xB0),
        outline: Color::rgb(0xB4, 0xBB, 0xD4),
        accent,
        on_accent: Color::rgb(0x00, 0x00, 0x00),
        selection: wash,
        interactions: with_ring(interactions(accent, text, wash), ring),
        component_interactions: ComponentInteractions {
            button: Some(with_ring(button_interactions(accent, text), ring)),
            filled_button: Some(with_ring(filled_button_interactions(accent, text), ring)),
            editable: Some(with_ring(editable_interactions(accent, text), ring)),
            ..ComponentInteractions::NONE
        },
        text_selection: Color::rgb(0x34, 0x48, 0xB8),
        // Dark enough that the muted label of a button that is off reads on it at 5:1: in
        // this layout a disabled label stays readable, and the dim fill says it is off.
        disabled: Color::rgb(0x36, 0x3A, 0x4C),
        positive: Color::rgb(0x62, 0xE6, 0x98),
        attention: Color::rgb(0xFF, 0x90, 0x8A),
        media: Color::rgb(0x2A, 0x2D, 0x3C),
        page: Color::rgb(0x00, 0x00, 0x00),
        shape: SHAPE,
        // Scrim, ring and callout follow the colours above.
        spotlight: SpotlightStyle::AUTO,
    }
}

/// Night: a dark, warm palette with little blue, and an accent dimmed to match.
pub const fn night() -> Theme {
    let text = Color::rgb(0xEA, 0xDD, 0xC6);
    let accent = Color::rgb(0xCF, 0x9A, 0x58);
    let wash = Color::rgb(0x4D, 0x3A, 0x20);
    Theme {
        text,
        text_muted: Color::rgb(0xBC, 0xAE, 0x98),
        surface: Color::rgb(0x26, 0x20, 0x1A),
        surface_muted: Color::rgb(0x30, 0x29, 0x21),
        // 2:1 on the cards and the page, so a card's edge shows on the dark ground.
        separator: Color::rgb(0x5E, 0x52, 0x42),
        outline: Color::rgb(0x7E, 0x72, 0x60),
        accent,
        on_accent: Color::rgb(0x1A, 0x11, 0x06),
        selection: wash,
        interactions: interactions(accent, text, wash),
        component_interactions: components(accent, text),
        text_selection: Color::rgb(0x58, 0x43, 0x22),
        disabled: Color::rgb(0x4C, 0x44, 0x38),
        positive: Color::rgb(0x84, 0xB4, 0x6C),
        attention: Color::rgb(0xEE, 0x8A, 0x78),
        media: Color::rgb(0x3A, 0x32, 0x28),
        page: Color::rgb(0x1C, 0x17, 0x12),
        shape: SHAPE,
        // Scrim, ring and callout follow the colours above.
        spotlight: SpotlightStyle::AUTO,
    }
}

/// The colors of the rail. The rail is the same ink strip in the light and the dark window: the
/// one part of gacast that looks the same wherever it runs. A layout may change the strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rail {
    pub text: Color,
    pub text_muted: Color,
    /// The discs of the entries.
    pub disc: Color,
    /// The strip itself.
    pub strip: Color,
    pub separator: Color,
    pub outline: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub selection: Color,
}

impl Rail {
    /// The ink strip of the Light and Dark layouts.
    pub const INK: Rail = Rail {
        text: Color::rgb(0xE7, 0xE9, 0xF3),
        text_muted: Color::rgb(0x9A, 0xA1, 0xBC),
        // A hairline in the outline color gives the entry's edge 3:1 on the strip. No
        // lighter: the unread badge's accent needs 3:1 on it.
        disc: Color::rgb(0x22, 0x28, 0x41),
        strip: Color::rgb(0x08, 0x0B, 0x19),
        separator: Color::rgb(0x2E, 0x35, 0x54),
        outline: Color::rgb(0x5C, 0x64, 0x88),
        accent: ACCENT_DARK,
        on_accent: Color::rgb(0x0B, 0x10, 0x30),
        // Deep enough that the accent glyph of the home entry reads on it at 4.5:1.
        selection: Color::rgb(0x20, 0x2A, 0x56),
    };
    pub(crate) const HIGH_CONTRAST: Rail = Rail {
        text: Color::rgb(0xFF, 0xFF, 0xFF),
        text_muted: Color::rgb(0xD2, 0xD7, 0xE6),
        // Light enough to stand off the black strip at 2:1: darker, the entries were dim
        // shapes in the one layout that is for seeing things clearly.
        disc: Color::rgb(0x3A, 0x3F, 0x55),
        strip: Color::rgb(0x00, 0x00, 0x00),
        separator: Color::rgb(0x8E, 0x95, 0xB0),
        outline: Color::rgb(0xB4, 0xBB, 0xD4),
        accent: Color::rgb(0xA9, 0xBA, 0xFF),
        on_accent: Color::rgb(0x00, 0x00, 0x00),
        selection: Color::rgb(0x1A, 0x24, 0x70),
    };
    pub(crate) const NIGHT: Rail = Rail {
        text: Color::rgb(0xEA, 0xDD, 0xC6),
        text_muted: Color::rgb(0xB0, 0xA2, 0x8C),
        disc: Color::rgb(0x40, 0x36, 0x2C),
        strip: Color::rgb(0x08, 0x06, 0x04),
        separator: Color::rgb(0x3C, 0x34, 0x2A),
        outline: Color::rgb(0x72, 0x66, 0x54),
        accent: Color::rgb(0xCF, 0x9A, 0x58),
        on_accent: Color::rgb(0x1A, 0x11, 0x06),
        // Deep enough that the accent glyph of the home entry reads on it at 4.5:1.
        selection: Color::rgb(0x46, 0x34, 0x1C),
    };
}

/// The rail's own palette: the current layout's rail colors on `base`, which gives the shape and
/// the colors that carry meaning.
pub fn spine(base: Theme) -> Theme {
    let rail = current(|l| l.rail);
    Theme {
        text: rail.text,
        text_muted: rail.text_muted,
        surface: rail.disc,
        surface_muted: rail.strip,
        // The rail's ground is its strip in every layout. The toolkit lays a wash under the
        // pointer over the page color; with the window's page under it, the dark layouts'
        // hover on the rail came out a third as strong as the light ones'.
        page: rail.strip,
        separator: rail.separator,
        outline: rail.outline,
        accent: rail.accent,
        on_accent: rail.on_accent,
        selection: rail.selection,
        interactions: interactions(rail.accent, rail.text, rail.selection),
        component_interactions: rail_components(rail.accent, rail.text),
        ..base
    }
}

/// The rail's buttons under the pointer: a lightening of the entry in the rail's ink with a
/// light edge, stronger than the page's wash, which was barely a step on the small dark disc,
/// and unlike the selected entry's accent plate and bar.
const fn rail_components(accent: Color, text: Color) -> ComponentInteractions {
    let mut states = button_interactions(accent, text);
    states.hover.background = Some(Color::rgba(text.r, text.g, text.b, TINT_HOVER_RAIL));
    states.hover.border = Some(Color::rgba(text.r, text.g, text.b, RAIL_HOVER_EDGE));
    states.active.background = Some(Color::rgba(text.r, text.g, text.b, TINT_PRESSED_RAIL));
    ComponentInteractions {
        button: Some(states),
        ..components(accent, text)
    }
}

/// The ink of an icon that does nothing now: a third of the way from the muted text to the
/// page, so a disabled arrow is paler than anything that can be read or clicked and its shape
/// still reads at 3:1. Half way was 2.3:1 and looked broken.
pub fn pale_ink(t: &Theme) -> Color {
    let mix = |a: u8, b: u8| ((u16::from(a) * 2 + u16::from(b)) / 3) as u8;
    Color::rgb(
        mix(t.text_muted.r, t.page.r),
        mix(t.text_muted.g, t.page.g),
        mix(t.text_muted.b, t.page.b),
    )
}

/// A red tint of the theme's attention color on its surface, for panels that
/// must stand out. Words and an icon still carry the meaning.
pub fn attention_surface(t: &Theme) -> Color {
    let mix = |a: u8, b: u8| ((u16::from(a) * 10 + u16::from(b) * 90) / 100) as u8;
    Color::rgb(
        mix(t.attention.r, t.surface.r),
        mix(t.attention.g, t.surface.g),
        mix(t.attention.b, t.surface.b),
    )
}

/// The drawing level of a layer that floats over a neighbour, as a message's actions do over
/// the row before. The toolkit draws every control that has a tooltip at level 5, so a layer
/// below that would have the timeline's message buttons on top of it and lose presses to
/// them. Dialogs start at 10 and stay above.
pub const FLOAT_LEVEL: u8 = 6;

/// The drawing level of a panel that opens over the timeline, as the emoji picker does. One
/// above [`FLOAT_LEVEL`]: within a level the layer that came last is on top, and the actions
/// of the row under the pointer come after the picker opened. The picker must cover them and
/// take the pointer from them, or the row keeps its hover while the pointer is on the picker.
pub const POPOVER_LEVEL: u8 = 7;

/// The page color in steps from solid to almost clear, for the strips that fade the top edge
/// of the timeline: a row that scrolls out goes pale there and is not cut through.
#[must_use]
pub fn page_fade(t: &Theme) -> [Color; 8] {
    fade(t.page)
}

/// `ground` in steps from solid to almost clear, for the strips that fade an edge of a scroll
/// area that lies on it.
#[must_use]
pub fn fade(ground: Color) -> [Color; 8] {
    // The first strips are all but solid, so a sliver of a line that scrolls out is gone,
    // and what is left of a taller piece thins away.
    [0xFF, 0xF8, 0xE4, 0xC0, 0x94, 0x64, 0x38, 0x14]
        .map(|alpha| Color::rgba(ground.r, ground.g, ground.b, alpha))
}

/// Width of a header icon button that carries a count of `digits` digits right of its glyph:
/// the glyph's square, the digits and the air after them.
#[must_use]
pub fn counted_action(digits: usize) -> f32 {
    if digits == 0 {
        return size::ACTION;
    }
    size::ACTION + digits as f32 * text::body() * DIGIT_WIDTH + space::s()
}

/// Width of a digit of the UI font, as a share of the text size.
const DIGIT_WIDTH: f32 = 0.6;

/// Height of the fade at an edge of a scroll area that has more content beyond it: tall
/// enough that a row cut by the edge fades out and does not read as clipped by the rule, and
/// short enough that a button half under it does not look switched off. At an end of the
/// content there is no fade, so a control there is never under it.
#[must_use]
pub fn fade_height() -> f32 {
    space::l()
}

/// The fade at the cut of the rail's space list: about a whole tile, so a tile cut in half
/// thins out over its visible part and reads as going on under the rule. At half a tile the
/// fade lay on the cut tile's last few pixels only, and a reviewer saw a hard clip.
#[must_use]
pub fn rail_fade() -> f32 {
    size::icon()
}

/// Height of one strip of the fade at the top of the timeline. Eight of them are as tall as
/// a line of body text, so a line cut by the header's rule fades out whole and does not read
/// as a half-visible, clipped line; the fade still never lies on more than one line of a row.
pub const TIMELINE_FADE_STRIP: f32 = 2.5;

/// How many steps a microphone level shows in, from silence to full: the ring of the call's
/// microphone control and the voice recording's meter.
pub const MIC_FILL_STEPS: u8 = 16;

/// The color of one step of the microphone's level: none unless it is the step the level is
/// at, then grey for sound and the green of the speaking mark for speech. The accent means
/// "sends something extra" on the call bar.
#[must_use]
pub fn mic_fill_color(t: &Theme, lit: bool, speaking: bool) -> Color {
    match (lit, speaking) {
        (false, _) => Color::TRANSPARENT,
        (true, false) => t.text_muted,
        (true, true) => t.positive,
    }
}

/// The fill of the selected settings entry: the selected room row's, so the two lists show one
/// selection.
#[must_use]
pub fn selected_nav_fill(t: &Theme) -> Color {
    selected_row_fill(t).unwrap_or(t.selection)
}

/// `wash` laid over `ground`, as the eye sees it.
#[must_use]
pub fn laid_over(wash: Color, ground: Color) -> Color {
    let mix = |w: u8, g: u8| {
        ((u32::from(w) * u32::from(wash.a) + u32::from(g) * (255 - u32::from(wash.a))) / 255) as u8
    };
    Color::rgb(
        mix(wash.r, ground.r),
        mix(wash.g, ground.g),
        mix(wash.b, ground.b),
    )
}

/// Four colors that show a layout in a list: page, surface, text and accent.
pub type Swatch = [Color; 4];
/// Where a split swatch (two layouts' colors) breaks: after the first layout's pair.
pub const SWATCH_HALF: usize = 2;

/// The name of a layout, as it is stored (`ui.layout`) and typed on the scenario runner's
/// `--layout` flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, strum::EnumIter)]
pub enum LayoutId {
    /// Light or Dark, as the operating system says. The default.
    #[default]
    System,
    Light,
    Dark,
    HighContrast,
    Compact,
    Large,
    Night,
}

impl LayoutId {
    /// The stored id.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            LayoutId::System => "system",
            LayoutId::Light => "light",
            LayoutId::Dark => "dark",
            LayoutId::HighContrast => "high-contrast",
            LayoutId::Compact => "compact",
            LayoutId::Large => "large",
            LayoutId::Night => "night",
        }
    }

    /// The layout a stored id names. An id this build does not know is `None`.
    #[must_use]
    pub fn from_code(code: &str) -> Option<LayoutId> {
        let code = code.trim();
        <LayoutId as strum::IntoEnumIterator>::iter().find(|id| id.code() == code)
    }

    /// The layout's id in the catalog: `appearance.layout.<key>`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            LayoutId::System => "system",
            LayoutId::Light => "light",
            LayoutId::Dark => "dark",
            LayoutId::HighContrast => "high_contrast",
            LayoutId::Compact => "compact",
            LayoutId::Large => "large",
            LayoutId::Night => "night",
        }
    }
}

/// Everything a view reads from the theme: colors, spacing, type and the fixed sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub id: LayoutId,
    /// The window's colors: one theme, or a light and a dark one that follow the system.
    pub colors: ThemeMode,
    /// The colors of the rail.
    pub rail: Rail,
    pub space: Spaces,
    pub text: Texts,
    pub size: Sizes,
}

impl Layout {
    /// The built-in layout `id` names.
    #[must_use]
    pub const fn of(id: LayoutId) -> Layout {
        let (colors, rail, space, text, size) = match id {
            LayoutId::System => (
                ThemeMode::system(light(), dark()),
                Rail::INK,
                Spaces::BASE,
                Texts::BASE,
                Sizes::BASE,
            ),
            LayoutId::Light => (
                ThemeMode::Fixed(light()),
                Rail::INK,
                Spaces::BASE,
                Texts::BASE,
                Sizes::BASE,
            ),
            LayoutId::Dark => (
                ThemeMode::Fixed(dark()),
                Rail::INK,
                Spaces::BASE,
                Texts::BASE,
                Sizes::BASE,
            ),
            LayoutId::HighContrast => (
                ThemeMode::Fixed(high_contrast()),
                Rail::HIGH_CONTRAST,
                Spaces::BASE,
                Texts::BASE,
                Sizes::BASE,
            ),
            LayoutId::Compact => (
                ThemeMode::Fixed(light()),
                Rail::INK,
                Spaces::BASE.scaled(0.75),
                Texts::BASE,
                Sizes::BASE.compact(),
            ),
            LayoutId::Large => (
                ThemeMode::Fixed(light()),
                Rail::INK,
                Spaces::BASE,
                Texts::BASE.scaled(1.25),
                Sizes::BASE.scaled(1.25),
            ),
            LayoutId::Night => (
                ThemeMode::Fixed(night()),
                Rail::NIGHT,
                Spaces::BASE,
                Texts::BASE,
                Sizes::BASE,
            ),
        };
        let density = match id {
            LayoutId::Compact => 0.9,
            LayoutId::Large => 1.25,
            _ => 1.0,
        };
        let colors = match colors {
            ThemeMode::Fixed(t) => ThemeMode::Fixed(dense(t, density)),
            ThemeMode::System { light, dark } => ThemeMode::System {
                light: dense(light, density),
                dark: dense(dark, density),
            },
        };
        Layout {
            id,
            colors,
            rail,
            space,
            text,
            size,
        }
    }

    /// The theme the layout has under `scheme`, the window's light or dark setting.
    #[must_use]
    pub fn theme(&self, scheme_dark: bool) -> Theme {
        match self.colors {
            ThemeMode::Fixed(theme) => theme,
            ThemeMode::System { light, dark } => {
                if scheme_dark {
                    dark
                } else {
                    light
                }
            }
        }
    }

    /// Every theme the layout can show.
    #[must_use]
    pub fn themes(&self) -> Vec<Theme> {
        match self.colors {
            ThemeMode::Fixed(theme) => vec![theme],
            ThemeMode::System { light, dark } => vec![light, dark],
        }
    }
}

impl Default for Layout {
    fn default() -> Self {
        Layout::of(LayoutId::System)
    }
}

/// `t` with the padding of its controls scaled by `density`.
const fn dense(t: Theme, density: f32) -> Theme {
    Theme {
        shape: Shape { density, ..t.shape },
        ..t
    }
}

/// `value` times `factor`, to whole pixels.
const fn whole(value: f32, factor: f32) -> f32 {
    (value * factor + 0.5) as i32 as f32
}

/// `value` times `factor`, to half pixels.
const fn half(value: f32, factor: f32) -> f32 {
    ((value * factor * 2.0 + 0.5) as i32) as f32 / 2.0
}

impl Spaces {
    /// Every step scaled by `factor`, to whole pixels except the zero step.
    #[must_use]
    pub const fn scaled(self, factor: f32) -> Spaces {
        Spaces {
            none: self.none,
            xs: whole(self.xs, factor),
            s: whole(self.s, factor),
            m: whole(self.m, factor),
            l: whole(self.l, factor),
            xl: whole(self.xl, factor),
            xxl: whole(self.xxl, factor),
        }
    }
}

impl Texts {
    /// Every size scaled by `factor`, to half pixels.
    #[must_use]
    pub const fn scaled(self, factor: f32) -> Texts {
        Texts {
            caption: half(self.caption, factor),
            body: half(self.body, factor),
            control: half(self.control, factor),
            lead: half(self.lead, factor),
            title: half(self.title, factor),
            display: half(self.display, factor),
        }
    }
}

impl Sizes {
    /// The sizes of things the user points at or reads, scaled by `factor`: the rail, the rows,
    /// the controls, the icons and the room list that holds larger text. Widths of forms,
    /// dialogs and pages stay.
    #[must_use]
    pub const fn scaled(self, factor: f32) -> Sizes {
        Sizes {
            sidebar: whole(self.sidebar, factor),
            icon: whole(self.icon, factor),
            icon_text: whole(self.icon_text, factor),
            glyph: whole(self.glyph, factor),
            glyph_small: whole(self.glyph_small, factor),
            room_list: whole(self.room_list, factor),
            row: whole(self.row, factor),
            row_estimate: whole(self.row_estimate, factor),
            field: whole(self.field, factor),
            call_button: whole(self.call_button, factor),
            account_mark: whole(self.account_mark, factor),
            settings_tabs: whole(self.settings_tabs, factor),
            settings_tabs_narrow: whole(self.settings_tabs_narrow, factor),
            tab: whole(self.tab, factor),
            radio_row: whole(self.radio_row, factor),
            emoji_cell: whole(self.emoji_cell, factor),
            // The avatars grow with the names beside them.
            row_mark: whole(self.row_mark, factor),
            message_avatar: whole(self.message_avatar, factor),
            member_avatar: whole(self.member_avatar, factor),
            ..self
        }
    }

    /// Smaller rows and controls with the same type.
    #[must_use]
    pub const fn compact(self) -> Sizes {
        Sizes {
            row: 30.0,
            row_estimate: 46.0,
            field: 32.0,
            tab: 38.0,
            radio_row: 24.0,
            account_mark: 32.0,
            // Smaller avatars, so the rows are tighter than the standard ones.
            row_mark: 28.0,
            message_avatar: 28.0,
            member_avatar: 28.0,
            ..self
        }
    }
}

thread_local! {
    static CURRENT: RefCell<Layout> = const { RefCell::new(Layout::of(LayoutId::System)) };
    static WINDOW_WIDTH: std::cell::Cell<f32> = const { std::cell::Cell::new(f32::MAX) };
}

/// Below this window width the room's column is too narrow for the message actions at
/// their full size: at the 628px minimum the bar was cut at the pane's left edge.
const COMPACT_BAR_BELOW: f32 = 700.0;
/// The square of one message action in a narrow window.
const COMPACT_ACTION: f32 = 22.0;

/// Notes the window's width for the sizes that follow it. True when the message actions
/// change size with it, so the rows that show them are built again.
pub(crate) fn note_window_width(width: f32) -> bool {
    let before = compact_bar();
    WINDOW_WIDTH.with(|w| w.set(width));
    before != compact_bar()
}

/// The square of one button of the message actions: smaller in a narrow window, so the
/// whole bar fits the room's column.
#[must_use]
pub fn message_action() -> f32 {
    if compact_bar() {
        COMPACT_ACTION
    } else {
        size::TOOLBAR_ACTION
    }
}

/// The height of the floating actions of a message and of each button in them: a little under
/// the buttons' width, so the bar with its outline is no taller than the fill of a row of one
/// line and stands inside the row's top right corner. Half above the row, it covered the end
/// of the row before.
#[must_use]
pub fn message_bar_h() -> f32 {
    if compact_bar() {
        COMPACT_ACTION
    } else {
        size::TOOLBAR_ACTION - space::xs()
    }
}

/// The glyph in a message action's square: the small one in the narrow window's squares.
#[must_use]
pub fn message_action_glyph() -> f32 {
    if compact_bar() {
        size::glyph_small()
    } else {
        size::glyph_nav()
    }
}

fn compact_bar() -> bool {
    WINDOW_WIDTH.with(std::cell::Cell::get) < COMPACT_BAR_BELOW
}

/// Reads the layout this thread's window shows now.
pub fn current<R>(read: impl FnOnce(&Layout) -> R) -> R {
    CURRENT.with(|layout| read(&layout.borrow()))
}

/// The layout this thread's window shows now.
#[must_use]
pub fn layout() -> Layout {
    current(|l| *l)
}

/// Makes `layout` the one the views of this thread read. The [`crate::Ui`] does this when its
/// layout is set and before it builds.
pub(crate) fn install(layout: Layout) {
    // gacast's text areas hold prose (the composer, a topic), so they use the face the rest of
    // the window uses and not the mono face of a source editor.
    schnellui::widgets::set_text_area_face(schnellui::text::FontFace::Sans);
    CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        if *current != layout {
            *current = layout;
        }
    });
}

/// `base` for the rows of a list. A list row is a button to schnellui. It gets the hover of a
/// tab and not a button's: a thin accent tint that stays lighter than a selected row.
pub const fn rows(base: Theme) -> Theme {
    Theme {
        // The wash alone marks the row under the pointer. Its texts keep their own colors,
        // so the digits of an unread pill stay light on the pill.
        interactions: InteractionStates {
            hover: InteractionStyle {
                foreground: None,
                ..base.interactions.hover
            },
            ..base.interactions
        },
        component_interactions: ComponentInteractions::NONE,
        ..base
    }
}

/// `base` for a field that sits inside a container which draws the outline: the field has no
/// outline of its own, at rest or with the keyboard in it. A border around the text inside the
/// container's own border made two boxes, one in the other. The caret says where the keyboard
/// is, as in every chat composer.
pub const fn bare_field(base: Theme) -> Theme {
    Theme {
        outline: base.surface,
        accent: base.surface,
        interactions: InteractionStates {
            // Not the surface color: the toolkit takes a focus border in the accent's color
            // for the accent and darkens it until it shows, which drew a dark box.
            focus: InteractionStyle::border(CLEAR),
            ..base.interactions
        },
        // A bare field lies inside a box that shows hover and focus for it (the composer):
        // no edge of its own under the pointer or with the caret.
        component_interactions: ComponentInteractions {
            editable: Some(InteractionStates {
                hover: InteractionStyle {
                    background: None,
                    foreground: None,
                    border: None,
                },
                focus: InteractionStyle::border(CLEAR),
                active: InteractionStyle {
                    background: None,
                    foreground: None,
                    border: None,
                },
            }),
            ..base.component_interactions
        },
        ..base
    }
}

/// `base` for a clear button that lies over an accent fill, as the composer's Send does over
/// its square: under the pointer and while pressed it takes the wash of a filled button, since
/// an accent tint on an accent fill shows nothing. Its focus ring is the one every control
/// wears: the accent a gap outside the fill, with its halo, so it does not read as a thicker
/// edge of the button.
pub const fn on_fill(base: Theme) -> Theme {
    let ring = base.interactions.focus;
    let states = filled_button_interactions(base.accent, base.text);
    Theme {
        interactions: InteractionStates {
            focus: ring,
            ..base.interactions
        },
        component_interactions: ComponentInteractions {
            button: Some(InteractionStates {
                focus: ring,
                ..states
            }),
            ..base.component_interactions
        },
        ..base
    }
}

/// `base` with circle-making roundness, for the round sidebar icons.
pub const fn round(base: Theme) -> Theme {
    Theme {
        shape: Shape {
            roundness: size::ROUND,
            ..base.shape
        },
        ..base
    }
}

/// `base` with the roundness of a space's icon in the rail: a rounded square. The button
/// over the icon takes it, so the wash under the pointer and the focus ring have the shape.
pub fn squared(base: Theme) -> Theme {
    Theme {
        shape: Shape {
            roundness: space_radius() / BUTTON_RADIUS,
            ..base.shape
        },
        ..base
    }
}

/// Width of a field for a short code, such as the two digits of a sign-in check: room for
/// its label and no more, so the field does not look as if it wanted a sentence.
#[must_use]
pub fn code_field() -> f32 {
    size::dock() / 2.0
}

/// Corner radius of a space's icon in the rail.
#[must_use]
pub fn space_radius() -> f32 {
    (size::icon() * crate::server::SPACE_CORNER).round()
}

/// The corner radius the toolkit gives a button at roundness 1.
const BUTTON_RADIUS: f32 = 4.0;

/// The bar of a poll answer that neither won nor has the user's vote: the accent, halfway to
/// the card, so it reads as the same measure as the strong bar and not as a second, darker one.
#[must_use]
pub fn share_rest(t: &Theme) -> Color {
    let mid = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
    Color::rgb(
        mid(t.accent.r, t.surface.r),
        mid(t.accent.g, t.surface.g),
        mid(t.accent.b, t.surface.b),
    )
}

/// The chip under a verification emoji: half way from the muted surface to the muted text in
/// a dark layout, where a black emoji (the top hat) vanished on the panel, and the muted
/// surface in a light one.
#[must_use]
pub fn emoji_chip(t: &Theme) -> Color {
    if !is_dark(t) {
        return t.surface_muted;
    }
    // A third of the way from the card to the muted text: a black emoji still reads on it, and
    // halfway made the chips the brightest blocks of a dark window.
    let mid = |a: u8, b: u8| ((2 * u16::from(a) + u16::from(b)) / 3) as u8;
    Color::rgb(
        mid(t.surface_muted.r, t.text_muted.r),
        mid(t.surface_muted.g, t.text_muted.g),
        mid(t.surface_muted.b, t.text_muted.b),
    )
}

/// The glyph and count of an open header button on the selection fill: the accent where it
/// reads at 4.5:1 on that fill, the text color where it does not (the pale accent of a dark
/// layout on its blue selection).
#[must_use]
pub fn open_ink(t: &Theme) -> Color {
    if schnellui::widgets::contrast_ratio(t.accent, t.selection) >= 4.5 {
        t.accent
    } else {
        t.text
    }
}

/// Padding that centers a glyph inside a settings tab.
#[must_use]
pub fn tab_inset() -> f32 {
    (size::tab() - size::glyph()) / 2.0
}
/// Width of one sidebar entry: the selection bar, a gap, the round icon.
#[must_use]
pub fn rail_item() -> f32 {
    2.0 * space::xs() + size::icon()
}
/// Width of a rail entry with its unread pill: the pill hangs over the entry's right edge
/// into the rail's padding, so it sits on the rim of the disc and clear of the glyph. It
/// stops one ring short of the rail's edge, so the pill's fill keeps the width of a small
/// gap to the room list and is not cut off by it.
#[must_use]
pub fn rail_item_badged() -> f32 {
    rail_item() + 2.0 * space::xs() - size::BADGE_RING
}
/// Width of the trust banner in the DM list, and of its text.
#[must_use]
pub fn banner_list() -> f32 {
    room_row()
}
#[must_use]
pub fn banner_list_body() -> f32 {
    // Less the card's padding at both sides.
    room_row() - 2.0 * space::m()
}
/// Width of the content of the login card.
#[must_use]
pub fn form_body() -> f32 {
    WIDE_FORM
        .with(|w| w.get())
        .unwrap_or_else(|| size::form() - 2.0 * space::l())
}

thread_local! {
    /// The width a sign-in form takes while the setup wizard builds it: the wizard's card is
    /// wider than the sign-in card, and the form fills its content width.
    static WIDE_FORM: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// Runs `build` with the sign-in forms as wide as the setup wizard's card allows.
pub fn with_wide_form<R>(build: impl FnOnce() -> R) -> R {
    let width = size::content() - 2.0 * space::l();
    let before = WIDE_FORM.with(|w| w.replace(Some(width)));
    let out = build();
    WIDE_FORM.with(|w| w.set(before));
    out
}
/// Width of what the layout editor's preview shows: the rail and the room list side by side,
/// as wide as in the window.
#[must_use]
pub fn preview_inner() -> f32 {
    size::icon() + space::s() * size::PREVIEW_INSETS + room_row()
}
/// Width of the layout editor's preview column: the preview's frame (a small gap round what it
/// shows) in its card and nothing more, so no blank strip stands at its right before the
/// page's edge.
#[must_use]
pub fn preview_column() -> f32 {
    preview_inner() + 2.0 * space::s() + 2.0 * size::HAIRLINE + 2.0 * space::m()
}
/// Width of the card of a file in a message: `size::FILE_CARD` at the base text size, and
/// wider as the text grows, so a file name in the Large layout breaks no sooner.
#[must_use]
pub fn file_card() -> f32 {
    size::FILE_CARD * text::body() / Texts::BASE.body
}
/// Width of the words of a poll in a message: wider than a file card, as a poll's rows carry
/// an answer and its count side by side. Fixed, so the answers wrap at one width and the card
/// does not collapse round rows whose words may wrap.
#[must_use]
pub fn poll_card() -> f32 {
    file_card() * 1.4
}
/// Width of a field or a dropdown in a settings card: every one is as wide, so their right
/// edges line up down the page.
#[must_use]
pub fn settings_field() -> f32 {
    size::device_pick()
}
/// A menu's row: as tall as a field less the small gap, a target the size of a button's.
#[must_use]
pub fn menu_row() -> f32 {
    size::field() - space::xs()
}
/// The smallest window: the rail, the room list and a room pane that still holds its header.
/// Narrower, the pane was cut at the window's edge.
#[must_use]
pub fn window_min() -> (f32, f32) {
    (size::list_alone(), WINDOW_MIN_H)
}
/// The smallest window height: a dialog and its buttons still fit.
const WINDOW_MIN_H: f32 = 480.0;
/// Width of the number field of a power level requirement: room for four digits, and never
/// under the toolkit's narrowest field (120 and its two side pads), which the field takes
/// anyway. The read-only value's column has this width too, so both start at one x.
#[must_use]
pub fn level_field() -> f32 {
    (size::field() * 2.0).max(LEVEL_FIELD_MIN)
}
/// The toolkit's narrowest text field with its side pads.
const LEVEL_FIELD_MIN: f32 = 136.0;
/// Width of the role choice of a power level requirement ("Moderators (50)") and of the
/// column it stands in: the number field's width and room for the dropdown's arrow, so the
/// longest role name in German fits on one line. No wider, so the actions beside it keep
/// their room: at a whole field more, "Notify the whole room with @room" ran into it.
#[must_use]
pub fn level_choice() -> f32 {
    level_field() + space::l()
}
/// The room between Go back and the red button of a risky step: a wide gap, so the
/// destructive button is not hit by a click meant for the way back.
#[must_use]
pub fn risky_gap() -> f32 {
    space::xl()
}
/// Width of the content of the profile card.
#[must_use]
pub fn content_body() -> f32 {
    size::content() - 2.0 * space::l()
}
/// Width of a room row inside the room list column.
#[must_use]
pub fn room_row() -> f32 {
    size::room_list() - 2.0 * space::s()
}
/// Width of a row inside the room list's scroll area. The area runs into the column's right
/// padding and keeps the strip of its scrollbar at its right edge, so the bar stands beside
/// the rows and not over their times, counts and call controls.
#[must_use]
pub fn room_list_row() -> f32 {
    room_row() + space::s() - size::GUTTER
}
/// Height of the name line of a room row that has a second line under it: the last message
/// or the call marker. The second line adds its own height.
#[must_use]
pub fn row_title() -> f32 {
    text::body() + space::l()
}
/// Width of the filter field above the room list: the whole row. The button that empties it
/// sits inside its right end.
#[must_use]
pub fn room_filter() -> f32 {
    room_row()
}
/// Width of each button of the welcome pane: the longest of the three labels fits in every
/// language, and all three are as wide.
#[must_use]
pub fn welcome_action() -> f32 {
    size::settings_tabs() + 1.5 * size::field()
}
/// Width of the column of a page that has the pane to itself, Home, Explore and a server's
/// page: the head, the cards, the search row and the list all take it. It is the room's and
/// Settings' column too, so every page of the pane starts at one left edge: at 640 pixels
/// against the room's 800 the edge jumped from page to page in a wide window.
#[must_use]
pub fn page_column() -> f32 {
    size::reading()
}

/// Most width of the Explore page: the page column and the strip its list keeps free for
/// the scrollbar.
#[must_use]
pub fn explore_page() -> f32 {
    page_column() + size::GUTTER
}
/// Width of the search field of Explore: what the page column has left beside "on", the
/// Server field and Search, with one small gap between each.
#[must_use]
pub fn explore_search() -> f32 {
    page_column() - explore_server() - button_min() - 2.0 * space::s()
}
/// Width of the Server field beside the search field of Explore.
#[must_use]
pub fn explore_server() -> f32 {
    size::dock() / 2.0 + space::xxl()
}
/// Least width of a button that stands alone at the end of a row, so a short word such as
/// Join is not a square.
#[must_use]
pub fn button_min() -> f32 {
    2.0 * size::field() + space::l()
}
/// How far under a header's icon button its tooltip stands: past the rule under the header,
/// which crossed the tooltip's top edge at the toolkit's own gap.
#[must_use]
pub fn header_tip_clear() -> f32 {
    space::l() + space::s()
}
/// Least width of the buttons at the right of an extension's permissions, so a column of them
/// has one left edge and not a ragged one.
#[must_use]
pub fn grant_button() -> f32 {
    5.0 * size::field() - space::s()
}
/// Height of the line of small marks under a title: a small glyph beside a caption.
#[must_use]
pub fn title_marks() -> f32 {
    size::glyph_small()
}
/// Most width of a list that has the page to itself. Wider, and the eye loses the line
/// between a name on the left and its button on the right.
#[must_use]
pub fn page_list() -> f32 {
    size::content() + size::dock()
}
/// Width of an invite's text: a room row less the inset a `ListRow` keeps.
#[must_use]
pub fn invite_body() -> f32 {
    room_row() - 2.0 * space::m()
}
/// Width of a text column inside the dialog.
#[must_use]
pub fn dialog_body() -> f32 {
    size::dialog() - 2.0 * space::l()
}
/// Width of a source in the screen picker: two to a row of the dialog body. The core gives no
/// picture of a source, so the tile carries its kind as a large glyph and its name under it.
#[must_use]
pub fn picker_tile_w() -> f32 {
    ((dialog_body() - space::s()) / 2.0).floor()
}
/// A call tile narrower than this is a thumbnail and its avatar gets the small ring. Tiles
/// stretched or shrunk a few pixels to fill the card keep the ring of their size.
#[must_use]
pub fn thumb_tile_below() -> f32 {
    ((size::thumb_w() + size::tile_w()) / 2.0).floor()
}
/// Height of a source in the screen picker: a screen's shape.
#[must_use]
pub fn picker_tile_h() -> f32 {
    (picker_tile_w() * 9.0 / 16.0).floor()
}
/// The glyph that names a source's kind in the screen picker.
#[must_use]
pub fn picker_glyph() -> f32 {
    2.0 * size::glyph()
}
/// Width of the fields of the New room form: the dialog body less the strip of the scrollbar
/// and the air that keeps the bar 8 px off the fields.
#[must_use]
pub fn dialog_form() -> f32 {
    dialog_body() - size::SCROLLBAR - space::xs()
}
/// Width of a text field in a dialog form that has its Save button beside it on the same
/// line.
pub fn dialog_form_field_with_button() -> f32 {
    dialog_form() - size::field() * 3.0
}
/// Width of the Save button beside such a field: the rest of the line, so every Save of a
/// form has one width and one right edge.
#[must_use]
pub fn dialog_form_save() -> f32 {
    dialog_form() - dialog_form_field_with_button() - space::s()
}
/// About the height of the whole New room form with its Type choice, its access choices and
/// Advanced options closed: a scroll area shorter than this packs the form closer.
#[must_use]
pub fn room_form_whole() -> f32 {
    35.0 * space::l()
}
/// Height of the scroll area of the New room form in a window `window_h` high. The dialog
/// grows with the window, between half the layout's form height and a height past which the
/// form has nothing more to show. A window of unknown height gets the layout's form height.
#[must_use]
pub fn room_form_height(window_h: f32) -> f32 {
    if window_h <= 0.0 {
        return size::room_form();
    }
    // What the dialog has around the form: its title, the line under it, the paddings, the
    // row of buttons, which is one control high, and air between the dialog and the window.
    // The air is small: in a short window every choice of a group should fit at once.
    // The forms are as tall as their content up to this, so a tall window shows them whole.
    (window_h - 144.0 - size::field()).clamp(size::room_form() / 2.0, 1400.0)
}
/// Width of the call bar: a room row, the full width of the room list column inside its padding.
#[must_use]
pub fn call_bar() -> f32 {
    room_row()
}
/// How much further off a tooltip of the call dock's controls stands: the height of the
/// dock's state line and the gap under it, so the tooltip lies over the line's top edge and
/// not across "In call".
#[must_use]
pub fn dock_tip_clear() -> f32 {
    size::header()
}
/// Milliseconds in a second, for a clock that counts in seconds.
pub const MS_PER_SECOND: u64 = 1000;
/// The outer edge of a ring of `RING_WIDTH` around something `inner` wide or high.
#[must_use]
pub fn ringed(inner: f32) -> f32 {
    inner + 2.0 * size::RING_WIDTH
}
/// How far a focus ring reaches past the edge of the control it marks: its width and its
/// gap. A control at the end of a ruled bar stands in by this much, so its ring ends on the
/// rule's line.
#[must_use]
pub fn focus_reach() -> f32 {
    schnellui::widgets::FOCUS_RING_W + schnellui::widgets::FOCUS_RING_GAP
}
/// Inner size of a picture `outer` across in a ring that stands `inset` in from its edge.
#[must_use]
pub fn framed_inner(outer: f32, inset: f32) -> f32 {
    ring_inner(outer) - 2.0 * inset
}
/// Inner size of an avatar disc `outer` across, inside its ring.
#[must_use]
pub fn ring_inner(outer: f32) -> f32 {
    outer - 2.0 * size::RING_WIDTH
}
/// `base` for the rows of the room list, the overview and a picker: [`rows`] with a thin share
/// of the selection's fill under the pointer. The hued grey of [`list_wash`] there read as a
/// second, heavier kind of selection right beside the periwinkle one; in the selection's hue
/// the row under the pointer is plainly the same kind of mark, and much weaker. At half the
/// selection (1.25:1 on the light list against the selection's 1.56:1) a reviewer still
/// found the two too close, so the share is the least that lifts the row
/// [`LIST_HOVER_STEP`] off the list in each layout.
#[must_use]
pub fn list_rows(base: Theme) -> Theme {
    let rows = rows(base);
    let half = Color::rgba(
        base.selection.r,
        base.selection.g,
        base.selection.b,
        list_hover_share(&base),
    );
    Theme {
        interactions: InteractionStates {
            hover: InteractionStyle {
                background: Some(half),
                ..rows.interactions.hover
            },
            ..rows.interactions
        },
        ..rows
    }
}
/// Fill and ink of the filled button that ends a question about taking something away, such
/// as Leave: the attention color where white reads on it, else the hang-up red, which is a
/// saturated red in a dark window too. Deepening the pale attention red of a dark layout
/// until white read on it gave a dull brown that did not look like a warning.
#[must_use]
pub fn danger_fill(t: &Theme) -> (Color, Color) {
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    if schnellui::widgets::contrast_ratio(white, t.attention) >= 4.5 {
        (t.attention, white)
    } else {
        (HANG_UP, white)
    }
}
/// Width of the spinner and the word that stand where a row's Join button was while the
/// room is being joined.
#[must_use]
pub fn joining_mark() -> f32 {
    button_min() + size::glyph_small() + space::s()
}
/// The least width the words of a row of Browse rooms keep beside its buttons. Where the
/// pane leaves less, the buttons go under the words.
#[must_use]
pub fn browse_words() -> f32 {
    size::room_list()
}
/// Edge of the picture in the head of a space's overview: a step over the rail's entry.
#[must_use]
pub fn overview_face() -> f32 {
    size::icon() + space::m()
}
/// Width of the overview's column under which the head stacks its actions under the words
/// and the browse page stacks a row's buttons under its text.
#[must_use]
pub fn stack_under() -> f32 {
    size::dialog()
}
/// Height of the bar in the rail's strip beside the open entry: a pill a little shorter than
/// the entry.
#[must_use]
pub fn rail_bar() -> f32 {
    size::icon() - 2.0 * space::xs()
}
/// Edge of the dot in the rail's strip beside a space with unread messages: small and round,
/// so it is never read as a short piece of the open entry's bar.
#[must_use]
pub fn rail_dot() -> f32 {
    space::s() - space::xs() / 2.0
}
/// The edge of a box to tick in a picker: the muted text color, 3:1 or more on a card in
/// every layout, where the outline's grey came out under that on a thin line.
#[must_use]
pub fn tick_edge(t: &Theme) -> Theme {
    Theme {
        outline: t.text_muted,
        ..*t
    }
}
/// Height of a picker's list of `rows` rows: as tall as they are, between two rows, so the
/// empty line has room, and `size::dialog_list()`. More rows scroll.
#[must_use]
pub fn picker_list(rows: usize) -> f32 {
    let row = size::field() + space::xs();
    let most = (size::dialog_list() / row).floor();
    (rows as f32).clamp(2.0, most) * row
}
// ---- The timeline, its messages and the composer ----

/// The fade at the timeline's edges while more messages lie beyond them: half again the
/// page's, so the lines of a row cut by the edge are mostly gone at the cut and the row
/// reads as going on under the room's bar or the call card, not as sliced off.
#[must_use]
pub fn timeline_fade() -> f32 {
    timeline_fade_r5()
}

/// Width of the accent edge of the user's own reaction: twice a hairline, so it is told
/// from the others by its edge as well as by its fill, also where the fill is faint.
pub const OWN_REACTION_EDGE: f32 = 2.0;

/// How much of the caution's amber a message that mentions the user is washed with, of 255,
/// on a light page and on a dark one. The card-surface mix it had stood about 1.05 to 1 from
/// the page, so only the rule at its edge marked the row.
const MENTION_WASH: u8 = 0x3A;

/// The ground of a message row that mentions the user: an amber laid over the page, a clear
/// step from it in every layout (see [`mention_wash_r5`]).
#[must_use]
pub fn mention_wash(t: &Theme) -> Color {
    mention_wash_r5(t)
}

/// How far the typing line stands in from the timeline's left edge: to where the words of
/// the messages start, past the row's inset, the avatar and the gap after it.
#[must_use]
pub fn typing_indent() -> f32 {
    space::s() + size::message_avatar() + space::m()
}

/// Edge of the round Play and Pause button of an audio clip and of a video's controls: a
/// target as large as a toolbar's, with a visible disc, where a bare triangle had none.
pub const PLAY_ROUND: f32 = 32.0;

/// The least height of a bar of a voice message's waveform. A silent stretch draws short
/// bars, not the 3 pixel squares that read as a dotted line on the seek bar under them.
pub const WAVE_BAR_MIN: f32 = 8.0;

/// Height of a waveform bar for `share` of the loudest sample, from [`WAVE_BAR_MIN`] up to
/// the seek bar's height.
#[must_use]
pub fn wave_bar_h(share: f32) -> f32 {
    WAVE_BAR_MIN + share.clamp(0.0, 1.0) * (size::AUDIO_SEEK_H - WAVE_BAR_MIN)
}

/// Width of the composer's tools before the text: Attach, Location and Poll with the gaps
/// between them, or the one "+" of a narrow pane. While a message is edited the tools are
/// gone and a gap this wide stands in their place, so the text starts where it did.
#[must_use]
pub fn composer_tools_w(tight: bool) -> f32 {
    if tight {
        size::ACTION
    } else {
        3.0 * size::ACTION + 2.0 * space::xs()
    }
}

/// How far the emoji picker stands in from the composer's right end: its right edge is the
/// Emoji button's, so it reads as that button's popover, and its scrollbar stands well clear
/// of the timeline's. What lies right of the button: the gap and the spacer before Send, Send,
/// the gap and the spacer after it, the field's padding and the frame's two lines.
#[must_use]
pub fn picker_inset() -> f32 {
    6.0 * space::xs() + size::ACTION + 2.0 * size::HAIRLINE
}

/// Height up to which the create-poll form's question and answers grow before they scroll:
/// the dialog's list height less the results choice under them, its label and two radios,
/// with room for the two error lines of a refused form, which otherwise cut "Add an answer"
/// at the scroller's edge.
#[must_use]
pub fn poll_answers_tall() -> f32 {
    size::dialog_list_tall() - space::xxl() - space::xl()
}

// ---- end of the timeline block ----

// ---- calls additions ----

/// How much black lies over the hang-up pill under the pointer, of 255: the same red two
/// steps deeper, about #8A1C1C. At #A12020 the change was too small to see under the pointer.
const HANG_UP_HOVER: u8 = 0x48;
/// The same while it is pressed.
const HANG_UP_PRESSED: u8 = 0x68;

/// `base` for the button over the hang-up pill: under the pointer and while pressed it darkens
/// the red with black, in every layout. The accent's wash of the other call controls turned
/// it magenta. Its focus ring is the one every control wears, a gap outside the red.
#[must_use]
pub fn hang_up_button(base: Theme) -> Theme {
    let filled = on_fill(base);
    let shade = |alpha: u8| InteractionStyle::background(Color::rgba(0, 0, 0, alpha));
    let states = InteractionStates {
        hover: shade(HANG_UP_HOVER),
        active: shade(HANG_UP_PRESSED),
        ..filled
            .component_interactions
            .button
            .unwrap_or(filled.interactions)
    };
    Theme {
        component_interactions: ComponentInteractions {
            button: Some(states),
            ..filled.component_interactions
        },
        ..filled
    }
}

/// The fill of a level meter that shows sound getting through: the positive green, not the
/// accent, which made the meters read as progress bars.
#[must_use]
pub fn level_ink(t: &Theme) -> Color {
    t.positive
}

// ---- end calls additions ----
// ---- timeline additions ----

/// Height of the Forward dialog's room list in a window `window_h` high: whole rows, up to
/// about 360 pixels, so the list uses the room the window has under the dialog. The rest of
/// the dialog (title, help, the message, the filter, a failure and the buttons) takes about
/// ten rows; a short window or large text gives the list less, down to the usual list.
#[must_use]
pub fn forward_list(window_h: f32) -> f32 {
    let row = size::field();
    let room = dialog_window(window_h) - 2.0 * DIALOG_EDGE - 10.0 * row;
    let tall = room.clamp(size::dialog_list(), 360.0_f32.max(size::dialog_list()));
    (tall / row).floor() * row
}

/// The most a pasted picture's preview takes in the Send picture dialog, in pixels: the
/// dialog's width and about half the height of a small window.
#[must_use]
pub fn paste_preview() -> (u32, u32) {
    (dialog_body() as u32, 280)
}

/// Width of the keys column of the Keyboard shortcuts card: room for "Alt+Shift+Down".
#[must_use]
pub fn shortcut_keys() -> f32 {
    210.0
}

/// Height of a row of the Go to dialog: the room's name over the list it is in, and the line
/// under the second one.
#[must_use]
pub fn switch_row() -> f32 {
    row_title() + text::caption() + space::s()
}

/// How many rows the Go to dialog shows in a window `window_h` high: as many as fit under
/// its title, field and the line that names the keys, from four up to eight. Typing narrows
/// them, so the list never scrolls.
#[must_use]
pub fn switch_rows(window_h: f32) -> usize {
    let room = dialog_window(window_h) - 2.0 * DIALOG_EDGE - 6.0 * size::field();
    ((room / switch_row()).floor().max(4.0) as usize).min(8)
}

/// The air above and under the typing line, so its words stand clear of the last message and
/// of the rule above the composer.
#[must_use]
pub fn typing_pad() -> f32 {
    space::xs()
}

/// The "Not encrypted" pill of a room in the Forward dialog: the caution's amber on its own
/// tint, as a warning, since the copy of a message goes there in the clear.
#[must_use]
pub fn clear_room_pill(t: &Theme) -> (Color, Color) {
    let amber = caution(t);
    (
        laid_over(
            Color::rgba(amber.r, amber.g, amber.b, MENTION_WASH),
            t.surface,
        ),
        amber,
    )
}

/// The tint behind words an edit added, in the edit history: the positive green laid thin over
/// the dialog's surface, so the words keep the text ink's contrast.
#[must_use]
pub fn edit_added(t: &Theme) -> Color {
    let green = t.positive;
    let wash = if is_dark(t) {
        EDIT_WASH_DARK
    } else {
        EDIT_WASH_LIGHT
    };
    laid_over(Color::rgba(green.r, green.g, green.b, wash), t.surface)
}

/// Width of the menu that More opens under a message's actions: room for "Copy text" and
/// its German words beside the icon.
#[must_use]
pub fn message_menu() -> f32 {
    200.0
}

/// A hidden spoiler: the page's color on the muted ink, a dark block in a light layout and a
/// light one in a dark layout, so it reads as covered and not as selected text. 5:1 and more.
#[must_use]
pub fn spoiler_cover(t: &Theme) -> (Color, Color) {
    (t.text_muted, t.page)
}

/// The faint tint a spoiler keeps once shown.
#[must_use]
pub fn spoiler_shown(t: &Theme) -> Color {
    // Half again the chip of inline code: at a third of it the shown words read as plain
    // text, and on the row under the pointer the tint was gone in the row's own wash; at
    // twice it the words sat on a mid grey.
    laid_over(Color::rgba(t.text.r, t.text.g, t.text.b, 0x24), t.page)
}

/// The chip behind inline code: a thin wash of the text ink over the page. In high contrast
/// that wash was a near-black block on the black page: there the chip is the least grey that
/// stands 3:1 off the page, and white words keep about 7:1 on it. A span has no edge of its
/// own to draw, as a panel chip has ([`chip_edge`]).
#[must_use]
pub fn code_chip(t: &Theme) -> Color {
    if is_high_contrast(t) {
        return (1..=u8::MAX)
            .map(|share| laid_over(Color::rgba(t.text.r, t.text.g, t.text.b, share), t.page))
            .find(|&fill| schnellui::widgets::contrast_ratio(fill, t.page) >= HC_EDGE)
            .unwrap_or(t.text_muted);
    }
    laid_over(Color::rgba(t.text.r, t.text.g, t.text.b, 0x18), t.page)
}

/// The edge of a chip or a quiet panel filled with `fill`: the fill itself, so it shows no
/// edge, except in high contrast, where the muted fills are near-black on the black page and
/// the chip drew nothing at all. There it is the outline, 3:1 or more on every ground.
#[must_use]
pub fn chip_edge(t: &Theme, fill: Color) -> Color {
    if is_high_contrast(t) { t.outline } else { fill }
}

/// The least contrast of an edge or a chip against the ground in high contrast.
const HC_EDGE: f32 = 3.0;

/// How many rows at the timeline's end open a message's menu above its actions instead of
/// under them: the menu under the last rows ran past the list's bottom edge.
pub const MENU_UP_ROWS: usize = 4;

/// How far above its row the layer of a menu that opens upward may reach: more than the
/// tallest menu of a message.
#[must_use]
pub fn menu_up_reach() -> f32 {
    400.0
}

/// The round Play button over a video: a near-black disc under a white glyph, in every
/// layout, so it stands out on a light poster, a dark one and the empty place alike. A
/// see-through one let the picture's placeholder mark show through it.
#[must_use]
pub fn video_play_disc() -> (Color, Color) {
    (Color::rgb(0x22, 0x24, 0x2C), Color::rgb(0xFF, 0xFF, 0xFF))
}

/// How far the message actions reach above the top edge of their row's fill: half their
/// height with the outline, so the bar's middle lies on that edge.
#[must_use]
pub fn message_bar_straddle() -> f32 {
    (message_bar_h() + 2.0 * size::HAIRLINE) / 2.0
}

/// How tall the layer of a menu that opens upward is when its bar starts `bar_up` above the
/// row: from [`menu_up_reach`] above the row down to the foot of the bar and its outline.
#[must_use]
pub fn menu_up_layer(bar_up: f32) -> f32 {
    menu_up_reach() - bar_up + message_bar_h() + 2.0 * size::HAIRLINE
}

/// The most words of a version the edit history compares. Past it the whole text counts as
/// changed, so a long message cannot make the dialog slow.
pub const EDIT_DIFF_MOST: usize = 400;

// ---- end timeline additions ----

// ---- timeline r2 additions ----

/// The tint and the ink of words an edit removed, in the edit history: the attention red laid
/// thin over the dialog's surface, as the added words have the green, so the struck words stay
/// readable at the body's size instead of fading into the muted grey.
#[must_use]
pub fn edit_removed(t: &Theme) -> (Color, Color) {
    let red = t.attention;
    // The words in the text color: red on the red wash fell to 4:1 in the dark layouts, and
    // the strike and the wash already say they went.
    (
        laid_over(Color::rgba(red.r, red.g, red.b, MENTION_WASH), t.surface),
        t.text,
    )
}

/// The most the opened pinned list takes of a window `window_h` high: two fifths, in whole
/// rows, and never under three rows. More pins scroll inside the strip.
#[must_use]
pub fn pins_list_most(window_h: f32) -> f32 {
    let row = size::ACTION + size::HAIRLINE;
    let most = (window_h * 0.4 / row).floor().max(3.0);
    most * row
}

/// The ground of a notice above the composer, such as a microphone that did not open: the
/// attention red laid thin over the page, so the red words on it keep their contrast.
#[must_use]
pub fn composer_notice(t: &Theme) -> Color {
    let red = t.attention;
    laid_over(Color::rgba(red.r, red.g, red.b, MENTION_WASH / 2), t.page)
}

// ---- end timeline r2 additions ----

// ---- timeline r3 additions ----

/// The width of the latitude and of the longitude field of the Share location dialog: half
/// the dialog's line each, with the gap of a row between them.
#[must_use]
pub fn location_half() -> f32 {
    (dialog_body() - space::s()) / 2.0
}

/// `base` for the title row of a card the whole of which is one thing to click, as a search
/// hit is: the card has the wash under the pointer, so the row draws none of its own, which
/// lit the title alone and left the words under it looking inert.
#[must_use]
pub const fn card_rows(base: Theme) -> Theme {
    let rows = rows(base);
    Theme {
        interactions: InteractionStates {
            hover: InteractionStyle {
                background: Some(CLEAR),
                ..rows.interactions.hover
            },
            ..rows.interactions
        },
        ..rows
    }
}

// ---- end timeline r3 additions ----

// ---- onboarding additions ----

/// The mark over a state of a whole list (a page that failed, a space with no rooms): large
/// enough to read as the page's picture, not as an icon in a line.
#[must_use]
pub fn state_mark() -> f32 {
    size::glyph() * 2.0
}

// ---- end onboarding additions ----

// ---- settings r4 additions ----

/// The size of the window's text, rows and controls. It goes with any colors: Large text in
/// Dark keeps Dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, strum::EnumIter)]
pub enum SizeId {
    #[default]
    Standard,
    Compact,
    Large,
}

impl SizeId {
    /// The word the stored layout id carries after its colors: `dark+large`. Standard has
    /// none, so a stored id from before the sizes were their own choice reads the same.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            SizeId::Standard => "standard",
            SizeId::Compact => LayoutId::Compact.code(),
            SizeId::Large => LayoutId::Large.code(),
        }
    }

    /// The size a stored word names. A word this build does not know is `None`.
    #[must_use]
    pub fn from_code(code: &str) -> Option<SizeId> {
        let code = code.trim();
        <SizeId as strum::IntoEnumIterator>::iter().find(|size| size.code() == code)
    }
}

impl LayoutId {
    /// The colors and the size a built-in id stands for. Compact and Large were sizes of the
    /// light colors before the size became a choice of its own, so a stored `large` still
    /// opens light and large.
    #[must_use]
    pub const fn split(self) -> (LayoutId, SizeId) {
        match self {
            LayoutId::Compact => (LayoutId::Light, SizeId::Compact),
            LayoutId::Large => (LayoutId::Light, SizeId::Large),
            colors => (colors, SizeId::Standard),
        }
    }

    /// Whether the id names a set of colors. Compact and Large name sizes.
    #[must_use]
    pub const fn is_colors(self) -> bool {
        !matches!(self, LayoutId::Compact | LayoutId::Large)
    }
}

/// The id the app stores for colors and a size: `dark`, or `dark+large`. `colors` is a
/// built-in id or a custom one (`custom:<uuid>`).
#[must_use]
pub fn layout_code(colors: &str, size: SizeId) -> String {
    match size {
        SizeId::Standard => colors.to_owned(),
        size => format!("{colors}{SIZE_MARK}{}", size.code()),
    }
}

/// The colors part and the size of a stored id. An id with no size, or with a size this build
/// does not know, has the standard one. A bare `compact` or `large` is light at that size.
#[must_use]
pub fn split_layout_code(code: &str) -> (&str, SizeId) {
    let code = code.trim();
    if let Some((colors, size)) = code.rsplit_once(SIZE_MARK) {
        return (colors.trim(), SizeId::from_code(size).unwrap_or_default());
    }
    match LayoutId::from_code(code).map(LayoutId::split) {
        Some((colors, size)) if size != SizeId::Standard => (colors.code(), size),
        _ => (code, SizeId::Standard),
    }
}

/// What sets the size apart from the colors in a stored id.
const SIZE_MARK: char = '+';

impl Layout {
    /// The layout at `size`: its spacing, type, fixed sizes and the padding of its controls.
    /// The colors stay. Standard is the layout as built.
    #[must_use]
    pub fn sized(self, size: SizeId) -> Layout {
        let (space, text, sizes, density) = match size {
            SizeId::Standard => (Spaces::BASE, Texts::BASE, Sizes::BASE, 1.0),
            SizeId::Compact => (
                Spaces::BASE.scaled(COMPACT_SPACE),
                Texts::BASE,
                Sizes::BASE.compact(),
                COMPACT_DENSITY,
            ),
            SizeId::Large => (
                Spaces::BASE,
                Texts::BASE.scaled(LARGE_SCALE),
                Sizes::BASE.scaled(LARGE_SCALE),
                LARGE_SCALE,
            ),
        };
        let colors = match self.colors {
            ThemeMode::Fixed(t) => ThemeMode::Fixed(dense(t, density)),
            ThemeMode::System { light, dark } => ThemeMode::System {
                light: dense(light, density),
                dark: dense(dark, density),
            },
        };
        Layout {
            colors,
            space,
            text,
            size: sizes,
            ..self
        }
    }
}

/// A license expression longer than this many characters may be cut short on its row of the
/// Licenses page, so the open group starts with it whole.
pub const LONG_LICENSE: usize = 60;

/// How much of the standard spacing Compact keeps.
const COMPACT_SPACE: f32 = 0.75;
/// The padding of Compact's controls, of the standard one.
const COMPACT_DENSITY: f32 = 0.9;
/// How much larger Large's type, controls and padding are.
const LARGE_SCALE: f32 = 1.25;

#[cfg(test)]
mod size_tests {
    use super::*;
    use strum::IntoEnumIterator as _;

    /// The old Compact and Large are the light colors at that size, to the pixel.
    #[test]
    fn a_size_on_light_is_the_old_layout_of_that_name() {
        for id in [LayoutId::Compact, LayoutId::Large] {
            let (colors, size) = id.split();
            let sized = Layout::of(colors).sized(size);
            let old = Layout::of(id);
            assert_eq!(sized.space, old.space);
            assert_eq!(sized.text, old.text);
            assert_eq!(sized.size, old.size);
            assert_eq!(sized.colors, old.colors, "{id:?}");
        }
    }

    /// Every set of colors keeps its colors at every size, and Standard changes nothing.
    #[test]
    fn a_size_keeps_the_colors() {
        for id in LayoutId::iter().filter(|id| id.is_colors()) {
            assert_eq!(Layout::of(id).sized(SizeId::Standard), Layout::of(id));
            for size in SizeId::iter() {
                let sized = Layout::of(id).sized(size);
                assert_eq!(sized.id, id);
                assert_eq!(sized.theme(true).page, Layout::of(id).theme(true).page);
                assert_eq!(sized.theme(false).text, Layout::of(id).theme(false).text);
            }
        }
        let large = Layout::of(LayoutId::Dark).sized(SizeId::Large);
        assert_eq!(large.text, Layout::of(LayoutId::Large).text);
    }

    /// A stored id reads back as its colors and size, and the ids stored before the sizes
    /// were their own choice read as they did.
    #[test]
    fn stored_ids_read_back() {
        for id in LayoutId::iter().filter(|id| id.is_colors()) {
            for size in SizeId::iter() {
                let code = layout_code(id.code(), size);
                assert_eq!(split_layout_code(&code), (id.code(), size), "{code}");
            }
        }
        assert_eq!(layout_code("dark", SizeId::Standard), "dark");
        assert_eq!(split_layout_code("large"), ("light", SizeId::Large));
        assert_eq!(split_layout_code("compact"), ("light", SizeId::Compact));
        assert_eq!(split_layout_code(" night "), ("night", SizeId::Standard));
        assert_eq!(
            split_layout_code("custom:0a1b2c3d+large"),
            ("custom:0a1b2c3d", SizeId::Large)
        );
        assert_eq!(split_layout_code("dark+huge"), ("dark", SizeId::Standard));
    }
}

// ---- end settings r4 additions ----

#[cfg(test)]
mod layout_tests {
    use super::*;
    use schnellui::widgets::contrast_ratio;
    use strum::IntoEnumIterator as _;

    /// The least contrast ratio of body text on the grounds it sits on, by layout.
    fn body_floor(id: LayoutId) -> f32 {
        if id == LayoutId::HighContrast {
            7.0
        } else {
            4.5
        }
    }

    fn check(what: &str, ratio: f32, floor: f32, failures: &mut Vec<String>) {
        if ratio < floor {
            failures.push(format!("{what}: {ratio:.2}:1, needs {floor}:1"));
        }
    }

    #[test]
    fn every_built_in_layout_passes_its_contrast_rules() {
        let mut failures = Vec::new();
        for id in LayoutId::iter() {
            let layout = Layout::of(id);
            let floor = body_floor(id);
            for (n, t) in layout.themes().into_iter().enumerate() {
                let at = |what: &str| format!("{} #{n} {what}", id.code());
                for (ground, name) in [
                    (t.surface, "surface"),
                    (t.surface_muted, "muted surface"),
                    (t.page, "page"),
                ] {
                    check(
                        &at(&format!("text on {name}")),
                        contrast_ratio(t.text, ground),
                        floor,
                        &mut failures,
                    );
                    check(
                        &at(&format!("muted text on {name}")),
                        contrast_ratio(t.text_muted, ground),
                        floor,
                        &mut failures,
                    );
                }
                check(
                    &at("text on the selection"),
                    contrast_ratio(t.text, t.selection),
                    floor,
                    &mut failures,
                );
                // The preview line of a selected room row.
                check(
                    &at("muted text on the selection"),
                    contrast_ratio(t.text_muted, t.selection),
                    4.5,
                    &mut failures,
                );
                // A selected settings tab's label and a banner's title on the selection.
                check(
                    &at("selected label on the selection"),
                    contrast_ratio(on_selection(&t), t.selection),
                    4.5,
                    &mut failures,
                );
                check(
                    &at("selected label on the selected tab"),
                    contrast_ratio(on_selection(&t), selected_nav_fill(&t)),
                    4.5,
                    &mut failures,
                );
                let (fill, ink) = badge(&t);
                check(
                    &at("unread pill"),
                    contrast_ratio(ink, fill),
                    4.5,
                    &mut failures,
                );
                check(
                    &at("unread pill on the surface"),
                    contrast_ratio(fill, t.surface),
                    3.0,
                    &mut failures,
                );
                let (fill, ink) = strong_fill(t.attention);
                check(
                    &at("mention pill"),
                    contrast_ratio(ink, fill),
                    4.5,
                    &mut failures,
                );
                for seed in [
                    "@a:x", "@b:x", "@c:x", "@d:x", "@e:x", "@f:x", "@g:x", "@h:x", "@i:x",
                ] {
                    for (ground, on) in [
                        (t.page, "page"),
                        (t.surface, "surface"),
                        (laid_over(row_tint(&t), t.page), "a tinted row"),
                    ] {
                        check(
                            &at(&format!("sender name of {seed} on {on}")),
                            contrast_ratio(sender_ink(&t, seed), ground),
                            4.5,
                            &mut failures,
                        );
                    }
                    // The disc of an avatar keeps an edge on a selected row and on a row
                    // under the pointer, on a card and on the room list.
                    for (surface, place) in [(t.surface, "a card"), (list_surface(&t), "the list")]
                    {
                        let on = Theme { surface, ..t };
                        let disc = avatar_tint(&on, seed);
                        for (ground, what) in [
                            (t.selection, "the selection"),
                            (laid_over(row_tint(&t), surface), "a tinted row"),
                            (
                                over(
                                    t.interactions.hover.background.expect("a hover wash"),
                                    surface,
                                ),
                                "a row under the pointer",
                            ),
                        ] {
                            if !has_edge(disc, ground) {
                                failures.push(at(&format!(
                                    "avatar of {seed} of {place} on {what}: no edge"
                                )));
                            }
                        }
                        // On the selection the disc is lighter or darker, not only another
                        // hue. A disc that is all hue already cannot take more.
                        let step = contrast_ratio(disc, t.selection);
                        if step < SELECTED_EDGE && disc != person_hue(&on, seed) {
                            failures.push(at(&format!(
                                "avatar of {seed} of {place} on the selection: {step:.2}:1"
                            )));
                        }
                    }
                }
                check(
                    &at("on_accent on accent"),
                    contrast_ratio(t.on_accent, t.accent),
                    floor,
                    &mut failures,
                );
                for (color, name) in [
                    (t.accent, "accent"),
                    (t.positive, "positive"),
                    (t.attention, "attention"),
                    (t.outline, "outline"),
                ] {
                    check(
                        &at(&format!("{name} on surface")),
                        contrast_ratio(color, t.surface),
                        3.0,
                        &mut failures,
                    );
                }
                check(
                    &at("accent on page"),
                    contrast_ratio(t.accent, t.page),
                    3.0,
                    &mut failures,
                );
            }
            let rail = layout.rail;
            for (color, name) in [(rail.text, "text"), (rail.text_muted, "muted text")] {
                for (ground, on) in [(rail.strip, "strip"), (rail.disc, "disc")] {
                    check(
                        &format!("{} rail {name} on {on}", id.code()),
                        contrast_ratio(color, ground),
                        floor,
                        &mut failures,
                    );
                }
            }
            check(
                &format!("{} rail accent on strip", id.code()),
                contrast_ratio(rail.accent, rail.strip),
                3.0,
                &mut failures,
            );
            check(
                &format!("{} rail on_accent on accent", id.code()),
                contrast_ratio(rail.on_accent, rail.accent),
                floor,
                &mut failures,
            );
            // The rail's unread pill and its selected entry.
            let (fill, ink) = strong_fill(rail.accent);
            check(
                &format!("{} rail badge digits on the badge", id.code()),
                contrast_ratio(ink, fill),
                4.5,
                &mut failures,
            );
            for (ground, on) in [(rail.strip, "strip"), (rail.disc, "disc")] {
                check(
                    &format!("{} rail badge on the {on}", id.code()),
                    contrast_ratio(fill, ground),
                    3.0,
                    &mut failures,
                );
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// `wash` laid over `ground`, as the eye sees it.
    fn over(wash: Color, ground: Color) -> Color {
        let mix = |w: u8, g: u8| {
            ((u32::from(w) * u32::from(wash.a) + u32::from(g) * (255 - u32::from(wash.a))) / 255)
                as u8
        };
        Color::rgb(
            mix(wash.r, ground.r),
            mix(wash.g, ground.g),
            mix(wash.b, ground.b),
        )
    }

    /// The colors of every built-in layout, and of its rail as a theme.
    fn every_theme() -> Vec<(String, Theme)> {
        let mut all = Vec::new();
        for id in LayoutId::iter() {
            let layout = Layout::of(id);
            for (n, t) in layout.themes().into_iter().enumerate() {
                all.push((format!("{} #{n}", id.code()), t));
            }
        }
        all
    }

    /// A row, tab or radio under the pointer shows on its ground, is the one wash of the
    /// layout (`hover_wash`) and not the accent's tint, and is lighter than a selected one. A selected row still
    /// reads as selected under the pointer.
    #[test]
    fn hover_is_a_neutral_wash_lighter_than_the_selection_in_every_layout() {
        let mut failures = Vec::new();
        for (name, t) in every_theme() {
            let wash = t.interactions.hover.background.expect("a hover wash");
            for (ground, on) in [(t.surface, "surface"), (t.page, "page")] {
                let hover = over(wash, ground);
                let step = contrast_ratio(hover, ground);
                let selected = contrast_ratio(t.selection, ground);
                // Plain to see, and far enough under the selection's step that the two are
                // never one state.
                let floor = 1.12;
                if step < floor {
                    failures.push(format!("{name} hover on {on} is too faint: {step:.2}:1"));
                }
                if step * 1.15 > selected {
                    failures.push(format!(
                        "{name} hover on {on} ({step:.2}:1) is not lighter than the selection ({selected:.2}:1)"
                    ));
                }
                if wash != hover_wash(t.accent, t.text) {
                    failures.push(format!("{name} hover on {on} is not the layout's wash"));
                }
            }
            // Under the pointer a selected row deepens a little and stays the selection.
            let both = over(wash, t.selection);
            if contrast_ratio(both, t.selection) > 1.35
                || contrast_ratio(both, t.surface) < contrast_ratio(t.selection, t.surface)
            {
                failures.push(format!(
                    "{name} hover makes a selected row read as something else"
                ));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The glyphs of the rail's entries that are not selected read at 4.5:1 or more: the
    /// accent house on the home entry's fill, and the text color on a plain disc.
    #[test]
    fn rail_glyphs_read_on_their_discs_in_every_layout() {
        let mut failures = Vec::new();
        for id in LayoutId::iter() {
            let rail = Layout::of(id).rail;
            for (what, ink, disc) in [
                ("home glyph", rail.accent, rail.selection),
                ("glyph", rail.text, rail.disc),
            ] {
                check(
                    &format!("{} rail {what}", id.code()),
                    contrast_ratio(ink, disc),
                    4.5,
                    &mut failures,
                );
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The member badges, "Verified" and "Identity changed": their words read at 4.5:1 on
    /// their tints, on a card and on the room list.
    #[test]
    fn the_member_badges_are_tints_with_readable_words_in_every_layout() {
        let mut failures = Vec::new();
        for (name, t) in every_theme() {
            for ground in [t.surface, list_surface(&t)] {
                for (hue, what) in [(t.positive, "verified"), (t.attention, "changed")] {
                    let (fill, ink) = mark_tint(&t, hue, ground);
                    let words = contrast_ratio(ink, fill);
                    if words < 4.5 {
                        failures.push(format!(
                            "{name}: the {what} words read {words:.2}:1 on the tint"
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// A settings tab under the pointer is plainly lighter than the selected one: the selected
    /// tab's step from the page is at least twice the hovered tab's, so the two never read
    /// as two selections.
    #[test]
    fn a_hovered_tab_is_much_lighter_than_the_selected_tab() {
        let mut failures = Vec::new();
        for (name, t) in every_theme() {
            let wash = t.interactions.hover.background.expect("a hover wash");
            let step = |c: Color| contrast_ratio(c, t.page) - 1.0;
            let hover = step(over(wash, t.page));
            let selected = step(selected_nav_fill(&t));
            if selected < 2.0 * hover {
                failures.push(format!(
                    "{name}: the selected tab steps {selected:.2}, a hovered one {hover:.2}"
                ));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The label of a button that is off still reads: 3:1 on its fill, filled and outlined.
    /// The mixes are the toolkit's (`button_colors`): the muted text 12% toward the disabled
    /// fill on that fill, and 30% toward the surface on the surface.
    #[test]
    fn a_disabled_button_keeps_a_readable_label_in_every_layout() {
        let mix = |a: Color, b: Color, share: f32| {
            let ch = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * share) as u8;
            Color::rgb(ch(a.r, b.r), ch(a.g, b.g), ch(a.b, b.b))
        };
        let mut failures = Vec::new();
        for (name, t) in every_theme() {
            let filled = contrast_ratio(mix(t.text_muted, t.disabled, 0.12), t.disabled);
            if filled < 3.0 {
                failures.push(format!("{name} filled and off: {filled:.2}:1"));
            }
            for (ground, on) in [(t.surface, "surface"), (t.page, "page")] {
                let bare = contrast_ratio(mix(t.text_muted, t.surface, 0.30), ground);
                if bare < 3.0 {
                    failures.push(format!("{name} outlined and off on the {on}: {bare:.2}:1"));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// An outline, ghost or link button keeps a readable label on its hover and pressed tint.
    /// A filled button takes a clear step, darker on a light page and lighter on a dark one,
    /// a stronger one while pressed, and its label stays readable.
    #[test]
    fn button_hover_keeps_the_label_readable_and_filled_buttons_take_a_clear_step() {
        let black = Color::rgb(0, 0, 0);
        let light = |c: Color| contrast_ratio(c, black);
        let mut failures = Vec::new();
        for (name, t) in every_theme() {
            let plain = t.component_interactions.button.expect("button states");
            let filled = t
                .component_interactions
                .filled_button
                .expect("filled button states");
            for (state, style) in [("hover", plain.hover), ("pressed", plain.active)] {
                let tint = over(style.background.expect("a tint"), t.surface);
                // An outline or ghost button's label is the text color. A link's is the
                // accent, which only has to reach the 3:1 it has to reach on the surface.
                for (label, what, floor) in [(t.text, "text", 4.5), (t.accent, "accent", 3.0)] {
                    check(
                        &format!("{name} {what} label on an outline button's {state}"),
                        contrast_ratio(label, tint),
                        floor,
                        &mut failures,
                    );
                }
                // A Join button on a white card showed no change under the pointer at 1.1.
                if contrast_ratio(tint, t.surface) < 1.25 {
                    failures.push(format!("{name} outline button {state} is too faint"));
                }
            }
            let hover = over(filled.hover.background.expect("a wash"), t.accent);
            let pressed = over(filled.active.background.expect("a wash"), t.accent);
            let page_is_light = light(t.surface) > light(t.text);
            if page_is_light != (light(hover) < light(t.accent)) {
                failures.push(format!("{name} filled hover steps the wrong way"));
            }
            let step = contrast_ratio(hover, t.accent);
            if step < 1.15 {
                failures.push(format!("{name} filled hover is too faint: {step:.2}:1"));
            }
            // The fill's lightness, the mean of its strongest and weakest channel, moves
            // by 8 points of 100 or more.
            let lightness = |c: Color| {
                f32::from(u16::from(c.r.max(c.g).max(c.b)) + u16::from(c.r.min(c.g).min(c.b))) / 5.1
            };
            let moved = (lightness(hover) - lightness(t.accent)).abs();
            if moved < 8.0 {
                failures.push(format!("{name} filled hover moves only {moved:.1} points"));
            }
            if contrast_ratio(pressed, t.accent) <= step {
                failures.push(format!("{name} filled pressed is not stronger than hover"));
            }
            for (state, fill) in [("hover", hover), ("pressed", pressed)] {
                check(
                    &format!("{name} on_accent on a filled button's {state}"),
                    contrast_ratio(t.on_accent, fill),
                    4.5,
                    &mut failures,
                );
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The digits of an unread pill, the words of a member's mark and the letters of an
    /// avatar are small, so each needs the contrast of body text on its own fill.
    #[test]
    fn badges_pills_and_avatar_letters_read_on_their_fills_in_every_layout() {
        let mut failures = Vec::new();
        for id in LayoutId::iter() {
            let layout = Layout::of(id);
            install(layout);
            let floor = body_floor(id);
            for (n, t) in layout.themes().into_iter().enumerate() {
                let at = |what: &str| format!("{} #{n} {what}", id.code());
                for (fill, name) in [
                    (t.accent, "unread pill"),
                    (t.attention, "mention pill and changed mark"),
                    (t.positive, "verified mark"),
                ] {
                    check(
                        &at(name),
                        contrast_ratio(ink_on(fill), fill),
                        floor,
                        &mut failures,
                    );
                }
                // A member's two marks are one kind of pill: colored words on a tint.
                for (accent, name) in [(t.positive, "verified"), (t.attention, "changed")] {
                    let (fill, ink) = mark_tint(&t, accent, t.surface);
                    check(
                        &at(&format!("{name} mark")),
                        contrast_ratio(ink, fill),
                        4.5,
                        &mut failures,
                    );
                }
                check(
                    &at("muted text on the room list"),
                    contrast_ratio(t.text_muted, list_surface(&t)),
                    floor,
                    &mut failures,
                );
                check(
                    &at("text on the room list"),
                    contrast_ratio(t.text, list_surface(&t)),
                    floor,
                    &mut failures,
                );
                for seed in ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"] {
                    // The disc sits on a card or on the room list.
                    for ground in [t.surface, list_surface(&t)] {
                        let on = Theme {
                            surface: ground,
                            ..t
                        };
                        check(
                            &at(&format!("avatar letters of {seed}")),
                            contrast_ratio(avatar_ink(&on, seed), avatar_tint(&on, seed)),
                            4.5,
                            &mut failures,
                        );
                    }
                }
            }
        }
        install(Layout::of(LayoutId::System));
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// A dark window steps up from the rail: the room list, the page, the cards, the raised
    /// parts. Each step is one the eye can see.
    #[test]
    fn a_dark_window_has_a_lighter_ground_at_every_step_from_the_rail() {
        for id in [LayoutId::Dark, LayoutId::Night] {
            let layout = Layout::of(id);
            install(layout);
            let t = layout.theme(true);
            assert!(is_dark(&t));
            let steps = [
                layout.rail.strip,
                list_surface(&t),
                t.page,
                t.surface,
                t.surface_muted,
            ];
            for pair in steps.windows(2) {
                assert!(
                    contrast_ratio(pair[1], pair[0]) >= 1.04,
                    "{}: {:?} is not lighter than {:?}",
                    id.code(),
                    pair[1],
                    pair[0]
                );
            }
        }
        install(Layout::of(LayoutId::System));
        assert!(!is_dark(&Layout::of(LayoutId::Light).theme(false)));
        assert_eq!(scrim(&light()), SCRIM_LIGHT);
        assert_eq!(scrim(&dark()), SCRIM);
        assert_eq!(scrim(&night()), SCRIM);
    }

    #[test]
    fn high_contrast_body_text_reaches_seven_to_one_everywhere() {
        let t = Layout::of(LayoutId::HighContrast).theme(false);
        for ground in [t.surface, t.surface_muted, t.page, t.selection] {
            assert!(contrast_ratio(t.text, ground) >= 7.0);
            assert!(contrast_ratio(t.text_muted, ground) >= 7.0);
        }
        // Light on dark: the text is the lighter of the pair.
        assert!(t.text.r > t.surface.r);
    }

    #[test]
    fn layout_ids_round_trip_and_unknown_ids_are_refused() {
        for id in LayoutId::iter() {
            assert_eq!(LayoutId::from_code(id.code()), Some(id));
            assert_eq!(Layout::of(id).id, id);
        }
        assert_eq!(LayoutId::from_code("  night "), Some(LayoutId::Night));
        assert_eq!(LayoutId::from_code("custom:123"), None);
        assert_eq!(LayoutId::from_code(""), None);
        assert_eq!(LayoutId::default(), LayoutId::System);
    }

    #[test]
    fn the_built_ins_differ_where_they_should() {
        let base = Layout::of(LayoutId::Light);
        let compact = Layout::of(LayoutId::Compact);
        let large = Layout::of(LayoutId::Large);
        assert!(compact.space.l < base.space.l && compact.size.row < base.size.row);
        assert_eq!(compact.text, base.text);
        assert!(large.text.body > base.text.body && large.size.row > base.size.row);
        assert!(Layout::of(LayoutId::Night).theme(false).text != base.theme(false).text);
    }

    /// At 0.8 the padding of a button was so small that a German label touched its border.
    #[test]
    fn compact_keeps_a_button_padding_of_nine_tenths() {
        let density = |id: LayoutId| Layout::of(id).theme(false).shape.density;
        assert_eq!(density(LayoutId::Compact), 0.9);
        assert_eq!(density(LayoutId::Light), 1.0);
        assert!(density(LayoutId::Large) > 1.0);
    }

    #[test]
    fn the_views_read_the_layout_the_thread_shows() {
        install(Layout::of(LayoutId::Large));
        assert_eq!(text::body(), Layout::of(LayoutId::Large).text.body);
        assert_eq!(room_row(), size::room_list() - 2.0 * space::s());
        install(Layout::of(LayoutId::System));
        assert_eq!(text::body(), Texts::BASE.body);
    }
}

/// The quietest level the media chain's gauge shows, in dBFS: its 0.
pub const GAUGE_FLOOR_DB: f32 = -60.0;
/// The level that fills the media chain's gauge, in dBFS: its 100.
pub const GAUGE_FULL_DB: f32 = -12.0;

/// A level on the media chain's gauge scale, 0 to 100 from [`GAUGE_FLOOR_DB`] to
/// [`GAUGE_FULL_DB`], on the gate threshold slider's scale instead: 0 to 100 from its least to
/// its most dB. Louder than the slider's top is full.
#[must_use]
pub fn gate_scale(gauge: u8) -> u8 {
    let (low, high) = (
        f32::from(gacast_core::VoiceGate::MIN_THRESHOLD_DB),
        f32::from(gacast_core::VoiceGate::MAX_THRESHOLD_DB),
    );
    let db = GAUGE_FLOOR_DB + f32::from(gauge.min(100)) / 100.0 * (GAUGE_FULL_DB - GAUGE_FLOOR_DB);
    ((db - low) / (high - low) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8
}

// ---- settings r2 additions ----

/// The height of a line of text, in times its size, as the toolkit sets the app's face.
const LINE_EMS: f32 = 1.15;

/// How far a line of body text beside a glyph at its top starts below the glyph's top, so the
/// line's middle meets the glyph's: used where the glyph keeps to the first line of words
/// that wrap.
#[must_use]
pub fn glyph_line_drop() -> f32 {
    ((size::glyph() - text::body() * LINE_EMS) / 2.0).max(0.0)
}

// ---- end settings r2 additions ----
// ---- calls r2 additions ----

/// The unplayed bars of a voice message's waveform: the outline's grey, which keeps 3:1 on the
/// card's muted ground as a mark that carries meaning needs (WCAG 1.4.11). The muted ink
/// thinned over the card stood at about 2:1 and the unplayed half of a waveform all but
/// vanished in a dark layout; in full muted ink it was as light as the accent of the played
/// bars there. The outline stays clear of the accent in every layout.
#[must_use]
pub fn wave_rest(t: &Theme) -> Color {
    t.outline
}

/// A theme in which a slider draws nothing of its own on `ground`: track, fill and thumb in
/// the ground's color. The seek bar of a voice message lies under its waveform, which shows
/// the position, and still takes the pointer and the keyboard. Its focus ring keeps a color
/// that stands out on every ground.
#[must_use]
pub fn bare_slider(t: &Theme, ground: Color) -> Theme {
    use schnellui::widgets::{InteractionComponent, InteractionState, InteractionStyle};
    // The ring the slider wears in `t`, resolved before the accent turns into the ground:
    // the toolkit derives a ring from the accent.
    let mut ring = t.interaction_style(InteractionComponent::Toggle, InteractionState::Focus);
    if ring == InteractionStyle::NONE {
        ring.border = Some(t.focus_color());
    }
    let states = t.component_interactions.toggle.unwrap_or(t.interactions);
    Theme {
        media: ground,
        outline: ground,
        accent: ground,
        text: ground,
        component_interactions: schnellui::widgets::ComponentInteractions {
            toggle: Some(schnellui::widgets::InteractionStates {
                focus: ring,
                ..states
            }),
            ..t.component_interactions
        },
        ..*t
    }
}

// ---- end calls r2 additions ----
// ---- onboarding r2 additions ----

// ---- end onboarding r2 additions ----
// ---- resp r3 additions ----

/// The room the toolkit keeps between a dialog and the window's sides and bottom.
#[must_use]
pub fn dialog_edge() -> f32 {
    DIALOG_EDGE
}

/// Window width under which a room and an open side panel no longer fit beside the rail with
/// [`ROOM_BESIDE_PANEL`] for the room: the panel takes the room's place. Above it the
/// room list steps aside first (under `size::dock_beside()`), so the messages keep their
/// width instead of the list.
#[must_use]
pub fn room_beside() -> f32 {
    size::sidebar() + ROOM_BESIDE_PANEL + size::dock()
}

/// The least width of a room beside an open side panel once the room list stepped aside: a
/// message line of about 50 letters and the header's buttons.
const ROOM_BESIDE_PANEL: f32 = 400.0;

/// The most width of Settings in a wide pane: the tab list, its gap and the page with the
/// strips of its scrollbar. The two stand together in the middle of the pane.
#[must_use]
pub fn settings_group() -> f32 {
    size::settings_tabs() + space::l() + size::reading() + size::SCROLLBAR + size::GUTTER
}

/// What the row of Explore's search has beside the name field: the Server field, Search and
/// a small gap before each.
#[must_use]
pub fn explore_search_rest() -> f32 {
    explore_server() + button_min() + 2.0 * space::s()
}

/// The least width of Explore's name field beside the Server field and Search: a narrower
/// field puts them on a line of their own under it.
#[must_use]
pub fn explore_search_least() -> f32 {
    size::dock()
}

/// The keyboard focus ring of the high contrast layout: a bright yellow, 15:1 on its black.
pub const HC_FOCUS: Color = Color::rgb(0xFF, 0xE0, 0x3D);

/// `t` with the high contrast keyboard ring [`HC_FOCUS`] in every interaction that has one.
#[must_use]
pub fn with_hc_ring(mut t: Theme) -> Theme {
    t.interactions = with_ring(t.interactions, HC_FOCUS);
    let parts = &mut t.component_interactions;
    for states in [
        &mut parts.button,
        &mut parts.filled_button,
        &mut parts.editable,
    ]
    .into_iter()
    .flatten()
    {
        *states = with_ring(*states, HC_FOCUS);
    }
    t
}

/// `states` with the keyboard focus ring in `ring`.
#[must_use]
pub const fn with_ring(states: InteractionStates, ring: Color) -> InteractionStates {
    InteractionStates {
        focus: InteractionStyle::border(ring),
        ..states
    }
}

/// Whether `t` is a high contrast layout: a dark one whose outlines stand out from the list
/// at 7 to 1 or more, where every other layout keeps them quiet.
#[must_use]
pub fn is_high_contrast(t: &Theme) -> bool {
    is_dark(t) && schnellui::widgets::contrast_ratio(t.outline, list_surface(t)) >= HC_OUTLINE
}

/// The contrast of the outline on the list from which a layout counts as high contrast.
const HC_OUTLINE: f32 = 7.0;

/// The width of the frame [`selected_row_edge`] draws: two hairlines in high contrast, so the
/// selection reads at a glance, one elsewhere.
#[must_use]
pub fn selected_edge_width(t: &Theme) -> f32 {
    if is_high_contrast(t) {
        2.0 * size::HAIRLINE
    } else {
        size::HAIRLINE
    }
}

/// Window width under which an open side panel takes a page's place (Settings, a space's
/// overview): the rail, the room list, a page of [`PAGE_BESIDE_PANEL`] and the panel. A page
/// reads in less width than a room's messages.
#[must_use]
pub fn page_beside() -> f32 {
    size::sidebar() + size::room_list() + PAGE_BESIDE_PANEL + size::dock()
}

/// The least width of a page beside an open side panel.
const PAGE_BESIDE_PANEL: f32 = 400.0;

// ---- end resp r3 additions ----
// ---- onboarding r4 additions ----

/// How much of the accent the fill of a chosen layout card in the setup wizard has, of 255.
const CHOSEN_CARD: u8 = 0x1A;
/// The same on a dark surface, where a thin wash of a light accent hardly shows.
const CHOSEN_CARD_DARK: u8 = 0x2E;

/// The fill of the chosen layout card in the setup wizard: a faint wash of the accent laid
/// over the surface, so the card's preview keeps its own colors.
#[must_use]
pub fn chosen_card(t: &Theme) -> Color {
    let alpha = if is_dark(t) {
        CHOSEN_CARD_DARK
    } else {
        CHOSEN_CARD
    };
    laid_over(
        Color::rgba(t.accent.r, t.accent.g, t.accent.b, alpha),
        t.surface,
    )
}

/// How many grey rows Browse rooms shows while its first page is on its way.
pub const SKELETON_ROWS: usize = 4;
/// Lengths of the name and topic bars of the grey rows, one pair a row, so the rows differ.
const SKELETON_WIDTHS: [(f32, f32); 4] = [
    (160.0, 280.0),
    (110.0, 220.0),
    (190.0, 300.0),
    (130.0, 180.0),
];

/// The fill of a grey row's disc and bars: the faint wash of the text a row under the pointer
/// has, laid three times so it shows on the page, then a share of that over the page. Twice
/// it was 1.4:1 and the rows read as blank, so the loading line over them looked like the
/// only thing on the page; three times in full the bars were a heavy grey beside the light
/// rows they stand for. Since the row wash took the accent's hue at a lower alpha, the share
/// left them at 1.4:1 again, so they take the three washes in full.
#[must_use]
pub fn skeleton(t: &Theme) -> Color {
    let wash = row_tint(t);
    let full = laid_over(wash, laid_over(wash, laid_over(wash, t.page)));
    laid_over(Color::rgba(full.r, full.g, full.b, SKELETON_SHARE), t.page)
}
/// The height of a grey row's bar: about the height of a line's small letters.
#[must_use]
pub fn skeleton_bar() -> f32 {
    (text::body() * 0.75).round()
}

/// The name and topic bar lengths of the grey row `index`.
#[must_use]
pub fn skeleton_widths(index: usize) -> (f32, f32) {
    SKELETON_WIDTHS[index % SKELETON_WIDTHS.len()]
}

// ---- end onboarding r4 additions ----

// ---- calls r4 additions ----

/// The least width a name under a call tile keeps beside its marks and its volume button: a
/// few letters and the ellipsis. A tile narrower than that drops the button, not the name.
#[must_use]
pub fn tile_name_least() -> f32 {
    2.0 * size::glyph_nav()
}

/// About how wide `chars` letters of a caption are: an average letter is a little over half
/// the text's size. Enough to tell whether a name under a tile will be cut.
#[must_use]
pub fn caption_wide(chars: usize) -> f32 {
    chars as f32 * text::caption() * 0.55
}

/// The disc of a call control the user turned off (muted, deafened, the camera off), and its
/// ink: a light red tint with the slashed glyph in the hang-up red, the same in every layout.
/// The solid dark disc read as "on", and the dark layout's grey as disabled. Leave stays solid
/// red, so the two still differ. The ink is darkened, if ever needed, until it reads at 3 to 1
/// on the tint, as a glyph must.
#[must_use]
pub fn off_fill(_t: &Theme) -> (Color, Color) {
    use schnellui::widgets::contrast_ratio;
    let fill = laid_over(
        Color::rgba(HANG_UP.r, HANG_UP.g, HANG_UP.b, OFF_TINT),
        Color::rgb(0xFF, 0xFF, 0xFF),
    );
    let mut ink = HANG_UP;
    while contrast_ratio(ink, fill) < OFF_INK && ink.r > 0 {
        ink = Color::rgb(
            ink.r.saturating_sub(8),
            ink.g.saturating_sub(2),
            ink.b.saturating_sub(2),
        );
    }
    (fill, ink)
}

/// How much of the hang-up red the light disc of a control the user turned off has, of 255.
const OFF_TINT: u8 = 0x2E;
/// Contrast the slashed glyph on that disc keeps at least.
const OFF_INK: f32 = 3.0;

// ---- end calls r4 additions ----

// ---- resp r4 additions ----

/// The least room between a dialog standing in the middle of the window and the window's top
/// and bottom: a dialog taller than the window less twice this scrolls inside.
#[must_use]
pub fn dialog_most(window_h: f32) -> f32 {
    (window_h - 2.0 * dialog_edge_for(window_h)).max(0.0)
}

/// Where a dialog of `width` stands in a window of `window` (width, height) once it was laid
/// out with its top `top` under the corner inside [`dialog_edge`]: the same left and top, and
/// the most height it may take, the same as in the middle. It grows downward from there; one
/// that grows past the window's bottom edge is moved up by the toolkit until it fits, so its
/// buttons are never cut off. See `views::common::dialog_shell`.
#[must_use]
pub fn dialog_pinned(window: (f32, f32), width: f32, top: f32) -> (f32, f32, f32) {
    let (w, h) = window;
    let stage = (w - 2.0 * dialog_edge_for(h)).max(0.0);
    let left = ((stage - width.min(stage)) / 2.0).floor();
    (left, top.clamp(0.0, dialog_most(h)), dialog_most(h))
}

/// Window width under which the room list folds away beside an open room or a server's
/// overview, and the pane has the width right of the rail. At 720 a room kept about 390 pixels
/// beside the list: its header folded its buttons into the menu and short lines wrapped. The
/// overview lists the rooms itself, and the room's header gets a button that shows the list.
#[must_use]
pub fn list_folds() -> f32 {
    LIST_FOLDS
}

/// See [`list_folds`].
const LIST_FOLDS: f32 = 760.0;

/// The width of the side panel beside the pane in a window `window_w` wide. At 320 a thread
/// reply wrapped every four or five words in a wide window that had hundreds of pixels to spare
/// at both sides of the room's column. So once the room has its whole column beside the rail
/// and the list, the panel takes the width past that, up to [`dock_most`]: about 410 at 1600,
/// the most from about 1750. The room's column keeps its width and stands in what is left.
/// Below that it is at least [`dock_grown`].
#[must_use]
pub fn dock_for(window_w: f32) -> f32 {
    let spare = window_w - size::sidebar() - size::room_list() - room_whole();
    spare
        .max(dock_grown(window_w))
        .clamp(size::dock(), dock_most())
}

/// A window size in whole pixels, so two reports of one size compare equal.
#[must_use]
pub fn window_key(window: (f32, f32)) -> (u32, u32) {
    (
        window.0.max(0.0).floor() as u32,
        window.1.max(0.0).floor() as u32,
    )
}
// ---- end resp r4 additions ----

// ---- timeline r4 additions ----

/// The width of the ring around the message row the keyboard is in: the focus ring's own.
#[must_use]
pub fn row_focus_ring() -> f32 {
    schnellui::widgets::FOCUS_RING_W
}

/// The size of the two initials on a read receipt's badge: under half its edge, so the
/// letters keep air to the badge's rim.
#[must_use]
pub fn receipt_letters() -> f32 {
    (size::RECEIPT_AVATAR * RECEIPT_LETTERS).floor()
}
const RECEIPT_LETTERS: f32 = 0.45;
/// How far each read receipt's badge stands right of the one before: the next badge's ring
/// lies on this one's edge, so they still read as one stack, and both initials stay clear of
/// it. Overlapped by a third, the second letter was under the next badge.
#[must_use]
pub fn receipt_step() -> f32 {
    size::RECEIPT_AVATAR - size::RING_WIDTH
}
/// Edge of a read receipt's badge with the ring of the page around it.
#[must_use]
pub fn receipt_disc() -> f32 {
    size::RECEIPT_AVATAR + 2.0 * size::RING_WIDTH
}
/// Width of a stack of `count` overlapping read receipt badges.
#[must_use]
pub fn receipt_stack(count: usize) -> f32 {
    receipt_disc() + receipt_step() * count.saturating_sub(1) as f32
}

/// The air between a mention pill and a comma or a full stop right against it: a narrow
/// no-break space, so the punctuation does not touch the pill's fill and stays on its line.
pub const PILL_AIR: &str = "\u{202F}";

/// The place of a video with no poster in the timeline, from its place `(width, height)` with
/// one: the same shape in a box of [`VIDEO_BARE_W`] by [`VIDEO_BARE_H`], so the empty frame
/// with its Play is a small one.
#[must_use]
pub fn video_bare((width, height): (f32, f32)) -> (f32, f32) {
    if width <= 0.0 || height <= 0.0 {
        return (VIDEO_BARE_W, VIDEO_BARE_H);
    }
    let scale = (VIDEO_BARE_W / width).min(VIDEO_BARE_H / height).min(1.0);
    ((width * scale).round(), (height * scale).round())
}
/// How far down the place of a video `height` tall "No preview" starts: under the Play
/// button and its ring in the middle, with a little air.
#[must_use]
pub fn video_label_top(height: f32) -> f32 {
    (height + video_play_ring_edge()) / 2.0 + space::xs()
}

/// Before the words of a field's placeholder: a hair space, so the caret at the field's start
/// does not touch their first letter. The field's accessible name stays the bare words.
pub const PLACEHOLDER_AIR: &str = "\u{200A}";

/// The height of Details after a failure note: one line of the note's caption words, so its
/// word stands on the note's first line and not between its first two.
#[must_use]
pub fn note_link() -> f32 {
    size::typing_line()
}

/// See [`video_bare`]: 16 by 9.
const VIDEO_BARE_W: f32 = 240.0;
/// See [`video_bare`].
const VIDEO_BARE_H: f32 = 135.0;

/// How far a caption stands down beside a line of body text, so the two share a middle: the
/// time in the avatar's place of a message with no name line.
#[must_use]
pub fn caption_drop() -> f32 {
    ((text::body() - text::caption()) / 2.0).max(0.0)
}

/// The air between the typing line and the rule above the composer: more than above it, so
/// the words do not sit on the rule.
#[must_use]
pub fn typing_under() -> f32 {
    space::s()
}

/// The height of a link on a status line under a message (Retry, Details, Delete): a small
/// button's target, not the caption's line.
#[must_use]
pub fn link_target() -> f32 {
    size::MESSAGE_ACTION - space::xs()
}

/// Where the words of a pin start in the opened pinned list: the row's padding, the sender's
/// badge and the gap after it. A failure under a pin starts there too.
#[must_use]
pub fn pin_words_inset() -> f32 {
    space::s() + size::mention_mark() + space::s()
}

/// The square of the bare verified shield after a sender's name: its glyph with a little air,
/// as tall as the name's line, so the shield takes the pointer and shows its tooltip.
#[must_use]
pub fn mark_target() -> f32 {
    size::glyph_small() + space::xs()
}

// ---- end timeline r4 additions ----
// ---- settings r5 additions ----

/// Text size of the digits in the check code field: large, so the code is easy to hold
/// against the one on the other screen.
#[must_use]
pub fn check_code_text() -> f32 {
    text::title()
}

/// Text size of a settings card's title: a step over the lead size, so the bold labels of
/// the fields and switches inside the card stay under it.
#[must_use]
pub fn settings_card_title() -> f32 {
    text::lead() * SETTINGS_TITLE_STEP
}

/// How much larger a settings card's title is than the lead size.
const SETTINGS_TITLE_STEP: f32 = 1.125;

// ---- end settings r5 additions ----
// ---- calls r5 additions ----

/// Width of `per_row` call tiles `tile` wide in one row, their rings and the gaps between
/// them.
#[must_use]
pub fn tiles_row(per_row: usize, tile: f32) -> f32 {
    let per_row = per_row.max(1) as f32;
    per_row * ringed(tile) + (per_row - 1.0) * space::s()
}

/// Height of a meter `height` high with a threshold mark: the bar and the mark's reach over
/// and under it.
#[must_use]
pub fn marked_meter(height: f32, reach: f32) -> f32 {
    height + 2.0 * reach
}

/// Height of the voice gate's level meter: thinner than the sliders' tracks under it, so it
/// does not read as one more slider.
#[must_use]
pub fn gate_meter_h() -> f32 {
    (size::METER_HEIGHT * 0.4).round()
}

/// Size of the swatch of a mark in the line that says what a meter's mark means.
#[must_use]
pub fn mark_swatch_h() -> f32 {
    size::METER_HEIGHT + 2.0 * space::xs()
}

/// Corner of the threshold mark on a meter: half its width, a rounded tick.
#[must_use]
pub fn meter_mark_radius() -> f32 {
    size::METER_MARK / 2.0
}

/// Height of a person's name chip in a call card too small for their tile: a small avatar
/// with air over and under it.
#[must_use]
pub fn chip_h() -> f32 {
    chip_avatar() + 2.0 * space::xs()
}

/// Size of the avatar at the start of a name chip.
#[must_use]
pub fn chip_avatar() -> f32 {
    size::glyph_nav()
}

/// Widest a name chip gets: room for a long name beside the avatar and two marks.
#[must_use]
pub fn chip_most() -> f32 {
    size::thumb_w() + size::thumb_h()
}

/// Narrowest a name chip in a row of chips gets: the avatar, a short name and a mark.
#[must_use]
pub fn chip_least() -> f32 {
    4.0 * size::glyph_nav()
}

/// The wash over a call tile under the pointer: a thin shade of black, on a picture and on an
/// avatar's ground alike. Pictures draw over boxes, so it is an icon the size of the tile.
#[must_use]
pub fn tile_hover_wash() -> Color {
    Color::rgba(0, 0, 0, 0x2E)
}

/// The wash over a hovered call tile as an SVG: a square stretched to the picture's shape.
pub const TILE_WASH_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100" preserveAspectRatio="none"><rect width="100" height="100" fill="black"/></svg>"#;

/// The disc behind the enlarge glyph on a hovered call tile as an SVG.
pub const TILE_DOT_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100"><circle cx="50" cy="50" r="50" fill="black"/></svg>"#;

/// Size of the disc behind the enlarge glyph on a hovered call tile.
#[must_use]
pub fn tile_corner_dot() -> f32 {
    size::glyph_nav() + space::s()
}

/// The disc behind the enlarge glyph in the corner of a call tile under the pointer, and the
/// glyph's ink: a dark disc with white on it, so it reads on a light picture and a dark one.
#[must_use]
pub fn tile_corner_mark() -> (Color, Color) {
    (
        Color::rgba(0x10, 0x14, 0x1C, 0xC0),
        Color::rgb(0xFF, 0xFF, 0xFF),
    )
}

/// `color` while `on`, else nothing: a mark laid over a view that shows only at times, as
/// the marks of a hovered call tile and the green glyph of a speaking microphone.
#[must_use]
pub fn shown_if(on: bool, color: Color) -> Color {
    if on { color } else { Color::TRANSPARENT }
}

/// Gap between the microphone and Leave in the call dock: twice a row's gap, so a slip that
/// meant to mute does not end the call.
#[must_use]
pub fn dock_leave_gap() -> f32 {
    space::l()
}

// ---- end calls r5 additions ----
// ---- timeline r5 additions ----

/// The fade at the timeline's edges while more messages lie beyond them: as tall as a
/// sender's line and the first line of words, so a row cut by the edge fades out whole and
/// does not read as a ghost line sliced by the room's bar.
#[must_use]
pub fn timeline_fade_r5() -> f32 {
    space::xxl()
}

/// The gold a light page's mention wash is thinned from, and how much of it lies over the
/// page, of 255: a pale, clear amber. The stronger mix read as a muddy tan beside the pills.
const MENTION_GOLD_R5: Color = Color::rgb(0xF5, 0xB8, 0x2E);
const MENTION_WASH_LIGHT_R5: u8 = 0x2A;
/// The amber a dark page's mention wash is thinned from, and how much of it: a pure amber,
/// as the caution's pale one laid over the blue page came out a grey-brown block that looked
/// switched off.
const MENTION_AMBER_DARK_R5: Color = Color::rgb(0xFF, 0xAA, 0x00);
const MENTION_WASH_DARK_R5: u8 = 0x30;

/// The ground of a message row that mentions the user. On a light page the caution's dark
/// brown, thinned, came out a grey tan that read as a stale row, so a clear gold is thinned
/// there instead.
#[must_use]
pub fn mention_wash_r5(t: &Theme) -> Color {
    let (amber, alpha) = if is_dark(t) {
        (MENTION_AMBER_DARK_R5, MENTION_WASH_DARK_R5)
    } else {
        (MENTION_GOLD_R5, MENTION_WASH_LIGHT_R5)
    };
    laid_over(Color::rgba(amber.r, amber.g, amber.b, alpha), t.page)
}

/// Height of the layer the mention suggestions lie in over the timeline: the longest list,
/// its padding, and the air under it.
#[must_use]
pub fn mention_layer() -> f32 {
    gacast_core::MAX_SUGGESTIONS as f32 * menu_row() + 3.0 * space::xs()
}

/// The ground of a word a search matched: a marker's amber, light on a light panel and deep
/// on a dark one, so it reads on the panel and on the picked hit's selection fill alike.
#[must_use]
pub fn search_mark(t: &Theme) -> Color {
    // A clear amber in the dark theme too, under dark words (`search_mark_ink`): a deep
    // amber under light words read as a muddy brown.
    if is_dark(t) {
        Color::rgb(0xF2, 0xC2, 0x5C)
    } else {
        Color::rgb(0xFF, 0xE0, 0x8A)
    }
}

/// Width and height of the chip that gives a video's length on its poster, for `chars`
/// characters of the length: the digits with a little air at both ends.
#[must_use]
pub fn video_chip(chars: usize) -> (f32, f32) {
    let wide = chars as f32 * text::caption() * DIGIT_WIDTH + 2.0 * space::s();
    (
        wide.ceil(),
        (text::caption() * size::LINE).ceil() + space::xs(),
    )
}

// ---- end timeline r5 additions ----
// ---- resp r5 additions ----
/// The width of a room's pane that holds the room's whole column: [`size::reading`], the
/// pane's padding at both sides and the gutter of its scrollbar.
#[must_use]
pub fn room_whole() -> f32 {
    size::reading() + 2.0 * space::l() + size::GUTTER
}
/// The widest the side panel gets beside the pane ([`dock_for`]): a thread reply of about 70
/// letters to a line. Wider, a member's name and its mark drifted apart.
#[must_use]
pub fn dock_most() -> f32 {
    DOCK_MOST
}
/// See [`dock_most`].
const DOCK_MOST: f32 = 560.0;
/// Window width from which a room's column stands at its full width right of the room list.
/// From here a page without the list (Explore) keeps the list's width free at its left, so its
/// column stands where a room's does.
#[must_use]
pub fn page_beside_list() -> f32 {
    size::sidebar() + size::room_list() + room_whole()
}
/// Window width under which the Settings tab list shows each tab as its icon over a small
/// label. At 720 the full labels took 200 pixels and left the page about 380, so a card's
/// description wrapped to three lines.
#[must_use]
pub fn settings_tabs_fold() -> f32 {
    SETTINGS_TABS_FOLD
}
/// The widest window that shows the small Settings tabs.
#[must_use]
pub fn settings_tabs_folded() -> f32 {
    SETTINGS_TABS_FOLD - 0.01
}
/// See [`settings_tabs_fold`].
const SETTINGS_TABS_FOLD: f32 = 800.0;
/// The room between a dialog and the window's edges in a window `window_h` high: in a short
/// one less than [`dialog_edge`], so the New room form at 480 pixels shows more than a row
/// and a half of its choices above the buttons.
#[must_use]
pub fn dialog_edge_for(window_h: f32) -> f32 {
    if window_h > 0.0 && window_h <= DIALOG_TIGHT_UNDER {
        DIALOG_EDGE_TIGHT
    } else if window_h > 0.0 && window_h < DIALOG_TOP_FROM {
        DIALOG_EDGE_SHORT
    } else {
        DIALOG_EDGE
    }
}
/// See [`dialog_edge_for`].
const DIALOG_EDGE_SHORT: f32 = 16.0;
/// How much taller a dialog's form may be in a window `window_h` high than
/// [`room_form_height`] plans with: what the short window's smaller edge leaves over.
#[must_use]
pub fn dialog_edge_gain(window_h: f32) -> f32 {
    2.0 * (DIALOG_EDGE - dialog_edge_for(window_h))
}
/// `base` for the open room's row: [`list_rows`] with a deeper wash under the pointer. On the
/// selection's blue the list's wash deepened the row by only a few percent, and the pointer
/// was lost on it. A dark layout darkens the row with its page color: the light ink's wash
/// lifted the row toward its light words and left them under 3:1.
#[must_use]
pub fn selected_list_rows(base: Theme) -> Theme {
    let rows = list_rows(base);
    let wash = if is_dark(&base) {
        Color::rgba(base.page.r, base.page.g, base.page.b, SELECTED_HOVER_DARK)
    } else {
        Color::rgba(base.text.r, base.text.g, base.text.b, SELECTED_HOVER)
    };
    // The keyboard's ring on the open room is the one every control wears. It stands a gap
    // outside the row (`ListRow::focus_outset`) with its halo, so it does not run into the
    // selection's fill or its bar.
    let focus = rows.interactions.focus;
    Theme {
        interactions: InteractionStates {
            // No edge: a selected row under the pointer is a deeper fill only. A grey edge
            // read as a weak copy of the keyboard's ring.
            hover: InteractionStyle {
                background: Some(wash),
                border: None,
                ..rows.interactions.hover
            },
            focus,
            ..rows.interactions
        },
        ..rows
    }
}
/// How much of the ink lies over the open room's row under the pointer, of 255: about 1.45:1
/// from the selection, so with no edge the fill change alone is plain to see. Its words keep
/// 7.5:1.
const SELECTED_HOVER: u8 = 0x30;
/// How much of the page lies over the open room's row under the pointer in a dark layout.
const SELECTED_HOVER_DARK: u8 = 0x60;
/// The fade at the timeline's edges while more messages lie beyond them: tall enough that the
/// half of a row cut by the room's bar is all but gone under the bar's rule. At 24 the cut
/// line still showed as a pale ghost of text right under the rule and read as a glitch, and
/// at 28 it still did once rows grew taller.
#[must_use]
pub fn timeline_edge_fade() -> f32 {
    space::xxl() + space::s()
}
/// The strip right of a dialog's form for its scrollbar. It lies in the dialog's padding, so
/// the fields keep the width of the dialog's body and the bar keeps clear of the dialog's edge.
#[must_use]
pub fn dialog_bar_strip() -> f32 {
    size::SCROLLBAR
}
/// The least width of a layout card in the setup wizard: three share a row down to a 640
/// pixel window. At 200 only two did there, the Size cards fell under the buttons, and a
/// step that shows everything at 1100 had to scroll.
#[must_use]
pub fn setup_card() -> f32 {
    SETUP_CARD_LEAST
}
const SETUP_CARD_LEAST: f32 = 168.0;
/// Width of the Add button beside the founder field of the New room dialog: [`button_min`]
/// and the room of a scrollbar strip, so "Hinzufügen" fits in Large. At [`button_min`] it
/// was cut at the form's edge.
#[must_use]
pub fn founder_add() -> f32 {
    button_min() + size::SCROLLBAR + space::xs()
}
/// Width of the founder field: the rest of the line beside [`founder_add`], so both end where
/// the form's other fields do.
#[must_use]
pub fn founder_field() -> f32 {
    dialog_body() - founder_add() - space::s()
}
// ---- end resp r5 additions ----
// ---- settings r6 additions ----

/// Width of each of two buttons that share a line `span` wide, a small gap apart.
#[must_use]
pub fn pair_half(span: f32) -> f32 {
    (span - space::s()) / PAIR
}

/// Two buttons on one line.
const PAIR: f32 = 2.0;

// ---- end settings r6 additions ----

// ---- calls r6 additions ----

/// The most checks a run of the echo setup makes after its tones, as the calibration in
/// `gacast-media` does them.
pub const ECHO_CHECKS: u8 = 3;

/// Height of that bar: thin, so it reads as progress and not as one more meter.
#[must_use]
pub fn echo_progress_h() -> f32 {
    6.0
}

// ---- end calls r6 additions ----
// ---- onboarding r6 additions ----
/// Edge of the muted mark over the line of the quiet pane where no room is open: twice a
/// glyph, so it reads as a picture of the pane's purpose and not as a button.
#[must_use]
pub fn welcome_mark() -> f32 {
    2.0 * size::glyph()
}
// ---- end onboarding r6 additions ----
// ---- timeline r6 additions ----
/// Air under the last row of the Forward dialog's list, so a list that ends there does not
/// end on the rule under it.
#[must_use]
pub fn forward_list_air() -> f32 {
    space::s()
}
/// The light see-through ring around a video's round Play disc, so the dark disc stands clear
/// of a dark poster and of the dark theme's empty video place.
#[must_use]
pub fn video_play_ring() -> Color {
    Color::rgba(0xFF, 0xFF, 0xFF, 0x8C)
}
/// How wide the ring around a video's Play disc is, across: the disc and a rim of two
/// pixels on each side.
#[must_use]
pub fn video_play_ring_edge() -> f32 {
    size::VIDEO_PLAY + 2.0 * 2.0
}
/// The ink of a word a search matched, on [`search_mark`]'s amber: dark in both themes.
#[must_use]
pub fn search_mark_ink(t: &Theme) -> Color {
    if is_dark(t) { t.page } else { t.text }
}
/// Width of the poll dialog's form: the dialog's body less the strip of its scrollbar.
#[must_use]
pub fn poll_form_w() -> f32 {
    dialog_body() - size::GUTTER
}
/// Width of a field of the poll dialog: the form's width less the bin beside each answer, so
/// the fields end where the bins start and the bins stand at the form's right edge.
#[must_use]
pub fn poll_field_w() -> f32 {
    poll_form_w() - size::ACTION - space::s()
}
// ---- end timeline r6 additions ----
// ---- resp r6 additions ----
/// The side panel's width in a window `window_w` wide before the room has its whole column
/// beside it ([`dock_for`]): [`size::dock`] and a fifth of what the window has past
/// [`dock_grows_from`]. At a flat 320 up to about 1500 pixels a thread reply wrapped every
/// few words and the search row was tight at 1280, while the room beside it had over 600.
/// About 350 at 1280; from about 1580 the spare width past the room's column is more.
#[must_use]
pub fn dock_grown(window_w: f32) -> f32 {
    size::dock() + (window_w - dock_grows_from()).max(space::none()) / DOCK_GROWTH
}
/// See [`dock_grown`]: the panel takes one pixel of every this many.
const DOCK_GROWTH: f32 = 5.0;
/// The wash of a room, space or picker row under the pointer, and of every tab and radio
/// (`hover_wash`). The ink mixed half way with the accent, so the wash has the selection's
/// hue: the plain ink gave a neutral grey that looked off next to the blue selection. On a
/// light ground a little of it, about 1.24:1 from the list: at 1.18:1 it hardly showed on a
/// dim screen, and at 1.3:1 it looked heavier than the selection. About 1.3:1 on a dark
/// ground, so it stays far weaker than the selection on the page too.
#[must_use]
pub const fn list_wash(base: Theme) -> Color {
    hover_wash(base.accent, base.text)
}
/// See [`list_wash`]: how much of the hued ink lies over a light list, of 255. At 0x1E a
/// hovered settings tab came within half of the selected tab's step.
const LIST_WASH: u8 = 0x1D;
/// The same of the hued ink on a dark list. At 0x2C it was 1.48:1 on the list and 1.45:1 on
/// the page, as strong as the selection there; the tabs had a fainter wash of their own.
const LIST_WASH_DARK: u8 = 0x1B;
/// How much of the selection's fill a list row under the pointer has, of 255: the least that
/// steps the row [`LIST_HOVER_STEP`] off the list, so it is the same faint step in every layout.
fn list_hover_share(t: &Theme) -> u8 {
    let ground = list_surface(t);
    (1..=u8::MAX)
        .find(|&share| {
            let wash = Color::rgba(t.selection.r, t.selection.g, t.selection.b, share);
            schnellui::widgets::contrast_ratio(laid_over(wash, ground), ground) >= LIST_HOVER_STEP
        })
        .unwrap_or(LIST_HOVER_SHARE)
}
/// The step a list row under the pointer takes off the list: well under the selection's
/// (1.5:1 or more), so the two never read alike.
const LIST_HOVER_STEP: f32 = 1.1;
/// The share of the selection's fill a row under the pointer keeps where no share reaches
/// [`LIST_HOVER_STEP`]: half.
const LIST_HOVER_SHARE: u8 = 0x80;
/// The most width of a settings page whose tab list stands in the list column: the page's
/// column of cards, the strips of its scrollbar at its right and one as wide at its left, so the
/// cards stand in the middle where a room's column does.
#[must_use]
pub fn settings_page_alone() -> f32 {
    size::reading() + 2.0 * size::SCROLLBAR + size::GUTTER
}
// ---- end resp r6 additions ----

// ---- lead r6 additions ----

/// The combining long stroke [`struck`] lays over each letter.
const LONG_STROKE: char = '\u{0336}';
/// How many bytes a struck letter may take for each byte of the plain one: the letter and
/// its two-byte stroke.
const STRUCK_GROWTH: usize = 3;

/// `words` struck through: a combining long stroke after every letter but the last, which
/// gets a short one, and the font draws them as one line through the run. The toolkit's own strikethrough is thinner than a pixel
/// at the body's size and did not show at all.
/// The spaces at either end stay clear, so the stroke ends with the struck words.
#[must_use]
pub fn struck(words: &str) -> String {
    let core = words.trim();
    let start = words.len() - words.trim_start().len();
    let mut out = String::with_capacity(words.len() * STRUCK_GROWTH);
    out.push_str(&words[..start]);
    let last = core.char_indices().next_back().map_or(0, |(at, _)| at);
    for (at, c) in core.char_indices() {
        out.push(c);
        if !c.is_control() {
            out.push(if at == last {
                SHORT_STROKE
            } else {
                LONG_STROKE
            });
        }
    }
    out.push_str(&words[start + core.len()..]);
    out
}

// ---- end lead r6 additions ----

// ---- timeline r7 additions ----

/// The combining short stroke [`struck`] lays over the last letter of a run: the long one
/// reaches past its letter, and after the last one it ran on into the space after the words.
const SHORT_STROKE: char = '\u{0335}';

/// The wash behind words an edit added, in a dark layout. The light layouts' thin green sat at
/// about 1.3:1 on the dark dialog, so the added words barely stood out.
const EDIT_WASH_DARK: u8 = 0x70;

/// Height of the edit history's place in every state: the list, the gap and two lines of its
/// key. Loading and a failure take the same, so the dialog does not grow or shrink when the
/// versions come or Try again starts over.
#[must_use]
pub fn edit_history_wait() -> f32 {
    size::dialog_list() + space::s() + 2.0 * size::status_line()
}

/// Width of a row of the Forward dialog's list while the list scrolls: the dialog's body less
/// the scrollbar's strip and a gap, so the picked row's fill and a "Not encrypted" pill end
/// before the bar instead of under it.
#[must_use]
pub fn forward_row_scrolling() -> f32 {
    dialog_body() - size::SCROLLBAR - space::xs()
}

// ---- end timeline r7 additions ----
// ---- onboarding r7 additions ----

/// Height of the "Add existing rooms" list of `rows` rooms: each a list row with the room's
/// name and address, between two rows, so the empty line has room, and
/// `size::dialog_list()`. More rows scroll.
#[must_use]
pub fn add_rooms_list(rows: usize) -> f32 {
    let row = size::row() + space::xs();
    let most = (size::dialog_list() / row).floor().max(2.0);
    (rows as f32).clamp(2.0, most) * row
}

/// Width of a link preview card: room for the picture and a title of a usual length on
/// one line beside it.
pub const LINK_CARD: f32 = 400.0;

// ---- end onboarding r7 additions ----
// ---- resp r7 additions ----

/// The fill of the selected entry of the Settings tab list. In a dark layout the selection's
/// navy was 1.7:1 on the page the tabs stand on, and the entry read as a dim smudge beside its
/// accent bar: it is lifted toward the accent until it reaches [`NAV_PLATE_STEP`] on `ground`,
/// while its words keep 7:1. Elsewhere it is the room list's (`selected_nav_fill`).
#[must_use]
pub fn nav_plate(t: &Theme, ground: Color) -> Color {
    use schnellui::widgets::contrast_ratio;
    let base = selected_nav_fill(t);
    if !is_dark(t) || is_high_contrast(t) || contrast_ratio(base, ground) >= NAV_PLATE_STEP {
        return base;
    }
    let steps = 20_u32;
    let toward = |a: u8, b: u8, step: u32| {
        ((u32::from(a) * (steps - step) + u32::from(b) * step) / steps) as u8
    };
    let mut best = base;
    for step in 1..=steps {
        let fill = Color::rgb(
            toward(base.r, t.accent.r, step),
            toward(base.g, t.accent.g, step),
            toward(base.b, t.accent.b, step),
        );
        if contrast_ratio(t.text, fill) < NAV_PLATE_TEXT {
            break;
        }
        best = fill;
        if contrast_ratio(fill, ground) >= NAV_PLATE_STEP {
            break;
        }
    }
    best
}
/// See [`nav_plate`].
const NAV_PLATE_STEP: f32 = 2.1;
/// See [`nav_plate`].
const NAV_PLATE_TEXT: f32 = 6.5;

/// The window height up to which a dialog keeps only [`DIALOG_EDGE_TIGHT`] above and under
/// it (see `dialog_edge_for`). In a window of 480 or 600 the New room form showed half of its
/// join choices, and every pixel of the form's height counts there.
const DIALOG_TIGHT_UNDER: f32 = 600.0;
/// See [`DIALOG_TIGHT_UNDER`]: the dialog's shadow still shows between it and the edge.
const DIALOG_EDGE_TIGHT: f32 = 8.0;

/// The window width from which the side panel grows past [`size::dock`] ([`dock_grown`]):
/// where the room beside the list and the panel has [`ROOM_BEFORE_DOCK_GROWS`]. The list stays
/// from `size::dock_beside()` on with a narrower room; the room gets the first pixels past
/// that, not the panel.
#[must_use]
pub fn dock_grows_from() -> f32 {
    size::sidebar() + size::room_list() + ROOM_BEFORE_DOCK_GROWS + size::dock()
}
/// See [`dock_grows_from`]: a line of about 60 letters.
const ROOM_BEFORE_DOCK_GROWS: f32 = 480.0;

// ---- end resp r7 additions ----
// ---- settings r7 additions ----

/// The share of the outline in the edge of a disabled outlined button, over the divider
/// color. It is the toolkit's (`button_colors`), so the danger theme can land on the edge
/// every other disabled button has.
const DISABLED_EDGE_SHARE: f32 = 0.3;

/// The theme of an outlined button that takes something away (`views::common::danger`):
/// label and outline in the attention color. A disabled button draws its edge a share of the
/// way from the divider color to the outline, so with a red outline a disabled Remove had a
/// pale pink edge and grey words, and read as a broken button and not as one that waits. The
/// divider of this theme is moved the other way by as much, so the edge of a disabled one
/// comes out the grey of every disabled button. The words fade to the same grey as theirs.
#[must_use]
pub fn danger_outline(t: &Theme) -> Theme {
    let back = |divider: u8, outline: u8, red: u8| {
        let moved = f32::from(divider)
            + (f32::from(outline) - f32::from(red)) * DISABLED_EDGE_SHARE
                / (1.0 - DISABLED_EDGE_SHARE);
        moved.round().clamp(0.0, 255.0) as u8
    };
    let (divider, outline, red) = (t.separator, t.outline, t.attention);
    Theme {
        text: red,
        outline: red,
        separator: Color::rgb(
            back(divider.r, outline.r, red.r),
            back(divider.g, outline.g, red.g),
            back(divider.b, outline.b, red.b),
        ),
        ..*t
    }
}

/// The fill of a caution box (advice in amber, not an alarm in red). On a light page it is a
/// thin tint of a clear amber: a tint of the dark brown the words have came out a grey beige
/// beside the pink of the red alert, a mud color rather than a warning. A dark page keeps the
/// tint of its own amber, which reads there.
#[must_use]
pub fn caution_surface(t: &Theme) -> Color {
    if is_dark(t) {
        return attention_surface(&cautioned(t));
    }
    let mix = |amber: u8, ground: u8| {
        ((u16::from(amber) * CAUTION_TINT_SHARE + u16::from(ground) * (100 - CAUTION_TINT_SHARE))
            / 100) as u8
    };
    Color::rgb(
        mix(CAUTION_TINT.r, t.surface.r),
        mix(CAUTION_TINT.g, t.surface.g),
        mix(CAUTION_TINT.b, t.surface.b),
    )
}

/// The amber a light caution box is tinted with.
const CAUTION_TINT: Color = Color::rgb(0xF2, 0xA9, 0x00);
/// How much of it, in percent, the box's fill has.
const CAUTION_TINT_SHARE: u16 = 12;

/// How far a small spinner stands under the top of a lead-size heading beside it, so it sits
/// on the middle of the heading's first line.
#[must_use]
pub fn lead_spinner_drop() -> f32 {
    ((text::lead() * LINE_EMS - size::glyph_small()) / 2.0).max(0.0)
}

#[cfg(test)]
mod settings_r7_tests {
    use super::*;
    use schnellui::widgets::contrast_ratio;
    use strum::IntoEnumIterator as _;

    fn every_theme() -> Vec<(String, Theme)> {
        let mut all = Vec::new();
        for id in LayoutId::iter() {
            for (n, t) in Layout::of(id).themes().into_iter().enumerate() {
                all.push((format!("{} #{n}", id.code()), t));
            }
        }
        all
    }

    fn mix(a: Color, b: Color, share: f32) -> Color {
        let ch = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * share) as u8;
        Color::rgb(ch(a.r, b.r), ch(a.g, b.g), ch(a.b, b.b))
    }

    /// A disabled danger button has the edge of any disabled outlined button, near enough
    /// that it reads grey and not pink.
    #[test]
    fn a_disabled_danger_button_has_the_plain_disabled_edge() {
        let mut failures = Vec::new();
        for (name, t) in every_theme() {
            let plain = mix(t.separator, t.outline, DISABLED_EDGE_SHARE);
            let d = danger_outline(&t);
            let red = mix(d.separator, d.outline, DISABLED_EDGE_SHARE);
            let off = |a: u8, b: u8| a.abs_diff(b);
            let worst = off(plain.r, red.r)
                .max(off(plain.g, red.g))
                .max(off(plain.b, red.b));
            if worst > DANGER_EDGE_SLACK {
                failures.push(format!("{name}: {plain:?} against {red:?}"));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// How far, per channel, the disabled danger edge may stray from the plain one where the
    /// divider cannot move far enough.
    const DANGER_EDGE_SLACK: u8 = 24;

    /// The caution's words read on its box in every layout.
    #[test]
    fn caution_words_read_on_the_caution_box() {
        let mut failures = Vec::new();
        for (name, t) in every_theme() {
            let ratio = contrast_ratio(caution(&t), caution_surface(&t));
            if ratio < 4.5 {
                failures.push(format!("{name}: {ratio:.2}:1"));
            }
            let body = contrast_ratio(t.text, caution_surface(&t));
            if body < 4.5 {
                failures.push(format!("{name} body: {body:.2}:1"));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }
}

// ---- end settings r7 additions ----
// ---- calls r7 additions ----
/// Edge of a face in the strip a folded call card shows after its count: a glyph and a
/// little, so two initials still read at the caption's size.
#[must_use]
pub fn call_face() -> f32 {
    size::glyph() + space::xs()
}
/// Most faces a folded call card shows; the count before them says how many there are.
pub const CALL_FACES: usize = 4;
/// How many people the line under the bar of a call that fills the window names, at most.
pub const FULL_PEOPLE: usize = 6;
/// `base` for a round control of a call: round, and under the pointer a wash of the text's
/// ink over the disc, a clear step darker (lighter in a dark layout). The button's own wash
/// was about 1.15 to 1 from the disc at rest, and a dark edge in its place read as the
/// keyboard's ring.
#[must_use]
pub fn call_control(base: Theme) -> Theme {
    let mut theme = round(base);
    let wash = InteractionStyle::background(Color::rgba(
        base.text.r,
        base.text.g,
        base.text.b,
        CALL_CONTROL_HOVER,
    ));
    theme.interactions.hover = wash;
    if let Some(button) = theme.component_interactions.button.as_mut() {
        button.hover = wash;
    }
    theme
}
/// Least width of a call tile's volume menu: a slider of about 160 pixels between the rows'
/// margins.
#[must_use]
pub fn volume_menu_w() -> f32 {
    200.0
}
/// The fade at the timeline's top edge while the call's card stands over it: less than a
/// line, so a row cut by the edge is softened and a row under it whole reads whole. The card's own
/// edge parts the two.
#[must_use]
pub fn timeline_fade_under_card() -> f32 {
    space::m()
}
/// The air between the call's card and the chat under it: the card's controls' tooltips and
/// the first message both stand clear of the card's edge.
#[must_use]
pub fn gap_under_call_card() -> f32 {
    space::m()
}
/// Harmonics this loud against the echo, in dB, or louder, are strong distortion. The echo
/// setup's plan takes the strongest suppression from here on.
pub const ECHO_DISTORTION_STRONG: i16 = -15;
/// From here on up to [`ECHO_DISTORTION_STRONG`] the distortion is some; under it, little.
pub const ECHO_DISTORTION_SOME: i16 = -25;
/// A room whose noise is under this, in dBFS, is quiet for the echo setup.
pub const ROOM_QUIET_DBFS: i16 = -50;
/// From [`ROOM_QUIET_DBFS`] up to this the room has some noise; from here on it is noisy.
pub const ROOM_NOISY_DBFS: i16 = -40;
// ---- end calls r7 additions ----
// ---- timeline r8 additions ----

/// Least width of a dialog's button whose words change between states, Forward and then
/// Try again: `chars` letters of the longer label at an average letter's width, and the
/// button's padding. Both labels fit, so the button and those before it keep their places.
#[must_use]
pub fn swapping_button(chars: usize) -> f32 {
    chars as f32 * text::control() * DIGIT_WIDTH + 2.0 * size::button_pad()
}

/// The wash behind words an edit added, in a light layout. The mention's thin wash stood at
/// about 1.4:1 on the white dialog and read as a faint smudge; this one is about 2:1 and the
/// text ink keeps 10:1 on it.
const EDIT_WASH_LIGHT: u8 = 0x5C;

/// What Back and Forward take of the room header's width: the two arrows, the gap between
/// them and the bar's gap before the name. [`header_keeps`] counts them.
#[must_use]
pub fn header_nav() -> f32 {
    2.0 * size::ACTION + space::xs() + space::m()
}

/// Height of the bar under the emoji picker's open tab: at the unread rule's 2 pixels it read
/// as part of the hairline under the tabs.
#[must_use]
pub fn picker_tab_bar() -> f32 {
    size::QUOTE_RULE
}

/// Height of the accent bar under the shown tab of a dialog's row of tabs (room settings),
/// as thick as the emoji picker's: thinner, it read as part of the rule under the row.
#[must_use]
pub fn dialog_tab_mark() -> f32 {
    picker_tab_bar()
}

/// Height of the room settings' tabs and page: the row of tabs with its rule over the tallest
/// page, so the dialog keeps its height from tab to tab and has no empty foot. The tallest is
/// General (three captions, each over a field or the picture's buttons) or Access: who can
/// join, the caption and dropdown of the space whose members can join when `space_pick`, and
/// who can read the history (`None` for a space, which has none). Each is four radios when
/// the user may change it (`true`), else one row of words. `noted` adds the note over the tabs that some
/// settings are locked: two lines in its outlined panel, and the air under it. The dialog
/// takes less where the window is shorter, and the page scrolls.
#[must_use]
pub fn room_settings_area(noted: bool, join: bool, history: Option<bool>, space_pick: bool) -> f32 {
    let rows = |open: bool| (if open { 4.0 } else { 1.0 }) * size::radio_row();
    let head = size::status_line() + space::xs();
    let caption = (text::caption() * size::LINE).ceil();
    let general = 3.0 * (head + size::field()) + 2.0 * space::l();
    let mut access = head + rows(join);
    if space_pick {
        access += space::s() + 2.0 * space::xs() + caption + size::field();
    }
    if let Some(history) = history {
        access += space::l() + head + rows(history);
    }
    let tabs = size::field() + size::RULE;
    let note = if noted {
        2.0 * (size::status_line() + space::s() + size::RULE) + space::m()
    } else {
        space::none()
    };
    note + tabs + 2.0 * space::m() + general.max(access)
}

// ---- end timeline r8 additions ----

// ---- onboarding r8 additions ----

/// Width of each of the lock screen's two call buttons: half the card's body less half the gap
/// between them, so Mute and Hang up fill one row as Unlock fills its own.
#[must_use]
pub fn lock_call_button() -> f32 {
    ((form_body() - space::l()) / 2.0).floor()
}

/// Length of the member count bar of a grey row in a space's room list: a count is short.
#[must_use]
pub fn skeleton_count_bar() -> f32 {
    space::xxl() + space::xl()
}

// ---- end onboarding r8 additions ----
// ---- resp r8 additions ----
/// Height of the shadow at an edge of a scroll area (`edge_shadow`): a short one, so a row
/// half under it still reads as the row it is.
#[must_use]
pub fn edge_fade() -> f32 {
    fade_height()
}
// ---- end resp r8 additions ----
// ---- calls r8 additions ----
/// Alpha of the text's ink laid over a round call control under the pointer.
pub const CALL_CONTROL_HOVER: u8 = 0x30;
/// Most faces beside Join call in the room's header; a count after them says how many more.
pub const JOIN_FACES: usize = 3;
/// `base` for the round controls on the black stage of a picture that fills the window: their
/// discs a step lighter than the rail's, so each control shows as a disc, not a thin ring.
#[must_use]
pub fn stage_controls(base: Theme) -> Theme {
    // A light layout's green is dark: the microphone's level ring stood at about 3 to 1 on
    // the black bar. Lifted toward the bar's text it reads at once; a dark layout's green
    // already does and stays as it is.
    let positive = if schnellui::widgets::contrast_ratio(base.positive, STAGE) < STAGE_INK_CONTRAST
    {
        laid_over(
            Color::rgba(base.text.r, base.text.g, base.text.b, STAGE_GREEN_LIFT),
            base.positive,
        )
    } else {
        base.positive
    };
    Theme {
        // A disc at 0x30 was 1.5 to 1 on the black: each control showed as its white glyph
        // and a hairline, not as a button.
        surface_muted: laid_over(
            Color::rgba(base.text.r, base.text.g, base.text.b, STAGE_DISC),
            base.surface_muted,
        ),
        positive,
        ..base
    }
}
/// How much of the text's ink lies over a round control's disc on the black stage.
const STAGE_DISC: u8 = 0x50;
/// How much of the text's ink lifts a dark green on the black stage.
const STAGE_GREEN_LIFT: u8 = 0x70;
/// The contrast a mark on the black stage keeps at least.
const STAGE_INK_CONTRAST: f32 = 4.5;
// ---- end calls r8 additions ----
// ---- resp r9 additions ----

/// How far the Settings tab list in the list column stands in from the column's own padding:
/// with it the tabs start where they do in the pane, at the pane's inset, and they no longer
/// jump 8 pixels left and up when the window crosses `page_beside_list`.
#[must_use]
pub fn tabs_in_list_inset() -> f32 {
    space::l() - space::s()
}
/// Width of a Settings tab in the list column: a room row less [`tabs_in_list_inset`] at
/// both sides.
#[must_use]
pub fn tab_in_list() -> f32 {
    room_row() - 2.0 * tabs_in_list_inset()
}

/// The wash under the pointer of a layout with `accent` and `text`: see [`list_wash`]. Every
/// row, tab and radio takes it.
#[must_use]
pub const fn hover_wash(accent: Color, ink: Color) -> Color {
    // Light ink means a dark ground, where the wash takes a little more.
    let alpha = if ink.r as u16 + ink.g as u16 + ink.b as u16 > 384 {
        LIST_WASH_DARK
    } else {
        LIST_WASH
    };
    Color::rgba(
        ((ink.r as u16 + accent.r as u16) / 2) as u8,
        ((ink.g as u16 + accent.g as u16) / 2) as u8,
        ((ink.b as u16 + accent.b as u16) / 2) as u8,
        alpha,
    )
}

/// The width Forward takes in the room's header: its button and the gap before it. A panel
/// open beside the room folds Forward first and keeps Back (`HeaderKey::no_forward`).
#[must_use]
pub fn header_forward() -> f32 {
    size::ACTION + space::xs()
}
/// How much of [`HEADER_TITLE_MIN`] the room's name gives up to keep Back while a panel is
/// open beside the room: the panel is a passing state, and at 1100 the name still has about
/// 90 pixels, more than a short name needs.
#[must_use]
pub fn header_docked_slack() -> f32 {
    HEADER_TITLE_MIN / 4.0
}

/// What the edge of a scroll area lays over its content while more lies beyond that edge: a
/// soft shadow, darkest at the edge, as if the bar or the footer stood over the content. A
/// fade into the ground left a toggle or a radio cut by the edge pale, and reviewers read it as
/// disabled; a fade light enough not to do that was not seen at all, and a dialog's form looked
/// cut off hard above its buttons. A shadow darkens and never pales, so what it lies on keeps
/// its look. `ground` is the color the area lies on: a light one takes the light layout's ink,
/// a dark one black, stronger, since a shadow shows less there.
#[must_use]
pub fn edge_shadow(ground: Color) -> Color {
    if is_dark_ground(ground) {
        Color::rgba(0x00, 0x00, 0x00, EDGE_SHADOW_DARK)
    } else {
        Color::rgba(0x10, 0x15, 0x28, EDGE_SHADOW)
    }
}
/// See [`edge_shadow`]: how much of the ink lies at the very edge on a light ground, of 255.
const EDGE_SHADOW: u8 = 0x40;
/// The same of black on a dark ground.
const EDGE_SHADOW_DARK: u8 = 0x80;
/// Whether `ground` is a dark color, by its channels' sum as the palettes tell their text.
const fn is_dark_ground(ground: Color) -> bool {
    (ground.r as u16 + ground.g as u16 + ground.b as u16) < 384
}

/// `rows` with the window's raised surface of `app`, for a list row whose menu would
/// otherwise open on the list's ground: a menu takes the surface of the theme its row has,
/// and on a dark list that was darker than the page, so the menu read as a hole in it. The
/// row itself paints no surface.
#[must_use]
pub fn menu_on_raised(rows: Theme, app: &Theme) -> Theme {
    Theme {
        surface: app.surface,
        ..rows
    }
}
// ---- end resp r9 additions ----

// ---- onboarding r9 additions ----
/// The corner of a gate card (sign-in, lock, storage passphrase): the toolkit's dialog corner,
/// so the cards drawn as dialogs and as pages look alike.
#[must_use]
pub fn gate_radius(t: &Theme) -> f32 {
    t.shape.radius(GATE_RADIUS, f32::MAX).min(GATE_RADIUS_MOST)
}
/// The classic corner of a dialog in the toolkit.
const GATE_RADIUS: f32 = 12.0;
/// The toolkit's largest dialog corner.
const GATE_RADIUS_MOST: f32 = 16.0;
/// How much of the three washes a grey row's bars keep over the page, out of 255.
const SKELETON_SHARE: u8 = 0xFF;
/// How far the words of a radio list stand in from its edge: the air before the dot, the dot
/// and the gap after it. A control that belongs to one choice stands in this far under it.
#[must_use]
pub fn radio_text_indent() -> f32 {
    space::s() + size::RADIO + space::s()
}
/// Width of a dialog form's control that stands in under a radio choice.
#[must_use]
pub fn dialog_form_indented() -> f32 {
    dialog_form() - radio_text_indent()
}
// ---- end onboarding r9 additions ----
// ---- calls r9 additions ----
/// Width of the microphone control's level bar at the first step and at the last, as shares
/// of the control's edge: a dot at a whisper, half the disc at full voice.
const MIC_BAR_LEAST: f32 = 0.08;
const MIC_BAR_MOST: f32 = 0.5;
/// Where the level bar stands on the control, from its top, and how thick it is, as shares of
/// the control's edge: under the glyph, inside the disc.
const MIC_BAR_TOP: f32 = 0.8;
const MIC_BAR_THICK: f32 = 0.06;

/// The SVG of the level bar at `step` of [`MIC_FILL_STEPS`]: a short rounded bar under the
/// microphone's glyph, wider the louder the microphone is. A ring round the disc read as the
/// keyboard's focus ring; a bar under the glyph reads as a level.
#[must_use]
pub fn mic_bar_svg(step: u8) -> String {
    let share = f32::from(step.min(MIC_FILL_STEPS)) / f32::from(MIC_FILL_STEPS);
    let width = (MIC_BAR_LEAST + (MIC_BAR_MOST - MIC_BAR_LEAST) * share) * 100.0;
    let (x, y, h) = (
        50.0 - width / 2.0,
        MIC_BAR_TOP * 100.0,
        MIC_BAR_THICK * 100.0,
    );
    let r = h / 2.0;
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" height="100" viewBox="0 0 100 100" width="100"><rect x="{x}" y="{y}" width="{width}" height="{h}" rx="{r}" fill="black"/></svg>"#
    )
}

/// From this level of a meter (0 to 100) up the voice is loud: the fill turns amber.
pub const METER_LOUD: u8 = 85;
/// From this level up the microphone is close to clipping: the fill turns red.
pub const METER_CLIPS: u8 = 95;

/// The fill of a level meter at `level`: green while the sound is fine, amber when it is
/// loud and red where it clips. A meter green all the way said "good" for a voice that
/// distorted.
#[must_use]
pub fn meter_zone_ink(t: &Theme, level: u8) -> Color {
    if level >= METER_CLIPS {
        t.attention
    } else if level >= METER_LOUD {
        caution(t)
    } else {
        level_ink(t)
    }
}
/// Thickness of the corner brackets round the QR scanner's picture: twice the ring under
/// them, so they read as a viewfinder's corners and not as the ring.
pub const SCAN_CORNER_WIDTH: f32 = 2.0 * size::RING_WIDTH;
/// Length of each arm of a corner bracket round the QR scanner's picture.
pub const SCAN_CORNER: f32 = 24.0;

/// The air between the QR scanner's picture and the corner brackets round it: right on the
/// picture's edge the brackets read as its corners cut off.
#[must_use]
pub fn scan_corner_gap() -> f32 {
    space::m()
}

/// The outer edge of the QR scanner's viewfinder round a picture `inner` wide or high.
#[must_use]
pub fn scan_framed(inner: f32) -> f32 {
    inner + 2.0 * (SCAN_CORNER_WIDTH + scan_corner_gap())
}

/// The widest picture the QR scanner's viewfinder holds in `outer`.
#[must_use]
pub fn scan_frame_inner(outer: f32) -> f32 {
    outer - 2.0 * (SCAN_CORNER_WIDTH + scan_corner_gap())
}
// ---- end calls r9 additions ----
// ---- timeline r9 additions ----
/// How far a status line's second line stands in from the line's start: past a small spinner
/// or mark and its gap, under the first line's words.
#[must_use]
pub fn forward_note_indent() -> f32 {
    size::glyph_small() + space::s()
}
/// Edge of the fill under the picked tab of the emoji picker: the tab less a small margin, so
/// the fill stands clear of the rule under the tabs.
#[must_use]
pub fn picker_tab_fill() -> f32 {
    size::EMOJI_PICK - space::xs()
}
/// Thickness of the bar under a poll answer that shows its share of the votes: between the
/// small and the extra small step. At the extra small step the bars of two answers were thin
/// lines that were hard to compare.
#[must_use]
pub fn poll_share_bar() -> f32 {
    (space::s() + space::xs()) / 2.0
}
/// Where the share's bar of a poll answer starts: under the answer's words, past the room of
/// the user's check and its gap.
#[must_use]
pub fn poll_share_inset() -> f32 {
    space::s() + size::glyph_small() + space::s()
}
/// How many bars of a recording's level meter stand for one step of the microphone's level:
/// with one, the meter spread over the composer read as far-apart ticks.
pub const METER_BARS_PER_STEP: u8 = 2;
// ---- end timeline r9 additions ----
// ---- rooms3a additions ----
/// Height of a radio row whose description stands on a second line under its label: the two
/// lines, whose leading keeps the wash of the row under the pointer off the words. Beside the
/// label the description ran on in a ragged line of grey. Air on top of the leading pushed the
/// public New room form past the fold of a 700 pixel window.
#[must_use]
pub fn radio_row_described() -> f32 {
    2.0 * size::status_line()
}
/// Rows of the New room form's topic in a window too short for the whole form: one, so the
/// public form with its address fits above the fold. The field still takes more lines and
/// scrolls them.
pub const TOPIC_ROWS_PACKED: u32 = 1;
/// `t` for a switch whose off state is outlined in the muted ink. In the toolkit's own grey,
/// which only just holds 3:1, an off switch read as faint as a disabled one next to its bold
/// name. On stays the filled accent with the light knob, so off and on differ in fill, knob
/// and ink.
#[must_use]
pub fn strong_switch(t: &Theme) -> Theme {
    Theme {
        media: t.text_muted,
        outline: t.text_muted,
        ..*t
    }
}
/// `t` with a field's hint a step lighter than the muted text, so an empty field's example does
/// not read as a value typed in: the muted ink stepped toward the ground while it keeps
/// [`HINT_INK`] on it. High contrast keeps its muted ink, its 7 to 1 floor.
#[must_use]
pub fn field_hint(t: &Theme) -> Theme {
    use schnellui::widgets::contrast_ratio;
    if is_high_contrast(t) {
        return *t;
    }
    let steps = 10_u32;
    let toward = |a: u8, b: u8, step: u32| {
        ((u32::from(a) * (steps - step) + u32::from(b) * step) / steps) as u8
    };
    let (from, ground) = (t.text_muted, t.surface);
    let mut ink = from;
    for step in 1..=steps {
        let next = Color::rgb(
            toward(from.r, ground.r, step),
            toward(from.g, ground.g, step),
            toward(from.b, ground.b, step),
        );
        if contrast_ratio(next, ground) < HINT_INK {
            break;
        }
        ink = next;
    }
    Theme {
        text_muted: ink,
        ..*t
    }
}

/// Contrast a field's hint keeps on the field: a little over the 4.5 to 1 of body text.
const HINT_INK: f32 = 4.6;

/// The track under a poll answer's share bar: halfway from the outline to the separator. In
/// the outline's grey the track was as dark as a field's edge, and the muted fill of an answer
/// that lost hardly stood out from it.
#[must_use]
pub fn share_track(t: &Theme) -> Color {
    let mid = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
    Color::rgb(
        mid(t.outline.r, t.separator.r),
        mid(t.outline.g, t.separator.g),
        mid(t.outline.b, t.separator.b),
    )
}
/// Height of the Forward dialog's status band over its buttons: two lines, a headline and the
/// line under it. Every state fills the same band (what to do, where the copy goes and a
/// warning, the copy on its way, a failure), so the dialog keeps its height: a failure that
/// came in as a block of its own made the dialog grow and moved the buttons.
#[must_use]
pub fn forward_status_band() -> f32 {
    2.0 * size::status_line() + space::xs()
}
// ---- end rooms3a additions ----

#[cfg(test)]
mod gate_scale_tests {
    use super::gate_scale;

    #[test]
    fn the_gauge_maps_onto_the_threshold_slider() {
        // -60 dB is the bottom of both scales.
        assert_eq!(gate_scale(0), 0);
        // -40 dB: 41.7 on the gauge, the middle of the slider.
        assert_eq!(gate_scale(42), 50);
        // -20 dB and louder fill the bar.
        assert_eq!(gate_scale(84), 100);
        assert_eq!(gate_scale(100), 100);
    }
}

/// The grow factors of a share bar's fill and of the rest of its track, out of a hundred.
#[must_use]
pub fn share_split(percent: u32) -> (f32, f32) {
    let filled = percent.min(100) as f32;
    (filled, 100.0 - filled)
}

// ---- Sign-in, lock, setup and Settings page sizes ----

/// The least width inside a side panel for the thread's Send to stand beside the reply
/// field. A panel docked beside the room has less: Send goes under the field there, so the
/// words keep the panel's width and do not wrap after two or three of them.
#[must_use]
pub fn send_beside_min() -> f32 {
    360.0
}

/// The place of the registration form, which is taller than every sign-in step.
#[must_use]
pub fn signup_slot() -> f32 {
    37.0 * space::l()
}

/// The place of the lock screen's card: the card with the call controls under it.
#[must_use]
pub fn lock_slot() -> f32 {
    20.0 * space::l()
}

/// The place of the setup wizard's column: its head, the Appearance step (the tallest) and
/// the buttons under it.
#[must_use]
pub fn setup_slot() -> f32 {
    40.0 * space::l()
}

/// The least room over and under a centred sign-in or lock card in a short window.
#[must_use]
pub fn auth_edge() -> f32 {
    space::l()
}

/// The fade at the top and bottom of a Settings page, twice a list's: a card title that
/// scrolls under the bar thins out instead of being cut through its letters. At a step
/// taller the tops of the letters still showed under the bar's rule.
#[must_use]
pub fn settings_fade() -> f32 {
    fade_height() + space::xs()
}

/// Air under the last card of a Settings page, so its last row of buttons clears the fade and
/// the window's edge when the page is scrolled to its end.
#[must_use]
pub fn settings_page_end() -> f32 {
    space::xl()
}

/// Width of the narrow Settings tab strip when it shows the tabs' labels: room for a label of
/// about [`NAV_WORD`] letters on one line in the caption size.
#[must_use]
pub fn settings_tabs_words() -> f32 {
    size::settings_tabs_narrow() + space::l()
}

/// The longest label, in letters, a narrow Settings tab shows as it is. A longer one ("Audio
/// and calls", German compounds such as "Erweiterungen", whose wide letters ran past the
/// strip at 13) uses the catalog's short form, so no entry wraps to a second line.
pub const NAV_WORD: usize = 12;

/// Where the gate card of the storage passphrase stands in a window `width` by `height`: its
/// top edge where the sign-in card's is, its middle across. The dialog stage has a padding of
/// its own, which the offset counts from. `None` while the window's size is not known.
#[must_use]
pub fn gate_origin(width: f32, height: f32) -> Option<(f32, f32)> {
    (height > 0.0).then(|| {
        (
            (width - size::form()) * HALF - space::xl(),
            (height - size::auth_typical()) * HALF - space::xl(),
        )
    })
}

/// How many letters of a long web address a one-line link shows before its middle is cut.
pub const LINK_SHOWN: usize = 40;

/// One half, for a filler that stands for half a card.
pub const HALF: f32 = 0.5;
/// How many letters of the start and of the end of a cut address show.
pub const LINK_HEAD: usize = 27;
pub const LINK_TAIL: usize = 12;

/// The air over the icon and under the words of a narrow Settings tab, so a label on two lines
/// does not touch the pill's edges.
#[must_use]
pub fn settings_tab_air() -> f32 {
    space::xs() / 2.0
}

// ---- Room list, rail, overview and room header (fix1-B) ----

/// Width of a labelled button beside a row of a list, such as Unban beside a banned person:
/// room for its word in the languages the app speaks, so every such button is as wide.
#[must_use]
pub fn inline_action() -> f32 {
    2.0 * size::ACTION
}
/// Width of the rule down the left side of a notice on Home, in the color of its severity.
#[must_use]
pub fn notice_rule() -> f32 {
    space::xs()
}
/// The room a list row keeps at its end for the word that says what a click on it does,
/// such as Invite in the Invite dialog: the word in either language and the air after it.
#[must_use]
pub fn row_action_word() -> f32 {
    2.0 * size::ACTION + space::m()
}
/// How far the dots of a "more" button stand in from the end of its button: half the
/// button less half a dot. A labelled button beside a row of such buttons ends here.
#[must_use]
pub fn kebab_edge() -> f32 {
    size::ACTION / 2.0 - size::glyph() / 12.0
}
/// Horizontal padding inside a count's pill drawn outside a list row, as the row's own.
#[must_use]
pub fn pill_pad() -> f32 {
    space::xs() + space::xs() / 2.0
}
/// Vertical padding inside such a pill.
#[must_use]
pub fn pill_pad_v() -> f32 {
    space::xs() / 2.0
}
/// The column a space row's count stands in, right-aligned: wide enough for two digits.
/// More stand out to the left of it.
#[must_use]
pub fn count_column() -> f32 {
    caption_wide(2) + pill_pad() + pill_pad()
}
/// The room a space row keeps at its end for its pin and count columns, with the gap
/// between them and before the name.
#[must_use]
pub fn space_marks() -> f32 {
    size::glyph_small() + space::s() + count_column() + space::xs()
}
/// Edge of the call control at the end of a room row for calls: as large as the room's mark
/// at the row's start.
#[must_use]
pub fn row_call() -> f32 {
    size::row_mark()
}
/// The room a row for calls keeps at its end for that control, with a gap before its time and
/// its count.
#[must_use]
pub fn row_call_room() -> f32 {
    row_call() + space::s()
}
/// How far a muted room's bell stands in from the row's end: the row's padding, the pill's
/// own and half the room its two em spaces keep beyond the bell.
#[must_use]
pub fn bell_inset() -> f32 {
    space::s() + space::s() + space::xs() / 2.0
}
/// How far a muted room's bell stands above the row's lower edge, centred on the count's
/// pill in the second line.
#[must_use]
pub fn bell_drop() -> f32 {
    space::s() + space::xs()
}
/// Height of a labelled button beside a list row (`inline_action`): lower than a dialog's
/// button, so it sits inside the row and does not outweigh it.
#[must_use]
pub fn inline_action_height() -> f32 {
    size::ACTION - space::s()
}

/// Edge of the unread dot on a server's rail entry: a dot at the entry's top right corner,
/// ringed in the strip's color as the count pill of Direct messages is. At 6 pixels in the
/// strip beside the entry it was hard to see and read as a piece of the selection bar; at 10
/// in the accent it was still a small blob reviewers missed.
#[must_use]
pub fn rail_news_dot() -> f32 {
    space::s() + space::xs()
}

/// The unread dot of a server's entry with its ring in the strip's color around it.
#[must_use]
pub fn rail_news_ringed() -> f32 {
    rail_news_dot() + 2.0 * size::BADGE_RING
}

/// What the Share location dialog keeps above its scrolling fields: three lines of help, the
/// paste field with its name, and the two lines that say what it read.
#[must_use]
pub fn location_head_tall() -> f32 {
    6.0 * size::status_line() + size::field() + 3.0 * space::m()
}

/// What the outcome of a send takes beside the Share location buttons: up to two lines and
/// its gap from the fields.
#[must_use]
pub fn location_outcome_tall() -> f32 {
    2.0 * size::status_line() + space::m()
}

/// The least width the room's name keeps in the room header. Under it the header folds its
/// lesser buttons into the room's menu: at 120 pixels a name of about a dozen letters reads.
pub const HEADER_TITLE_MIN: f32 = 120.0;

/// The least width of the room's pane that keeps [`HEADER_TITLE_MIN`] for the name beside
/// Back and Forward and `actions` pixels of buttons: the pane's padding at both sides, the
/// gutter at its right, the two arrows and the bar's gaps.
#[must_use]
pub fn header_keeps(actions: f32) -> f32 {
    2.0 * space::l()
        + size::GUTTER
        + 2.0 * size::ACTION
        + space::xs()
        + 2.0 * space::m()
        + HEADER_TITLE_MIN
        + actions
}

/// `t` with its text in the muted ink, for a row that steps back: a muted room in the room
/// list, a banned member in the member list. The muted ink keeps 4.5:1 on the list, so the
/// row still reads; it is only quieter than its neighbours.
#[must_use]
pub fn dimmed(t: &Theme) -> Theme {
    Theme {
        text: t.text_muted,
        ..*t
    }
}

// ---------------------------------------------------------------------------------------
// The room a dialog whose form grows with the window plans with. A dialog opens in the middle
// of the window (`views::common::dialog_shell`), and a form as tall as the window allows
// keeps a share of a tall window's height free above it, so it does not reach from the top
// edge to the bottom one. A short window keeps only [`DIALOG_EDGE`] above it: at 700 pixels
// the large layout's tall dialogs needed every pixel to show their buttons.
// ---------------------------------------------------------------------------------------

/// The window height up to which a dialog keeps only [`DIALOG_EDGE`] above it.
const DIALOG_TOP_FROM: f32 = 640.0;
/// The share of each pixel of height past [`DIALOG_TOP_FROM`] that goes above a dialog: 78
/// pixels at 900, 132 at 1080.
const DIALOG_TOP_SHARE: f32 = 0.3;
/// The least room between a dialog and the window's edges: what the toolkit left before.
const DIALOG_EDGE: f32 = 24.0;
/// The most room above a dialog: in a very tall window it still opens in the upper part.
const DIALOG_TOP_MAX: f32 = 144.0;

/// The room above a dialog in a window `window_h` high. An unknown height (nothing drawn
/// yet) gets the least.
#[must_use]
pub fn dialog_top(window_h: f32) -> f32 {
    if window_h <= 0.0 {
        return DIALOG_EDGE;
    }
    ((window_h - DIALOG_TOP_FROM) * DIALOG_TOP_SHARE)
        .round()
        .clamp(DIALOG_EDGE, DIALOG_TOP_MAX)
}

/// The window height a dialog whose form grows with the window may plan with: the window less
/// the extra room [`dialog_top`] keeps above the dialog, so the dialog with
/// [`DIALOG_EDGE`] above and below it still ends above the window's bottom edge. Give it to
/// [`room_form_height`].
#[must_use]
pub fn dialog_window(window_h: f32) -> f32 {
    if window_h <= 0.0 {
        return window_h;
    }
    window_h - (dialog_top(window_h) - DIALOG_EDGE)
}

// ---- media viewer ----

/// How many times the timeline's room a picture has in a viewer whose window is not drawn yet.
const VIEWER_SCALE_MAX: f32 = 2.0;

/// The room a picture or a video has in the viewer of a window `window` (width, height):
/// the window less the dialog's edge and padding all round, the title line above and
/// `below` under it, which a video's controls take. A window not drawn yet has twice the
/// timeline's room for a picture.
fn viewer_room((width, height): (f32, f32), below: f32) -> (f32, f32) {
    if width <= 0.0 || height <= 0.0 {
        return (
            size::IMAGE_MAX_W * VIEWER_SCALE_MAX,
            size::IMAGE_MAX_H * VIEWER_SCALE_MAX,
        );
    }
    let edge = dialog_edge_for(height);
    let inset = 2.0 * (edge + space::l());
    (
        (width - inset).max(0.0),
        (height - inset - viewer_head() - space::s() - below).max(0.0),
    )
}

/// The size a picture or a video `pixels` (width, height) big is drawn at in the viewer of a
/// window `window`, with `below` taken under it: as large as the room allows, its shape kept,
/// so the dialog takes the window less its edges. Never larger than its own pixels, one to a
/// point (the display's scale factor makes them sharp): scaled up, a small picture turned to
/// blur. A size nobody gave is 16 by 9, as large as the room allows.
#[must_use]
pub fn viewer_fit(window: (f32, f32), pixels: Option<(u32, u32)>, below: f32) -> (f32, f32) {
    let (most_w, most_h) = viewer_room(window, below);
    let known = pixels.filter(|(w, h)| *w > 0 && *h > 0);
    let (width, height) = match known {
        Some((w, h)) => (w as f32, h as f32),
        None => (size::VIDEO_UNKNOWN_W, size::VIDEO_UNKNOWN_H),
    };
    let most = if known.is_some() { 1.0 } else { f32::MAX };
    let scale = (most_w / width).min(most_h / height).min(most).max(0.0);
    ((width * scale).floor(), (height * scale).floor())
}

/// Height of the viewer's title line: the height of the Close button in it.
#[must_use]
pub fn viewer_head() -> f32 {
    size::SMALL
}

/// What a video's controls take under its picture in the viewer: the round Play and the gap
/// above it.
#[must_use]
pub fn viewer_controls() -> f32 {
    PLAY_ROUND + space::xs()
}

/// Width of what the viewer dialog `width` wide holds: the dialog less its padding.
#[must_use]
pub fn viewer_body(width: f32) -> f32 {
    (width - 2.0 * space::l()).max(0.0)
}

/// The widest the log viewer gets: lines of the log are long, and wider than this a line
/// is hard to follow from its time to its end.
pub const LOG_DIALOG_MOST: f32 = 1040.0;
/// The tallest the log viewer's list gets.
pub const LOG_LIST_MOST: f32 = 560.0;

/// Width of the log viewer in a window `window` (width, height): as wide as the window lets
/// it, less its edges, up to [`LOG_DIALOG_MOST`], and never narrower than other dialogs.
#[must_use]
pub fn log_dialog((width, height): (f32, f32)) -> f32 {
    if width <= 0.0 {
        return size::dialog();
    }
    (width - 2.0 * dialog_edge_for(height))
        .min(LOG_DIALOG_MOST)
        .max(size::dialog().min(width))
        .max(0.0)
}

/// Height of the log viewer's list in a window `window_h` tall: what the window leaves under
/// the title, the filter and the buttons, at least a short dialog list.
#[must_use]
pub fn log_list(window_h: f32) -> f32 {
    let row = size::field();
    let room = dialog_window(window_h) - 2.0 * DIALOG_EDGE - 7.0 * row;
    room.clamp(size::dialog_list(), LOG_LIST_MOST.max(size::dialog_list()))
}

/// Width of the viewer dialog around a picture or a video `media_w` wide in a window
/// `window`: no narrower than any other dialog, so the name over a tall picture has room,
/// and no wider than the window less its edges.
#[must_use]
pub fn viewer_width(media_w: f32, (width, height): (f32, f32)) -> f32 {
    let wanted = (media_w + 2.0 * space::l()).max(size::dialog());
    if width <= 0.0 {
        return wanted;
    }
    wanted.min((width - 2.0 * dialog_edge_for(height)).max(0.0))
}
