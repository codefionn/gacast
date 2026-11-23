//! The user's own layouts: their values, the JSON file they are stored and shared in, the checks
//! an imported file passes, and the editor's draft with its undo history.
//!
//! A custom layout is a copy of a built-in one with edited tokens. It is a fixed color set (one
//! theme), so it does not follow the system. Nothing here touches a window: the [`crate::Ui`]
//! owns the list and the open editor.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};

use schnellui::ThemeMode;
use schnellui::scene::Color;
use schnellui::widgets::contrast_ratio;
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::{Number, Value};

use crate::theme::{Layout, LayoutId, Rail, SHAPE, Sizes, Spaces, Texts, components, interactions};

/// The version of the file format. A newer file is refused.
pub const VERSION: u64 = 1;
/// The longest layout name.
pub const MAX_NAME: usize = 60;
/// The largest layout file read.
pub const MAX_FILE: usize = 256 * 1024;
/// Text on its ground below this ratio is refused: a layout the user cannot read is not saved
/// or imported.
pub const HARD_FLOOR: f32 = 3.0;
/// Text below this ratio draws a warning.
pub const WARN_FLOOR: f32 = 4.5;

/// The id a custom layout is stored under: `custom:<uuid>`.
pub const ID_PREFIX: &str = "custom:";

/// A layout of the user's.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomLayout {
    /// The uuid, without the `custom:` prefix.
    pub id: String,
    pub name: String,
    /// The layout is a dark one. Says which built-in it resets to.
    pub dark: bool,
    pub layout: Layout,
}

impl CustomLayout {
    /// The stored id of the layout: `custom:<uuid>`.
    #[must_use]
    pub fn code(&self) -> String {
        format!("{ID_PREFIX}{}", self.id)
    }
}

/// The uuid in a stored id, if it is a custom one.
#[must_use]
pub fn custom_id(code: &str) -> Option<&str> {
    let id = code.trim().strip_prefix(ID_PREFIX)?;
    valid_id(id).then_some(id)
}

fn valid_id(id: &str) -> bool {
    (8..=40).contains(&id.len()) && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// A new random id in the shape of a version 4 uuid.
#[must_use]
pub fn new_id() -> String {
    let word = |salt: u64| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(salt);
        hasher.finish()
    };
    let (a, b) = (word(1), word(2));
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&a.to_be_bytes());
    bytes[8..].copy_from_slice(&b.to_be_bytes());
    bytes[6] = bytes[6] & 0x0F | 0x40;
    bytes[8] = bytes[8] & 0x3F | 0x80;
    let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        hex[..4].concat(),
        hex[4..6].concat(),
        hex[6..8].concat(),
        hex[8..10].concat(),
        hex[10..].concat()
    )
}

// ---------------------------------------------------------------------------------------
// Tokens
// ---------------------------------------------------------------------------------------

/// A color of a layout the editor and the file know by a key.
pub struct ColorToken {
    /// The key in the file and in the catalog: `layout.color.<key>`.
    pub key: &'static str,
    pub get: fn(&Layout) -> Color,
    pub set: fn(&mut Layout, Color),
}

fn theme_of(l: &Layout) -> schnellui::widgets::Theme {
    l.theme(false)
}

fn put_theme(l: &mut Layout, mut t: schnellui::widgets::Theme) {
    // The hover and focus colors follow the accent, the text and the selection.
    t.interactions = interactions(t.accent, t.text, t.selection);
    t.component_interactions = components(t.accent, t.text);
    // A high contrast layout keeps the yellow keyboard ring of the built-in one, so a copy of
    // it and a file made from it show focus as it does.
    if crate::theme::is_high_contrast(&t) {
        t = crate::theme::with_hc_ring(t);
    }
    l.colors = ThemeMode::Fixed(t);
}

macro_rules! theme_colors {
    ($($key:ident),* $(,)?) => {
        &[$(ColorToken {
            key: stringify!($key),
            get: |l| theme_of(l).$key,
            set: |l, c| {
                let mut t = theme_of(l);
                t.$key = c;
                put_theme(l, t);
            },
        },)*]
    };
}

macro_rules! rail_colors {
    ($($key:ident => $field:ident),* $(,)?) => {
        &[$(ColorToken {
            key: stringify!($key),
            get: |l| l.rail.$field,
            set: |l, c| l.rail.$field = c,
        },)*]
    };
}

/// The window's colors.
pub const THEME_COLORS: &[ColorToken] = theme_colors![
    page,
    surface,
    surface_muted,
    text,
    text_muted,
    accent,
    on_accent,
    separator,
    outline,
    selection,
    text_selection,
    disabled,
    positive,
    attention,
    media,
];

