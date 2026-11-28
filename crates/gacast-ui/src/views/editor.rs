//! The Edit layout page: name, colors, spacing and sizes, type, and a live preview that draws
//! real views under the draft.

use schnellui::layout::EdgeInsets;
use schnellui::scene::{Color, WidgetId};
use schnellui::widgets::{
    Align, AnyView, Attribute, BuildCtx, ButtonAppearance, Column, Divider, Flex, Justify, Pad,
    Panel, Row, Slider, Spacer, Text, Theme, ThemeProvider, View, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    boxed, button, error_line, field, label_line, settings_card, status_line, titled,
};
use crate::layouts::{self, Group};
use crate::theme::{CLEAR, GROW, Layout, SHRINK, size, space, text};
use crate::ui::{AnyViewRef, Ui};

/// The accessible name of a group's slider or field: `<label>`.
fn token_label(ui: &Ui, group: Group, key: &str) -> String {
    ui.t(&format!("layout.{}.{key}", group.key()))
}

/// The page: the controls and the preview. The breadcrumb above it has the title and the
/// way back.
pub(super) fn page(ui: &Ui, t: &Theme) -> AnyView {
    let key = layouts_key(ui);
    let narrow = key.1;
    let preview_key = ui.preview_key().unwrap_or_default();
    let reference = ui.inner.regions.layout_preview.begin(preview_key);
    let preview = AnyViewRef::new(reference, super::layout_preview(ui, narrow));
    let controls = controls(ui, t, narrow);
    let top = Column::new().gap(space::m()).align(Align::Stretch);
    if narrow {
        // The column hands its width down, so the preview is laid out inside it. It stands
        // in the middle of the page under the controls: at the left it left a blank strip
        // down the page's right side. Over them, its fake rooms and buttons were the first
        // Tab stops, before the editor's own controls.
        return boxed(
            top.child(controls).child(
                Row::new().justify(Justify::Center).child(
                    Column::new()
                        .width(crate::theme::preview_column())
                        .align(Align::Stretch)
                        .child(preview),
                ),
            ),
        );
    }
    boxed(
        top.child(
            Row::new()
                .gap(space::l())
                .align(Align::Start)
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(SHRINK)
                        .basis(space::none())
                        .min_width(space::none())
                        .child(controls),
                )
                .child(
                    // The column hands its width down, so the preview is laid out inside
                    // it and nothing runs past the card's edge.
                    Flex::new().shrink(space::none()).child(
                        Column::new()
                            .width(crate::theme::preview_column())
                            .align(Align::Stretch)
                            .child(preview),
                    ),
                ),
        ),
    )
}

fn layouts_key(ui: &Ui) -> (crate::ui::SettingsTab, bool, bool) {
    ui.settings_page_key()
}

fn controls(ui: &Ui, t: &Theme, narrow: bool) -> AnyView {
    boxed(
        Column::new()
            .gap(space::m())
            .align(Align::Stretch)
            .child(name_card(ui, t, narrow))
            .child(colors_card(ui, t))
            .child(numbers_card(ui, t))
            .child(type_card(ui, t)),
    )
}

/// A kept control: it keeps the keyboard when the page is rebuilt.
fn kept(ui: &Ui, key: &str, view: impl View + 'static) -> AnyView {
    boxed(AnyViewRef::new(ui.kept_ref(key), view))
}