/// The rail's colors.
pub const RAIL_COLORS: &[ColorToken] = rail_colors![
    rail_strip => strip,
    rail_disc => disc,
    rail_text => text,
    rail_text_muted => text_muted,
    rail_accent => accent,
    rail_on_accent => on_accent,
    rail_selection => selection,
    rail_separator => separator,
    rail_outline => outline,
];

/// Every color token: the window's, then the rail's.
pub fn colors() -> impl Iterator<Item = &'static ColorToken> {
    THEME_COLORS.iter().chain(RAIL_COLORS)
}

/// The color token called `key`.
#[must_use]
pub fn color_token(key: &str) -> Option<&'static ColorToken> {
    colors().find(|t| t.key == key)
}

/// The text colors, which the editor shows a contrast line under.
pub const TEXT_COLORS: &[&str] = &[
    "text",
    "text_muted",
    "on_accent",
    "rail_text",
    "rail_text_muted",
    "rail_on_accent",
];

/// The sizes a slider of the editor covers, besides the spacing and the type.
pub const SIZE_SLIDERS: &[&str] = &[
    "sidebar",
    "room_list",
    "row",
    "field",
    "icon",
    "glyph",
    "call_button",
    "form",
    "dialog",
    "content",
    "tile_w",
    "tile_h",
];

/// A group of numbers in a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Space,
    Type,
    Size,
    /// The corner roundness of controls.
    Radius,
    /// The padding of controls.
    Density,
}

impl Group {
    /// The key of the group in the file.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Group::Space => "space",
            Group::Type => "type",
            Group::Size => "size",
            Group::Radius => "radius",
            Group::Density => "density",
        }
    }
}

/// The value of a number token.
#[must_use]
pub fn number(l: &Layout, group: Group, key: &str) -> Option<f32> {
    match group {
        Group::Space => l.space.get(key),
        Group::Type => l.text.get(key),
        Group::Size => l.size.get(key),
        Group::Radius => Some(l.theme(false).shape.roundness),
        Group::Density => Some(l.theme(false).shape.density),
    }
}

/// Sets a number token, clamped to its range. False when there is no such token.
pub fn set_number(l: &mut Layout, group: Group, key: &str, value: f32) -> bool {
    let Some((min, max)) = range(group, key) else {
        return false;
    };
    let value = round(value.clamp(min, max));
    match group {
        Group::Space => l.space.set(key, value),
        Group::Type => l.text.set(key, value),
        Group::Size => l.size.set(key, value),
        Group::Radius | Group::Density => {
            let mut t = theme_of(l);
            if group == Group::Radius {
                t.shape.roundness = value;
            } else {
                t.shape.density = value;
            }
            put_theme(l, t);
            true
        }
    }
}

/// The least and the most a number token may be.
#[must_use]
pub fn range(group: Group, key: &str) -> Option<(f32, f32)> {
    let base = match group {
        Group::Space if key != "none" => Spaces::BASE.get(key)?,
        Group::Space => return None,
        Group::Type => {
            let base = Texts::BASE.get(key)?;
            return Some((round(base * 0.75), round(base * 2.0)));
        }
        Group::Size => Sizes::BASE.get(key)?,
        Group::Radius => return Some((0.0, 4.0)),
        Group::Density => return Some((0.5, 1.5)),
    };
    Some((round(base * 0.5), round(base * 2.0)))
}

/// Every number token of the file, as a group and a key.
pub fn numbers() -> impl Iterator<Item = (Group, &'static str)> {
    let spaces = Spaces::NAMES
        .iter()
        .filter(|k| **k != "none")
        .map(|k| (Group::Space, *k));
    let texts = Texts::NAMES.iter().map(|k| (Group::Type, *k));
    let sizes = Sizes::NAMES.iter().map(|k| (Group::Size, *k));
    spaces.chain(texts).chain(sizes)
}

/// `value` to a hundredth, so a slider's float noise stays out of the file.
fn round(value: f32) -> f32 {
    (value * 100.0).round() / 100.0
}

// ---------------------------------------------------------------------------------------
// Colors as text
// ---------------------------------------------------------------------------------------

/// `#rrggbb`.
#[must_use]
pub fn hex(color: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// A color from `#rrggbb`, `rrggbb` or `#rgb`.
#[must_use]
pub fn parse_hex(text: &str) -> Option<Color> {
    let digits = text.trim().trim_start_matches('#');
    if !digits.is_ascii() {
        return None;
    }
    let byte = |s: &str| u8::from_str_radix(s, 16).ok();
    match digits.len() {
        6 => Some(Color::rgb(
            byte(&digits[0..2])?,
            byte(&digits[2..4])?,
            byte(&digits[4..6])?,
        )),
        3 => {
            let nibble = |i: usize| byte(&digits[i..=i]).map(|n| n * 17);
            Some(Color::rgb(nibble(0)?, nibble(1)?, nibble(2)?))
        }
        _ => None,
    }
}

/// A number typed in either language: `14`, `0.9` or `0,9`. Anything else is not a number.
#[must_use]
pub fn parse_number(text: &str) -> Option<f32> {
    let value: f32 = text.trim().replace(',', ".").parse().ok()?;
    value.is_finite().then_some(value)
}

/// A color typed whole: `#` and six digits, or six digits. A field applies a color only when
/// it is whole, so a half-typed one never changes the draft.
#[must_use]
pub fn parse_full_hex(text: &str) -> Option<Color> {
    let digits = text.trim().trim_start_matches('#');
    (digits.len() == "rrggbb".len())
        .then(|| parse_hex(digits))
        .flatten()
}

/// The preset palette: the colors a token can be set to with one click.
pub const PRESETS: &[Color] = &[
    Color::rgb(0x8E, 0x95, 0xB0),
    Color::rgb(0xDD, 0xE3, 0xFB),
    Color::rgb(0x10, 0x15, 0x28),
    Color::rgb(0x00, 0x00, 0x00),
    Color::rgb(0x1B, 0x3B, 0xCB),
    Color::rgb(0x93, 0xA4, 0xFF),
    Color::rgb(0x1A, 0x7F, 0x4B),
    Color::rgb(0xC6, 0x36, 0x30),
    Color::rgb(0xCF, 0x9A, 0x58),
    Color::rgb(0x7B, 0x3F, 0xB5),
];

/// The least and the most the type scale slider sets: a factor of the base sizes.
pub const SCALE_RANGE: (f32, f32) = (0.75, 2.0);

/// Whether `color` is nearer to black than to white, so a layout of it is a dark one.
#[must_use]
pub fn is_dark(color: Color) -> bool {
    contrast_ratio(color, Color::rgb(0, 0, 0)) < contrast_ratio(color, Color::rgb(255, 255, 255))
}

// ---------------------------------------------------------------------------------------
// Contrast
// ---------------------------------------------------------------------------------------

/// One text color on one ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub text: &'static str,
    pub ground: &'static str,
    pub ratio: f32,
}

const PAIRS: &[(&str, &str)] = &[
    ("text", "page"),
    ("text", "surface"),
    ("text", "surface_muted"),
    ("text", "selection"),
    ("text_muted", "page"),
    ("text_muted", "surface"),
    ("text_muted", "surface_muted"),
    // A selected room row keeps its preview line in the muted color.
    ("text_muted", "selection"),
    ("on_accent", "accent"),
    ("rail_text", "rail_strip"),
    ("rail_text", "rail_disc"),
    ("rail_text_muted", "rail_strip"),
    ("rail_text_muted", "rail_disc"),
    ("rail_on_accent", "rail_accent"),
];

/// The contrast of every text color on its grounds.
#[must_use]
pub fn contrast(l: &Layout) -> Vec<Pair> {
    PAIRS
        .iter()
        .filter_map(|(text, ground)| {
            let (t, g) = (color_token(text)?, color_token(ground)?);
            Some(Pair {
                text,
                ground,
                ratio: contrast_ratio((t.get)(l), (g.get)(l)),
            })
        })
        .collect()
}

/// The worst pair under the hard floor, if any.
#[must_use]
pub fn unreadable(l: &Layout) -> Option<Pair> {
    contrast(l)
        .into_iter()
        .filter(|p| p.ratio < HARD_FLOOR)
        .min_by(|a, b| a.ratio.total_cmp(&b.ratio))
}

/// The pair of text color `key` with the least contrast.
#[must_use]
pub fn worst_of(l: &Layout, key: &str) -> Option<Pair> {
    contrast(l)
        .into_iter()
        .filter(|p| p.text == key)
        .min_by(|a, b| a.ratio.total_cmp(&b.ratio))
}

// ---------------------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------------------

/// Why a file is not a layout this build takes. Nothing changes when a file is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum LayoutError {
    /// The text is not JSON, or too large.
    NotJson,
    /// JSON, but not a layout file.
    NotLayout,
    /// From a newer gacast, or a version nobody wrote.
    Version(u64),
    /// A token is missing: its path, `colors.text`.
    Missing(String),
    /// A token has the wrong kind of value: its path.
    Invalid(String),
    OutOfRange {
        token: String,
        value: f32,
        min: f32,
        max: f32,
    },
    /// A text color on its ground is under the hard floor.
    Contrast(Pair),
}