/// The Layout card. `narrow`: the preview stands under all the cards, out of sight, and the
/// card says where it is instead of promising changes "in the preview" the user cannot see.
fn name_card(ui: &Ui, t: &Theme, narrow: bool) -> AnyView {
    let draft = ui.editor_draft().unwrap_or_else(|| crate::layouts::Draft {
        name: String::new(),
        layout: ui.layout(),
    });
    let source = ui.t(&format!("appearance.layout.{}", draft.layout.id.key()));
    let rev = ui.inner.sig.editor_rev;
    let (name_ui, undo_ui, redo_ui, reset_ui) = (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let (undo_state, redo_state) = (ui.clone(), ui.clone());
    let undo = button(ui.t("layout.undo"))
        .appearance(ButtonAppearance::Outline)
        .on_click(move || undo_ui.editor_undo())
        .reactive_attr(Attribute::Disabled, move || {
            rev.get();
            !undo_state.editor_can_undo()
        });
    let redo = button(ui.t("layout.redo"))
        .appearance(ButtonAppearance::Outline)
        .on_click(move || redo_ui.editor_redo())
        .reactive_attr(Attribute::Disabled, move || {
            rev.get();
            !redo_state.editor_can_redo()
        });
    let reset = button(ui.f("layout.reset", &[("source", &source)]))
        .appearance(ButtonAppearance::Outline)
        .on_click(move || reset_ui.editor_reset());
    let body = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(field(
            ui.t("layout.name"),
            size::NAME_WIDTH,
            &draft.name,
            move |v| name_ui.editor_set_name(v),
        ))
        .child(
            Row::new()
                .gap(space::s())
                .child(kept(ui, "editor/undo", undo))
                .child(kept(ui, "editor/redo", redo))
                .child(kept(ui, "editor/reset", reset)),
        );
    settings_card(
        t,
        ui.t("layout.editor.name"),
        ui.t(if narrow {
            "layout.editor.about_narrow"
        } else {
            "layout.editor.about"
        }),
        body,
    )
}

/// Cancel and Save in a bar under the page. The page scrolls over it, so the two stay in
/// sight while the colors far down are edited. `inset` keeps the bar's right edge, rule and
/// buttons both, on the cards', which end before the scrollbar's strip.
pub(super) fn footer(ui: &Ui, inset: f32) -> AnyView {
    let rev = ui.inner.sig.editor_rev;
    let (cancel_ui, save_ui, save_state) = (ui.clone(), ui.clone(), ui.clone());
    let cancel = button(ui.t("layout.cancel"))
        .appearance(ButtonAppearance::Outline)
        .on_click(move || cancel_ui.editor_cancel());
    let save = button(ui.t("layout.save"))
        .on_click(move || save_ui.editor_save())
        .reactive_attr(Attribute::Disabled, move || {
            rev.get();
            !save_state.editor_can_save()
        });
    // The rule and the buttons end where the cards and the header's rule end, not at the
    // scrollbar's strip.
    boxed(
        schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
            right: inset,
            bottom: space::m(),
            ..schnellui::layout::EdgeInsets::default()
        })
        .child(
            Column::new()
                .gap(space::m())
                .align(Align::Stretch)
                .child(Divider::new())
                .child(
                    Row::new()
                        .gap(space::s())
                        .child(Spacer::new())
                        .child(cancel)
                        .child(save),
                ),
        ),
    )
}

fn colors_card(ui: &Ui, t: &Theme) -> AnyView {
    let layout = ui.preview_layout();
    let selected = ui.with_editor(|e| e.selected).unwrap_or_default();
    // The color the selected role has now: the preset of that color is the chosen one.
    let now = layouts::colors()
        .find(|token| token.key == selected)
        .map(|token| (token.get)(&layout));
    let mut presets = Row::new().gap(space::xs()).align(Align::Center).wrap();
    for (index, color) in layouts::PRESETS.iter().enumerate() {
        let (preset_ui, color) = (ui.clone(), *color);
        let name = ui.f(
            "layout.preset",
            &[
                ("color", &layouts::hex(color)),
                ("token", &ui.t(&format!("layout.color.{selected}"))),
            ],
        );
        // A solid button in the preset's color: the accent of a theme made for it.
        let swatch = Theme {
            accent: color,
            on_accent: color,
            ..*t
        };
        let preset = button(name.clone())
            .display(String::new())
            .tooltip(name)
            .on_click(move || preset_ui.editor_preset(selected, color, index))
            .width(size::PRESET)
            .height(size::PRESET);
        // A ring in the text color marks the preset the role has. The others keep the
        // ring's place, so the row does not move.
        let ring = if now == Some(color) { t.text } else { CLEAR };
        presets = presets.child(
            Panel::new()
                .padding(size::RING_WIDTH)
                .radius(size::ROW_RADIUS)
                .outline(ring)
                .surface(CLEAR)
                // A hairline round every swatch, as round the swatches of the color rows,
                // so a pale preset does not melt into the card.
                .child(
                    Panel::new()
                        .padding(size::HAIRLINE)
                        .radius(size::ROW_RADIUS)
                        .outline(t.outline)
                        .surface(CLEAR)
                        .child(ThemeProvider::new(
                            swatch,
                            kept(ui, &format!("editor/preset/{index}"), preset),
                        )),
                ),
        );
    }
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        // The row's label names the color the presets go to; it follows the selected row.
        .child(super::common::label_line(ui.f(
            "layout.presets",
            &[("token", &ui.t(&format!("layout.color.{selected}")))],
        )))
        .child(presets)
        .child(Divider::new());
    // One color to a row, in every width: swatch, name and hex field on one grid down the
    // card, with a role's contrast line right under its own row. Two columns side by side
    // did not fit the card beside the preview: the names went and the fields ran past it.
    let mut rows = Column::new().gap(space::xs()).align(Align::Stretch);
    for token in layouts::colors() {
        rows = rows.child(color_row(ui, t, &layout, token, selected));
    }
    column = column.child(rows);
    settings_card(
        t,
        ui.t("layout.editor.colors"),
        ui.t("layout.editor.colors_about"),
        column,
    )
}