/// A layout read from a file, before it has an id.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub name: String,
    pub dark: bool,
    pub layout: Layout,
}

/// A name the user may give: trimmed, not empty, not longer than [`MAX_NAME`], no control
/// characters.
#[must_use]
pub fn clean_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty() && name.chars().count() <= MAX_NAME && !name.chars().any(char::is_control))
        .then(|| name.to_owned())
}

/// `name`, or `name (2)`, `name (3)` and so on when another layout of `taken` has it.
#[must_use]
pub fn unique_name(name: &str, taken: &[String]) -> String {
    let lower = |s: &str| s.to_lowercase();
    let used = |candidate: &str| taken.iter().any(|t| lower(t) == lower(candidate));
    if !used(name) {
        return name.to_owned();
    }
    (2..)
        .map(|n| format!("{name} ({n})"))
        .find(|candidate| !used(candidate))
        .unwrap_or_else(|| name.to_owned())
}

/// A copy of built-in layout `id` as the start of a custom one. `System` copies the light or the
/// dark layout, as `dark` says: the one the window shows now.
#[must_use]
pub fn copy_of(id: LayoutId, dark: bool) -> (Layout, bool) {
    let id = match id {
        LayoutId::System if dark => LayoutId::Dark,
        LayoutId::System => LayoutId::Light,
        other => other,
    };
    let mut layout = Layout::of(id);
    let theme = layout.theme(false);
    layout.colors = ThemeMode::Fixed(theme);
    (layout, is_dark(theme.page))
}

fn number_value(v: f32) -> Value {
    // The shortest text of the f32, read back as the f64 that prints the same.
    let exact: f64 = v.to_string().parse().unwrap_or(0.0);
    Number::from_f64(exact).map_or(Value::Null, Value::Number)
}

/// The JSON a layout is written as, with its keys in the order of the file. serde_json keeps
/// the order of a map only with its `preserve_order` feature, which every crate of the build
/// would then share, so the order lives here.
enum Out {
    Leaf(Value),
    Object(Vec<(String, Out)>),
}

impl Out {
    fn leaf(value: impl Into<Value>) -> Self {
        Self::Leaf(value.into())
    }
}

impl Serialize for Out {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Out::Leaf(value) => value.serialize(serializer),
            Out::Object(pairs) => {
                let mut map = serializer.serialize_map(Some(pairs.len()))?;
                for (key, value) in pairs {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
        }
    }
}

/// The file's JSON for a layout, as the pairs of its top level object.
fn to_pairs(name: &str, dark: bool, layout: &Layout) -> Vec<(String, Out)> {
    let mut root = vec![
        ("gacast_layout".to_owned(), Out::leaf(VERSION)),
        ("name".to_owned(), Out::leaf(name)),
        (
            "mode".to_owned(),
            Out::leaf(if dark { "dark" } else { "light" }),
        ),
        ("source".to_owned(), Out::leaf(layout.id.code())),
    ];
    let colors_map = colors()
        .map(|token| (token.key.to_owned(), Out::leaf(hex((token.get)(layout)))))
        .collect();
    root.push(("colors".to_owned(), Out::Object(colors_map)));
    for group in [
        Group::Space,
        Group::Radius,
        Group::Density,
        Group::Type,
        Group::Size,
    ] {
        let key = group.key();
        if matches!(group, Group::Radius | Group::Density) {
            let v = number(layout, group, key).unwrap_or(1.0);
            root.push((key.to_owned(), Out::Leaf(number_value(v))));
            continue;
        }
        let map = numbers()
            .filter(|(g, _)| *g == group)
            .map(|(g, k)| {
                let v = number(layout, g, k).unwrap_or(0.0);
                (k.to_owned(), Out::Leaf(number_value(v)))
            })
            .collect();
        root.push((key.to_owned(), Out::Object(map)));
    }
    root
}

/// The text of a layout file.
#[must_use]
pub fn to_json(layout: &CustomLayout) -> String {
    let value = Out::Object(to_pairs(&layout.name, layout.dark, &layout.layout));
    serde_json::to_string_pretty(&value).unwrap_or_default() + "\n"
}

/// Checks `text` as a whole and reads it. Nothing is built from a file that fails any check.
///
/// # Errors
///
/// The first thing that is wrong with the file.
pub fn from_json(text: &str) -> Result<Loaded, LayoutError> {
    if text.len() > MAX_FILE {
        return Err(LayoutError::NotJson);
    }
    let value: Value = serde_json::from_str(text).map_err(|_| LayoutError::NotJson)?;
    from_value(&value)
}

fn from_value(value: &Value) -> Result<Loaded, LayoutError> {
    let root = value.as_object().ok_or(LayoutError::NotLayout)?;
    let version = root.get("gacast_layout").ok_or(LayoutError::NotLayout)?;
    match version.as_u64() {
        Some(VERSION) => {}
        Some(other) => return Err(LayoutError::Version(other)),
        None => return Err(LayoutError::Invalid("gacast_layout".into())),
    }
    let name = root
        .get("name")
        .ok_or_else(|| LayoutError::Missing("name".into()))?
        .as_str()
        .and_then(clean_name)
        .ok_or_else(|| LayoutError::Invalid("name".into()))?;
    let dark = match root
        .get("mode")
        .ok_or_else(|| LayoutError::Missing("mode".into()))?
        .as_str()
    {
        Some("dark") => true,
        Some("light") => false,
        _ => return Err(LayoutError::Invalid("mode".into())),
    };
    let source = root
        .get("source")
        .and_then(Value::as_str)
        .and_then(LayoutId::from_code)
        .unwrap_or(LayoutId::System);
    let (mut layout, _) = copy_of(source, dark);
    let section = |key: &str| {
        root.get(key)
            .ok_or_else(|| LayoutError::Missing(key.into()))?
            .as_object()
            .ok_or_else(|| LayoutError::Invalid(key.into()))
    };
    let palette = section("colors")?;
    for token in colors() {
        let path = format!("colors.{}", token.key);
        let text = palette
            .get(token.key)
            .ok_or_else(|| LayoutError::Missing(path.clone()))?
            .as_str()
            .ok_or_else(|| LayoutError::Invalid(path.clone()))?;
        let color = parse_hex(text).ok_or(LayoutError::Invalid(path))?;
        (token.set)(&mut layout, color);
    }
    for group in [Group::Space, Group::Type, Group::Size] {
        let map = section(group.key())?;
        for (_, key) in numbers().filter(|(g, _)| *g == group) {
            read_number(&mut layout, group, key, map.get(key), group.key())?;
        }
    }
    for group in [Group::Radius, Group::Density] {
        read_number(&mut layout, group, group.key(), root.get(group.key()), "")?;
    }
    if let Some(pair) = unreadable(&layout) {
        return Err(LayoutError::Contrast(pair));
    }
    let id = if dark {
        LayoutId::Dark
    } else {
        LayoutId::Light
    };
    if layout.id == LayoutId::System {
        layout.id = id;
    }
    Ok(Loaded { name, dark, layout })
}

fn read_number(
    layout: &mut Layout,
    group: Group,
    key: &str,
    found: Option<&Value>,
    parent: &str,
) -> Result<(), LayoutError> {
    let path = if parent.is_empty() {
        key.to_owned()
    } else {
        format!("{parent}.{key}")
    };
    let found = found.ok_or_else(|| LayoutError::Missing(path.clone()))?;
    let value = found
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| LayoutError::Invalid(path.clone()))? as f32;
    let (min, max) = range(group, key).ok_or_else(|| LayoutError::Invalid(path.clone()))?;
    if !(min..=max).contains(&value) {
        return Err(LayoutError::OutOfRange {
            token: path,
            value,
            min,
            max,
        });
    }
    // The value is in range, so setting it clamps nothing.
    set_number(layout, group, key, value);
    // `set_number` rounds to a hundredth. A file that needs more digits keeps them.
    match group {
        Group::Space => layout.space.set(key, value),
        Group::Type => layout.text.set(key, value),
        Group::Size => layout.size.set(key, value),
        Group::Radius | Group::Density => false,
    };
    Ok(())
}

/// The list the app stores under `ui.layouts`.
#[must_use]
pub fn list_to_json(list: &[CustomLayout]) -> String {
    let items = list
        .iter()
        .map(|l| {
            let mut pairs = to_pairs(&l.name, l.dark, &l.layout);
            pairs.push(("id".to_owned(), Out::leaf(l.id.clone())));
            Out::Object(pairs)
        })
        .collect::<Vec<_>>();
    serde_json::to_string(&items).unwrap_or_else(|_| "[]".into())
}