/// One color's row: its swatch, name and hex field, and under them its contrast line if it is
/// a text color.
fn color_row(
    ui: &Ui,
    t: &Theme,
    layout: &Layout,
    token: &'static layouts::ColorToken,
    selected: &str,
) -> AnyView {
    let key = token.key;
    let color = (token.get)(layout);
    let label = ui.t(&format!("layout.color.{key}"));
    let (pick_ui, input_ui) = (ui.clone(), ui.clone());
    let chosen = key == selected;
    // The swatch is the button that picks the role: a solid button in the role's color, the
    // accent of a theme made for it. Its name is the role's.
    let swatch = Theme {
        accent: color,
        on_accent: color,
        ..*t
    };
    let pick = button(label.clone())
        .display(String::new())
        .tooltip(label.clone())
        .on_click(move || pick_ui.editor_select_color(key))
        .width(size::field())
        .height(size::field());
    let name = Text::new(label.clone())
        .size(text::body())
        .wrap(WrapMode::Word);
    let name = if chosen { name.bold() } else { name };
    let hex = crate::views::common::field_input(
        ui.f("layout.hex", &[("token", &label)]),
        size::HEX_WIDTH,
        &layouts::hex(color),
        move |v| {
            if let Some(color) = layouts::parse_full_hex(v) {
                input_ui.editor_type_color(key, color);
            }
        },
    );
    // The role the presets and the next click set has the selection's fill behind its line,
    // not behind the contrast line under it: the fill marks the role, and an empty contrast
    // line under it made a tall block of nothing.
    let ground = if chosen { t.selection } else { CLEAR };
    let line = Row::new()
        .gap(space::s())
        .align(Align::Center)
        // The rule around the swatch keeps a color like the card's own in sight.
        .child(
            Panel::new()
                .padding(size::HAIRLINE)
                .radius(size::ROW_RADIUS)
                .outline(t.outline)
                .child(ThemeProvider::new(
                    swatch,
                    kept(ui, &format!("editor/pick/{key}"), pick),
                )),
        )
        // The name has a column of its own width and the field follows it, so each field
        // stands by its own name and not by the swatch of the next column.
        .child(
            Flex::new()
                .shrink(SHRINK)
                .basis(size::COLOR_NAME)
                .min_width(space::none())
                .child(name),
        )
        .child(kept(ui, &format!("editor/hex/{key}"), hex))
        .child(Flex::new().grow(GROW).child(Column::new()));
    // The contrast line sits right under its row, with no gap: a gap and the band's air
    // made each color three lines tall.
    let mut column = Column::new().align(Align::Stretch).child(
        // Air of a little gap round the swatch and the field, so the band's edge does not
        // touch the swatch's rule. Every row has it, filled or not, so the rows keep one pitch.
        Panel::new()
            .padding(space::xs())
            .radius(size::ROW_RADIUS)
            .no_outline()
            .surface(ground)
            .child(line),
    );
    if layouts::TEXT_COLORS.contains(&key)
        && let Some(pair) = layouts::worst_of(layout, key)
    {
        let line = ui.f(
            "layout.contrast",
            &[
                ("ratio", &ui.decimal(pair.ratio)),
                // Where the color stands, in words ("selected rows"), not the name of the
                // ground's own color row, which read as jargon in a sentence.
                ("ground", &ui.t(&format!("layout.ground.{}", pair.ground))),
            ],
        );
        // Red is for a pair Save refuses. A pair that is only hard to read is a caution in
        // amber, mark and words, as every caution is: Save still takes it.
        let amber = crate::theme::caution(t);
        let note = if pair.ratio < layouts::HARD_FLOOR {
            error_line(t, &ui.f("layout.contrast_blocked", &[("line", &line)]))
        } else if pair.ratio < layouts::WARN_FLOOR {
            boxed(
                Row::new()
                    .gap(space::xs())
                    .align(Align::Start)
                    .child(
                        Pad::insets(EdgeInsets {
                            top: size::error_mark_drop(),
                            ..EdgeInsets::default()
                        })
                        .child(
                            MdIcon::outlined("warning", outlined::ICON_WARNING)
                                .size(size::glyph_small())
                                .color(amber),
                        ),
                    )
                    .child(
                        Flex::new()
                            .grow(GROW)
                            .shrink(SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(
                                Text::new(ui.f("layout.contrast_warn", &[("line", &line)]))
                                    .size(text::body())
                                    .wrap(WrapMode::Word)
                                    .reactive_attr(Attribute::Color, move || amber),
                            ),
                    ),
            )
        } else {
            status_line(t, &line)
        };
        // Under the role's name, past its swatch, so it reads as that row's line and not
        // as a heading of the row under it.
        column = column.child(
            Pad::insets(EdgeInsets {
                left: space::xs() + size::field() + size::HAIRLINE + size::HAIRLINE + space::s(),
                ..EdgeInsets::default()
            })
            .child(note),
        );
    }
    boxed(
        Panel::new()
            .padding(space::none())
            .radius(size::ROW_RADIUS)
            .no_outline()
            .surface(CLEAR)
            .child(column),
    )
}

/// One slider with its name and its value.
fn slider_row(ui: &Ui, group: Group, key: &'static str, label: String) -> AnyView {
    let layout = ui.preview_layout();
    let (min, max) = layouts::range(group, key).unwrap_or_default();
    let value = layouts::number(&layout, group, key).unwrap_or(min);
    let step = match group {
        Group::Radius | Group::Density => size::STEP_FINE,
        _ => size::STEP_PX,
    };
    let (change_ui, shown_ui) = (ui.clone(), ui.clone());
    let rev = ui.inner.sig.editor_rev;
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                Text::new(label.clone())
                    .size(text::body())
                    .min_width(size::TOKEN_LABEL),
            )
            .child(
                Flex::new().grow(GROW).child(kept(
                    ui,
                    &format!("editor/slider/{}.{key}", group.key()),
                    Slider::new(value, min, max)
                        .fill()
                        .step(step)
                        .name(label)
                        .on_change(move |v| change_ui.editor_set_number(group, key, v)),
                )),
            )
            .child(
                Text::dynamic(move || {
                    rev.get();
                    shown_ui
                        .with_editor(|e| layouts::number(&e.draft.layout, group, key))
                        .flatten()
                        .map(|v| shown_ui.number(v))
                        .unwrap_or_default()
                })
                .size(text::body())
                .min_width(size::TOKEN_VALUE),
            ),
    )
}