/// The list stored text holds. An entry that fails a check is left out, so one damaged layout
/// costs only itself.
#[must_use]
pub fn list_from_json(text: &str) -> Vec<CustomLayout> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut out: Vec<CustomLayout> = Vec::new();
    for item in &items {
        let Some(id) = item
            .get("id")
            .and_then(Value::as_str)
            .filter(|i| valid_id(i))
        else {
            continue;
        };
        if out.iter().any(|l| l.id == id) {
            continue;
        }
        if let Ok(loaded) = from_value(item) {
            out.push(CustomLayout {
                id: id.to_owned(),
                name: loaded.name,
                dark: loaded.dark,
                layout: loaded.layout,
            });
        }
    }
    out
}

/// The file name stem of a layout: what a file name may hold of its name.
#[must_use]
pub fn file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = stem.trim().trim_start_matches('.').trim().to_owned();
    if stem.is_empty() {
        "layout".into()
    } else {
        stem
    }
}

// ---------------------------------------------------------------------------------------
// The editor's draft
// ---------------------------------------------------------------------------------------

/// What the editor changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub name: String,
    pub layout: Layout,
}

/// A draft with its undo and redo history.
#[derive(Clone, Debug)]
pub struct Editor {
    /// The uuid of the layout being edited.
    pub id: String,
    /// The layout is not in the list yet: Save adds it.
    pub is_new: bool,
    pub dark: bool,
    /// The draft as it was saved, or as it was copied.
    saved: Draft,
    pub draft: Draft,
    undo: Vec<Draft>,
    redo: Vec<Draft>,
    /// The key of the last edit, so a drag of one slider is one step.
    last: Option<String>,
    /// Bumped on every change, so a view knows to draw again.
    pub revision: u64,
    /// The color token the preset palette sets.
    pub selected: &'static str,
}

impl Editor {
    /// Whether the last edit was the one called `key`.
    #[must_use]
    pub fn last_edit_is(&self, key: &str) -> bool {
        self.last.as_deref() == Some(key)
    }

    #[must_use]
    pub fn new(id: String, is_new: bool, dark: bool, start: Draft) -> Editor {
        Editor {
            id,
            is_new,
            dark,
            saved: start.clone(),
            draft: start,
            undo: Vec::new(),
            redo: Vec::new(),
            last: None,
            revision: 0,
            selected: "accent",
        }
    }

    /// Changes the draft. `key` names what changed: the next change of the same key joins this
    /// step of the history.
    pub fn edit(&mut self, key: &str, change: impl FnOnce(&mut Draft)) -> bool {
        let before = self.draft.clone();
        change(&mut self.draft);
        if self.draft == before {
            return false;
        }
        if self.last.as_deref() != Some(key) {
            self.undo.push(before);
            self.last = Some(key.to_owned());
        }
        self.redo.clear();
        self.revision += 1;
        true
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.draft, previous));
        self.last = None;
        self.revision += 1;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.draft, next));
        self.last = None;
        self.revision += 1;
        true
    }

    /// The built-in layout the draft resets to.
    #[must_use]
    pub fn source(&self) -> LayoutId {
        self.draft.layout.id
    }

    /// Puts every token back to the built-in layout it was copied from. The name stays. One
    /// undo brings the edits back.
    pub fn reset(&mut self) -> bool {
        let (layout, _) = copy_of(self.source(), self.dark);
        self.edit("reset", |d| d.layout = layout)
    }

    /// The draft differs from what was saved.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.draft != self.saved
    }

    /// The draft is what is saved now.
    pub fn mark_saved(&mut self) {
        self.saved = self.draft.clone();
        self.is_new = false;
    }

    /// The saved state, which Cancel goes back to.
    #[must_use]
    pub fn saved(&self) -> &Draft {
        &self.saved
    }
}

/// The rail of a layout is one of the built-in ones until the user edits it. Kept so the
/// built-in tables stay used from one place.
#[must_use]
pub fn built_in_rail(id: LayoutId) -> Rail {
    Layout::of(id).rail
}

/// The default shape every custom layout starts from.
#[must_use]
pub fn default_roundness() -> f32 {
    SHAPE.roundness
}

#[cfg(test)]
mod tests {
    use super::*;
    use strum::IntoEnumIterator as _;

    fn sample() -> CustomLayout {
        let (layout, dark) = copy_of(LayoutId::Night, false);
        CustomLayout {
            id: new_id(),
            name: "Mine".into(),
            dark,
            layout,
        }
    }

    /// The file reads top down: the header, the colors in the order of the table, then the
    /// numbers. serde_json's own map sorts keys, so this holds only through `Out`.
    #[test]
    fn a_layout_file_keeps_its_keys_in_file_order() {
        let (layout, dark) = copy_of(LayoutId::Light, false);
        let text = to_json(&CustomLayout {
            id: new_id(),
            name: "x".into(),
            dark,
            layout,
        });
        let at = |key: &str| {
            text.find(&format!("\"{key}\":"))
                .unwrap_or_else(|| panic!("{key} is missing"))
        };
        let order = [
            "gacast_layout",
            "name",
            "mode",
            "source",
            "colors",
            "space",
            "radius",
        ];
        for pair in order.windows(2) {
            assert!(at(pair[0]) < at(pair[1]), "{} before {}", pair[0], pair[1]);
        }
        let colors: Vec<&str> = colors().map(|t| t.key).collect();
        assert!(colors.windows(2).all(|p| at(p[0]) < at(p[1])), "{colors:?}");
        assert!(at("page") < at("surface") && at("density") < at("type"));
    }

    #[test]
    fn every_built_in_copies_into_a_file_the_import_takes_back() {
        for id in LayoutId::iter() {
            let (layout, dark) = copy_of(id, false);
            let custom = CustomLayout {
                id: new_id(),
                name: "x".into(),
                dark,
                layout,
            };
            let loaded = from_json(&to_json(&custom)).unwrap_or_else(|e| panic!("{id:?}: {e:?}"));
            assert_eq!(loaded.layout.space, custom.layout.space, "{id:?}");
            assert_eq!(loaded.layout.text, custom.layout.text, "{id:?}");
            assert_eq!(loaded.layout.size, custom.layout.size, "{id:?}");
            assert_eq!(loaded.layout.rail, custom.layout.rail, "{id:?}");
            assert_eq!(
                loaded.layout.theme(false),
                custom.layout.theme(false),
                "{id:?}"
            );
        }
    }