fn numbers_card(ui: &Ui, t: &Theme) -> AnyView {
    let mut column = Column::new().gap(space::s()).align(Align::Stretch);
    column = column.child(label_line(ui.t("layout.group.space")));
    for key in crate::theme::Spaces::NAMES.iter().filter(|k| **k != "none") {
        column = column.child(slider_row(
            ui,
            Group::Space,
            key,
            token_label(ui, Group::Space, key),
        ));
    }
    column = column
        .child(slider_row(
            ui,
            Group::Radius,
            "radius",
            ui.t("layout.radius"),
        ))
        .child(slider_row(
            ui,
            Group::Density,
            "density",
            ui.t("layout.density"),
        ))
        .child(Divider::new())
        .child(label_line(ui.t("layout.group.size")));
    for key in layouts::SIZE_SLIDERS {
        column = column.child(slider_row(
            ui,
            Group::Size,
            key,
            token_label(ui, Group::Size, key),
        ));
    }
    settings_card(
        t,
        ui.t("layout.editor.sizes"),
        ui.t("layout.editor.sizes_about"),
        column,
    )
}

/// One text size with its name and a number field. The field takes the decimal sign of the
/// language, and a value outside the range is clamped into it.
fn type_row(ui: &Ui, key: &'static str, label: String) -> AnyView {
    let layout = ui.preview_layout();
    let (min, max) = layouts::range(Group::Type, key).unwrap_or_default();
    let value = ui.number(layouts::number(&layout, Group::Type, key).unwrap_or(min));
    let edit = format!("{}.{key}", Group::Type.key());
    // The field the user types in stays. Any other change of the value (the scale, undo) builds
    // a new field, so it shows the new number.
    let typing = ui.with_editor(|e| e.last_edit_is(&edit)).unwrap_or(false);
    let id = if typing {
        format!("editor/number/{edit}")
    } else {
        format!("editor/number/{edit}@{value}")
    };
    let change_ui = ui.clone();
    let input =
        crate::views::common::field_input(label.clone(), size::HEX_WIDTH, &value, move |v| {
            if let Some(number) = layouts::parse_number(v) {
                change_ui.editor_set_number(Group::Type, key, number.clamp(min, max));
            }
        });
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                Text::new(label)
                    .size(text::body())
                    .min_width(size::TOKEN_LABEL),
            )
            .child(kept(ui, &id, input)),
    )
}

fn type_card(ui: &Ui, t: &Theme) -> AnyView {
    let layout = ui.preview_layout();
    let base = crate::theme::Texts::BASE.body;
    let scale = layout.text.body / base;
    let (min, max) = layouts::SCALE_RANGE;
    let scale_ui = ui.clone();
    let mut column = Column::new().gap(space::s()).align(Align::Stretch).child(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            .child(
                Text::new(ui.t("layout.scale"))
                    .size(text::body())
                    .min_width(size::TOKEN_LABEL),
            )
            .child(
                Flex::new().grow(GROW).child(kept(
                    ui,
                    "editor/slider/type.scale",
                    Slider::new(scale, min, max)
                        .fill()
                        .step(size::STEP_FINE)
                        .name(ui.t("layout.scale"))
                        .on_change(move |v| scale_ui.editor_set_type_scale(v)),
                )),
            ),
    );
    for key in crate::theme::Texts::NAMES {
        column = column.child(type_row(ui, key, token_label(ui, Group::Type, key)));
    }
    settings_card(
        t,
        ui.t("layout.editor.type"),
        ui.t("layout.editor.type_about"),
        column,
    )
}

// -------------------------------------------------------------------------------------------
// The preview
// -------------------------------------------------------------------------------------------

/// Builds `make` with `layout` installed for the views and `theme` for the widgets, then puts
/// the installed layout back. The views read both while they build.
pub(super) struct Scoped {
    pub(super) layout: Layout,
    pub(super) theme: Theme,
    pub(super) make: Box<dyn FnOnce() -> AnyView>,
}

impl View for Scoped {
    fn build(self: Box<Self>, ctx: &mut BuildCtx, parent: Option<WidgetId>) -> WidgetId {
        let Scoped {
            layout,
            theme,
            make,
        } = *self;
        let before = crate::theme::layout();
        crate::theme::install(layout);
        let provider = ThemeProvider::new(theme, Inner(Some(make)));
        let id = Box::new(provider).build(ctx, parent);
        crate::theme::install(before);
        id
    }
}

/// Calls `make` when it builds, so the views it makes read the layout the scope installed.
struct Inner(Option<Box<dyn FnOnce() -> AnyView>>);

impl View for Inner {
    fn build(self: Box<Self>, ctx: &mut BuildCtx, parent: Option<WidgetId>) -> WidgetId {
        match self.0 {
            Some(make) => make().build(ctx, parent),
            None => Box::new(Column::new()).build(ctx, parent),
        }
    }
}

/// The preview: a rail strip, a room list, a timeline with a composer and a dialog, all built
/// by the real views from fixture data, under the draft's layout.
pub(super) fn preview(ui: &Ui, _narrow: bool) -> AnyView {
    let layout = ui.preview_layout();
    let colors = layout.theme(false);
    let pui = ui.preview_ui();
    let (heading, about) = (ui.t("layout.preview.title"), ui.t("layout.preview.about"));
    let make = Box::new(move || preview_body(&pui, &colors, &layout));
    // A card of the page, as the Layout card beside it is, so the two columns start on one
    // line and their titles stand level: a heading over a bare frame started a step lower
    // than the cards beside it. The card is as wide as what it shows, not as its column: a
    // wider card left a blank strip down its right side.
    // Its padding is a step less than a settings card's, so the controls beside it keep the
    // width the row of presets needs; the title still stands as far down as theirs.
    boxed(super::common::themed(move |t| {
        boxed(
            Panel::new()
                .padding(space::m())
                .radius(size::CARD_RADIUS)
                .surface(t.surface)
                .child(
                    Column::new()
                        .gap(space::m())
                        .align(Align::Stretch)
                        .child(
                            Pad::insets(EdgeInsets {
                                top: space::l() - space::m(),
                                ..EdgeInsets::default()
                            })
                            .child(
                                Column::new()
                                    .gap(space::xs())
                                    .align(Align::Stretch)
                                    .child(
                                        Text::new(heading)
                                            .size(crate::theme::settings_card_title())
                                            .bold(),
                                    )
                                    .child(super::common::muted_wrapped(t, about)),
                            ),
                        )
                        .child(Scoped {
                            layout,
                            theme: colors,
                            make,
                        }),
                ),
        )
    }))
}