    #[test]
    fn json_round_trips_and_names_every_token() {
        let custom = sample();
        let text = to_json(&custom);
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["gacast_layout"], 1);
        assert_eq!(value["name"], "Mine");
        assert_eq!(value["colors"].as_object().unwrap().len(), colors().count());
        assert_eq!(value["size"].as_object().unwrap().len(), Sizes::NAMES.len());
        assert!(value["radius"].is_number() && value["density"].is_number());
        let back = from_json(&text).unwrap();
        assert_eq!(back.name, "Mine");
        assert_eq!(back.layout.theme(false), custom.layout.theme(false));
        // The list the app stores keeps the id.
        let list = list_from_json(&list_to_json(std::slice::from_ref(&custom)));
        assert_eq!(list, vec![custom]);
    }

    fn edited(f: impl FnOnce(&mut Value)) -> String {
        let mut value: Value = serde_json::from_str(&to_json(&sample())).unwrap();
        f(&mut value);
        value.to_string()
    }

    #[test]
    fn a_file_with_a_problem_is_refused_with_the_reason() {
        assert_eq!(from_json("nope"), Err(LayoutError::NotJson));
        assert_eq!(from_json("[1]"), Err(LayoutError::NotLayout));
        assert_eq!(from_json("{}"), Err(LayoutError::NotLayout));
        assert_eq!(
            from_json(&edited(|v| v["gacast_layout"] = 2.into())),
            Err(LayoutError::Version(2))
        );
        assert_eq!(
            from_json(&edited(|v| {
                v["colors"].as_object_mut().unwrap().remove("text");
            })),
            Err(LayoutError::Missing("colors.text".into()))
        );
        assert_eq!(
            from_json(&edited(|v| v["colors"]["text"] = "red".into())),
            Err(LayoutError::Invalid("colors.text".into()))
        );
        assert!(matches!(
            from_json(&edited(|v| v["space"]["l"] = 400.into())),
            Err(LayoutError::OutOfRange { token, .. }) if token == "space.l"
        ));
        assert!(matches!(
            from_json(&edited(|v| v["radius"] = 99.into())),
            Err(LayoutError::OutOfRange { token, .. }) if token == "radius"
        ));
        // Text close to its ground.
        let near = from_json(&edited(|v| {
            let page = v["colors"]["page"].clone();
            v["colors"]["text"] = page;
        }));
        assert!(matches!(near, Err(LayoutError::Contrast(p)) if p.text == "text"));
        assert_eq!(
            from_json(&edited(|v| v["name"] = "   ".into())),
            Err(LayoutError::Invalid("name".into()))
        );
        assert_eq!(
            from_json(&edited(|v| v["mode"] = "blue".into())),
            Err(LayoutError::Invalid("mode".into()))
        );
    }

    #[test]
    fn a_damaged_entry_costs_only_itself() {
        let good = sample();
        let mut text: Value =
            serde_json::from_str(&list_to_json(std::slice::from_ref(&good))).unwrap();
        let mut bad = text[0].clone();
        bad["id"] = "other-id-1234".into();
        bad["colors"]["accent"] = "zzz".into();
        text.as_array_mut().unwrap().push(bad);
        assert_eq!(list_from_json(&text.to_string()), vec![good]);
        assert!(list_from_json("not json").is_empty());
    }

    #[test]
    fn names_are_cleaned_and_made_unique() {
        assert_eq!(clean_name("  Mine "), Some("Mine".into()));
        assert_eq!(clean_name(""), None);
        assert_eq!(clean_name(&"x".repeat(MAX_NAME + 1)), None);
        let taken = vec!["Mine".to_owned(), "mine (2)".to_owned()];
        assert_eq!(unique_name("Other", &taken), "Other");
        assert_eq!(unique_name("Mine", &taken), "Mine (3)");
        assert_eq!(file_stem("a/b:c"), "a_b_c");
        assert_eq!(file_stem(".."), "layout");
    }

    #[test]
    fn ids_are_unique_and_parse() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        assert_eq!(custom_id(&format!("custom:{a}")), Some(a.as_str()));
        assert_eq!(custom_id("custom:"), None);
        assert_eq!(custom_id("custom:zz zz"), None);
        assert_eq!(custom_id("dark"), None);
    }

    #[test]
    fn hex_parses_and_prints() {
        assert_eq!(parse_hex("#1B3BCB"), Some(Color::rgb(0x1B, 0x3B, 0xCB)));
        assert_eq!(parse_hex("fff"), Some(Color::rgb(255, 255, 255)));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#gggggg"), None);
        assert_eq!(hex(Color::rgb(1, 2, 255)), "#0102ff");
    }

    #[test]
    fn numbers_clamp_to_their_range() {
        let mut layout = Layout::of(LayoutId::Light);
        assert!(set_number(&mut layout, Group::Space, "l", 1000.0));
        assert_eq!(layout.space.l, 32.0);
        assert!(set_number(&mut layout, Group::Type, "body", 1.0));
        assert_eq!(layout.text.body, 10.5);
        assert!(!set_number(&mut layout, Group::Space, "none", 3.0));
        assert!(!set_number(&mut layout, Group::Size, "nope", 3.0));
    }

    fn draft() -> Draft {
        Draft {
            name: "Mine".into(),
            layout: sample().layout,
        }
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let mut e = Editor::new("a".into(), true, false, draft());
        let start = e.draft.clone();
        assert!(!e.can_undo() && !e.undo() && !e.redo());
        e.edit("name", |d| d.name = "One".into());
        e.edit("name", |d| d.name = "Two".into());
        e.edit("accent", |d| {
            (color_token("accent").unwrap().set)(&mut d.layout, Color::rgb(1, 2, 3))
        });
        assert!(e.dirty());
        // The two name edits are one step.
        assert!(e.undo());
        assert_eq!(e.draft.name, "Two");
        assert!(e.undo());
        assert_eq!(e.draft, start);
        assert!(!e.dirty() && !e.can_undo());
        assert!(e.redo() && e.redo() && !e.redo());
        assert_eq!(
            color_token("accent").map(|t| (t.get)(&e.draft.layout)),
            Some(Color::rgb(1, 2, 3))
        );
        // A new edit drops what could be redone.
        e.undo();
        e.edit("name", |d| d.name = "Three".into());
        assert!(!e.can_redo());
        // An edit that changes nothing is no step.
        let steps = e.undo.len();
        assert!(!e.edit("name", |_| {}));
        assert_eq!(e.undo.len(), steps);
    }

    #[test]
    fn reset_goes_back_to_the_source_and_can_be_undone() {
        let mut e = Editor::new("a".into(), true, false, draft());
        let source = e.draft.layout.id;
        assert_eq!(source, LayoutId::Night);
        e.edit("l", |d| {
            set_number(&mut d.layout, Group::Space, "l", 20.0);
        });
        assert!(e.reset());
        assert_eq!(e.draft.layout.space, Spaces::BASE);
        assert!(e.undo());
        assert_eq!(e.draft.layout.space.l, 20.0);
    }

    #[test]
    fn unreadable_text_is_found() {
        let mut layout = Layout::of(LayoutId::Light);
        assert!(unreadable(&layout).is_none());
        let page = (color_token("page").unwrap().get)(&layout);
        (color_token("text").unwrap().set)(&mut layout, page);
        let pair = unreadable(&layout).unwrap();
        assert_eq!(pair.text, "text");
        assert!(pair.ratio < HARD_FLOOR);
        assert!(worst_of(&layout, "text_muted").is_some());
    }
}