fn preview_body(pui: &Ui, t: &Theme, layout: &Layout) -> AnyView {
    let rooms = super::rooms::preview_rows(pui);
    let messages = super::timeline::preview_rows(pui);
    let rail = layout.rail;
    // The rail's entries as the window has them: Home, the chats in the accent as the open
    // list, and a space's letters, so the colors of the glyphs show against the strip.
    let disc = |fill: Color, face: AnyView| {
        // Round, as the rail's buttons are.
        Panel::new()
            .width(size::icon())
            .height(size::icon())
            .padding(space::none())
            .radius(size::ROUND)
            .no_outline()
            .surface(fill)
            .child(
                Row::new()
                    .size(size::icon(), size::icon())
                    .justify(Justify::Center)
                    .align(Align::Center)
                    .child(face),
            )
    };
    let glyph = |icon: MdIcon, ink: Color| boxed(icon.size(size::glyph()).color(ink));
    let letters = {
        let ink = rail.text;
        boxed(
            Text::new(pui.t("layout.preview.space"))
                .size(size::icon_text())
                .bold()
                .reactive_attr(Attribute::Color, move || ink),
        )
    };
    let discs = Column::new()
        .gap(space::s())
        .align(Align::Center)
        .child(disc(
            rail.disc,
            glyph(MdIcon::outlined("home", outlined::ICON_HOME), rail.text),
        ))
        // The selected entry in the fill and ink the window draws it with.
        .child({
            let (fill, ink) = crate::theme::strong_fill(rail.accent);
            disc(
                fill,
                glyph(
                    MdIcon::outlined("chat_bubble", outlined::ICON_CHAT_BUBBLE),
                    ink,
                ),
            )
        })
        .child(disc(rail.disc, letters));
    let dialog = Column::new()
        .gap(space::m())
        .align(Align::Stretch)
        .child(titled(
            pui.t("layout.preview.dialog_title"),
            Column::new()
                .gap(space::m())
                .align(Align::Stretch)
                .child(
                    Text::new(pui.t("layout.preview.dialog_body"))
                        .size(text::lead())
                        .wrap(WrapMode::Word),
                )
                .child(
                    Row::new()
                        .gap(space::s())
                        .child(Spacer::new())
                        .child(button(pui.t("layout.cancel")).appearance(ButtonAppearance::Outline))
                        .child(button(pui.t("layout.preview.confirm"))),
                ),
        ));
    boxed(
        Panel::new()
            .padding(space::s())
            .radius(size::CARD_RADIUS)
            .surface(t.page)
            .child(
                Column::new()
                    .gap(space::m())
                    .align(Align::Stretch)
                    // As wide as the rail and the room list, whose rows have the window's
                    // width, so the chat and the dialog under them share one right edge.
                    .width(crate::theme::preview_inner())
                    // The rail and the room list side by side, as in the window.
                    .child(
                        Row::new()
                            .gap(space::s())
                            .align(Align::Stretch)
                            .child(
                                Panel::new()
                                    .padding(space::s())
                                    .radius(size::ROW_RADIUS)
                                    .no_outline()
                                    .surface(rail.strip)
                                    .child(discs),
                            )
                            // The list is as wide as its rows, as the room list is in the
                            // window, so a selected row's fill reaches its right edge.
                            .child(
                                Panel::new()
                                    .padding(space::s())
                                    .radius(size::ROW_RADIUS)
                                    .surface(crate::theme::list_surface(t))
                                    .child(rooms),
                            ),
                    )
                    .child(
                        Panel::new()
                            .padding(space::m())
                            .radius(size::ROW_RADIUS)
                            .surface(t.surface)
                            .child(
                                Column::new()
                                    .gap(space::s())
                                    .align(Align::Stretch)
                                    .child(messages)
                                    .child(Divider::new())
                                    .child(super::composer(pui)),
                            ),
                    )
                    .child(
                        Panel::new()
                            .padding(space::l())
                            .radius(size::CARD_RADIUS)
                            .surface(t.surface)
                            .child(dialog),
                    ),
            ),
    )
}
