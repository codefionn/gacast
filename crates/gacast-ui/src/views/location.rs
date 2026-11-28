//! Locations: the card of an `m.location` message (what the sender called the place, its
//! coordinates and a link to OpenStreetMap) and the Send location dialog, which takes a
//! latitude and a longitude or a pasted `geo:` URI. No map tiles, no live location.

use gacast_core::{Command, Coordinates, Location, LocationState, TimelineItem};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, Panel, Row, Spacer, Text, TextInput,
    Theme, View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, button, error_dynamic, muted_wrapped, named_caption};
use crate::theme::{GROW, SHRINK, dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the tests look for.
pub mod names {
    pub const OPEN: &str = "Open in OpenStreetMap";
    pub const SHARE: &str = "Share location";
    pub const TITLE: &str = "Share location";
    pub const LATITUDE: &str = "Latitude";
    pub const LONGITUDE: &str = "Longitude";
    pub const GEO_URI: &str = "Coordinates or map link";
    pub const DESCRIPTION: &str = "Description (optional)";
    pub const SEND: &str = "Send location";
}

/// What the user typed into the Send location dialog. Kept in the UI until it is sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LocationForm {
    pub latitude: String,
    pub longitude: String,
    pub geo_uri: String,
    pub description: String,
}

/// The Send location dialog that shows. Why the last try was refused is not part of it: that
/// line follows `dialog_local`, so a typed character does not rebuild the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocationKey {
    pub state: LocationState,
}

/// Which field of the dialog the user typed into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationField {
    Latitude,
    Longitude,
    GeoUri,
    Description,
}

impl Ui {
    /// Opens the Send location dialog for the open room, with empty fields.
    pub fn open_location(&self) {
        let Some(room) = self.with_state(|s| s.timeline.as_ref().map(|(r, _)| r.clone())) else {
            return;
        };
        *self.inner.location_form.borrow_mut() = LocationForm::default();
        self.inner.sig.dialog_local.set(None);
        self.dispatch(Command::OpenLocation { room });
    }

    /// Closes the Send location dialog. A location already on its way still goes.
    pub fn close_location(&self) {
        self.dispatch(Command::CloseLocation);
    }

    /// What the field `field` of the dialog holds.
    #[must_use]
    pub fn location_field(&self, field: LocationField) -> String {
        let form = self.inner.location_form.borrow();
        match field {
            LocationField::Latitude => form.latitude.clone(),
            LocationField::Longitude => form.longitude.clone(),
            LocationField::GeoUri => form.geo_uri.clone(),
            LocationField::Description => form.description.clone(),
        }
    }

    /// Keeps what the user typed into `field`. A refusal of the last try goes away: it was
    /// about what the fields held then.
    pub fn set_location_field(&self, field: LocationField, text: &str) {
        {
            let mut form = self.inner.location_form.borrow_mut();
            let slot = match field {
                LocationField::Latitude => &mut form.latitude,
                LocationField::Longitude => &mut form.longitude,
                LocationField::GeoUri => &mut form.geo_uri,
                LocationField::Description => &mut form.description,
            };
            text.clone_into(slot);
        }
        let local = self.inner.sig.dialog_local;
        if local.peek(Option::is_some) {
            local.set(None);
        }
        if field == LocationField::GeoUri {
            let typed = self.inner.sig.location_typed;
            typed.set(typed.peek(|n| n.wrapping_add(1)));
        }
    }

    /// Checks the dialog and sends the place. A pasted `geo:` URI wins over the coordinate
    /// fields. A refused place shows why in the dialog and nothing goes.
    pub fn send_location(&self) {
        let Some(dialog) = self.with_state(|s| s.location.clone()) else {
            return;
        };
        let (checked, description) = {
            let form = self.inner.location_form.borrow();
            let pasted = form.geo_uri.trim();
            let checked = if pasted.is_empty() {
                Coordinates::from_fields(&form.latitude, &form.longitude).map(|c| c.geo_uri())
            } else {
                read_paste(pasted).map(|(uri, _)| uri)
            };
            (checked, form.description.trim().to_owned())
        };
        match checked {
            Err(why) => self.inner.sig.dialog_local.set(Some(why.message())),
            Ok(geo_uri) => {
                self.inner.sig.dialog_local.set(None);
                self.dispatch(Command::SendLocation {
                    room: dialog.room,
                    description,
                    geo_uri,
                });
            }
        }
    }

    /// The Send location dialog that shows.
    pub(crate) fn location_key(&self) -> Option<LocationKey> {
        let dialog = self.with_state(|s| s.location.clone())?;
        Some(LocationKey {
            state: dialog.state,
        })
    }
}

/// A location in one line of plain words: its description, else its coordinates.
pub(crate) fn words(ui: &Ui, location: &Location) -> String {
    let name = match (location.description(), location.coordinates()) {
        (Some(d), _) => d.to_owned(),
        (None, Some(c)) => c.display(),
        (None, None) => location.geo_uri.clone(),
    };
    ui.f("location.summary", &[("name", &name)])
}

/// The card of a location in a message: a pin, the description, the coordinates and the
/// link that opens OpenStreetMap in the browser.
pub(super) fn body(ui: &Ui, t: &Theme, _item: &TimelineItem, location: &Location) -> AnyView {
    let muted = t.text_muted;
    let coordinates = location.coordinates();
    let mut column = Column::new().gap(space::xs()).align(Align::Start);
    column = column.child(
        Text::new(
            location
                .description()
                .map_or_else(|| ui.t("location.untitled"), str::to_owned),
        )
        // The place's name heads the card, so it reads as a place and not as a form.
        .size(text::body())
        .bold()
        .wrap(WrapMode::Word),
    );
    let place = coordinates.map_or_else(|| location.geo_uri.clone(), |c| c.display());
    let numbers = Text::new(ui.f("location.coordinates", &[("place", &place)]))
        .size(text::caption())
        .wrap(WrapMode::Anywhere)
        .reactive_attr(Attribute::Color, move || muted);
    match coordinates {
        // A copy button after readable coordinates, so they reach a map app or a message
        // elsewhere without retyping them.
        Some(c) => {
            let slot = super::login::copy_slot();
            let (copy_ui, copied, mine) = (ui.clone(), c.display(), slot.clone());
            column = column
                .child(
                    Row::new()
                        .gap(space::xs())
                        .align(Align::Center)
                        .child(
                            Flex::new()
                                .shrink(SHRINK)
                                .min_width(space::none())
                                .child(numbers),
                        )
                        // The glyph at the size of the message's own action icons: at the
                        // caption's size it was a speck beside the numbers.
                        .child(super::message::glyph_button(
                            size::MESSAGE_ACTION,
                            size::glyph_nav(),
                            ui.t("location.copy"),
                            MdIcon::outlined("content_copy", outlined::ICON_CONTENT_COPY),
                            t.text,
                            move || {
                                mine.set(0);
                                copy_ui.copy_text(&copied);
                            },
                        )),
                )
                .child(super::login::copy_note(ui, t, &slot, 0));
        }
        None => column = column.child(numbers),
    }
    match coordinates {
        Some(c) => {
            let (open_ui, link) = (ui.clone(), c.osm_link());
            column = column.child(
                button(ui.t("location.open"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || (open_ui.inner.opener.borrow())(&link)),
            );
        }
        None => column = column.child(muted_wrapped(t, ui.t("location.unreadable"))),
    }
    boxed(
        Row::new().child(
            Flex::new().shrink(SHRINK).min_width(space::none()).child(
                Panel::new()
                    .padding(space::s())
                    .width(size::FILE_CARD)
                    .radius(size::ROW_RADIUS)
                    .outline(t.separator)
                    .surface(t.surface_muted)
                    .child(
                        Row::new()
                            .gap(space::s())
                            .align(Align::Start)
                            .child(
                                MdIcon::outlined("location_on", outlined::ICON_LOCATION_ON)
                                    .size(size::glyph())
                                    .color(t.text),
                            )
                            .child(
                                Flex::new()
                                    .grow(GROW)
                                    .shrink(SHRINK)
                                    .basis(space::none())
                                    .min_width(space::none())
                                    .child(column),
                            ),
                    ),
            ),
        ),
    )
}

/// What the paste field holds: the `geo:` URI to send and the place it names. A plain pair
/// ("52.5163, 13.3777") or a map link gives its pair, checked as typed ones.
fn read_paste(pasted: &str) -> Result<(String, Coordinates), gacast_core::LocationError> {
    if let Some((lat, lon)) = pasted_pair(pasted) {
        Coordinates::from_fields(&lat, &lon).map(|c| (c.geo_uri(), c))
    } else {
        Coordinates::parse_geo(pasted).map(|c| (pasted.to_owned(), c))
    }
}

/// The field a refusal of Send names: the one whose value is wrong. Sending with nothing
/// at all names the paste field, the one most people use.
fn refused_field(id: &str) -> Option<LocationField> {
    match id {
        "err.location.empty" => Some(LocationField::GeoUri),
        "err.location.latitude" | "err.location.latitude_range" => Some(LocationField::Latitude),
        "err.location.longitude" | "err.location.longitude_range" => Some(LocationField::Longitude),
        "err.location.geo_uri" | "err.location.altitude" | "err.location.crs" => {
            Some(LocationField::GeoUri)
        }
        _ => None,
    }
}

/// A field of the dialog under the caption that names it. The caption is also its
/// accessible name. Enter sends, as the button does. A refused value gets the error outline
/// and the reason right under the field.
fn field(ui: &Ui, t: &Theme, field: LocationField, name: String) -> AnyView {
    let (input_ui, submit_ui, said_ui, paste_ui) = (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let local = ui.inner.sig.dialog_local;
    // A paste that reads as a place wins over the two number fields: they turn off, so the
    // dialog shows one answer to what will be sent.
    let typed = ui.inner.sig.location_typed;
    // The number this field stands for in what the paste reads as: shown in its place, so
    // the user checks the two numbers that will go, not one line under the paste field.
    let from_paste = move || -> Option<String> {
        typed.get();
        if !matches!(field, LocationField::Latitude | LocationField::Longitude) {
            return None;
        }
        let form = paste_ui.inner.location_form.borrow();
        let text = form.geo_uri.trim();
        if text.is_empty() {
            return None;
        }
        read_paste(text).ok().map(|(_, c)| {
            if field == LocationField::Latitude {
                c.latitude.to_string()
            } else {
                c.longitude.to_string()
            }
        })
    };
    let pasted = {
        let from_paste = from_paste.clone();
        move || from_paste().is_some()
    };
    let refused = move || {
        local
            .get()
            .is_some_and(|m| refused_field(m.id()) == Some(field))
    };
    // Latitude and longitude share a line, each half of it.
    let pair = matches!(field, LocationField::Latitude | LocationField::Longitude);
    let wide = if pair {
        crate::theme::location_half()
    } else {
        dialog_body()
    };
    // The empty paste field says what a paste does to the numbers under it, so the two ways
    // to one answer do not read as two answers that compete.
    let text_input = TextInput::new(ui.location_field(field));
    let text_input = if field == LocationField::GeoUri {
        text_input.hint(ui.t("location.geo_uri_hint"))
    } else {
        text_input
    };
    // The example in the empty paste field is a step lighter than the muted ink, so beside
    // the typed numbers it does not read as a value.
    let hint_theme = crate::theme::field_hint(t);
    let text_input = text_input
        .text_size(text::body())
        .height(size::field())
        .width(wide)
        .on_input(move |typed| input_ui.set_location_field(field, typed))
        .on_submit(move || submit_ui.send_location())
        .reactive_attr(Attribute::Invalid, refused)
        .reactive_attr(Attribute::Disabled, pasted);
    let input = if pair {
        // While the paste wins, the number it read lies over the field, which is off.
        // The field keeps its name; the caption names the pair.
        super::common::captioned(
            name.clone(),
            schnellui::widgets::Stack::new()
                .size(wide, size::field())
                .child(super::common::with_label(text_input, name))
                .child(read_field(t, wide, from_paste)),
        )
    } else if field == LocationField::GeoUri {
        named_caption(
            name,
            schnellui::widgets::ThemeProvider::new(hint_theme, text_input),
        )
    } else {
        named_caption(name, text_input)
    };
    // Under the paste field, the place it reads, so the user sees the paste was understood
    // before sending.
    let read = (field == LocationField::GeoUri).then(|| {
        let (typed, read_ui) = (ui.inner.sig.location_typed, ui.clone());
        let place = move || {
            typed.get();
            let form = read_ui.inner.location_form.borrow();
            let pasted = form.geo_uri.trim();
            if pasted.is_empty() {
                return String::new();
            }
            read_paste(pasted).map_or_else(
                |_| String::new(),
                |(_, c)| read_ui.f("location.reads_as", &[("place", &c.display())]),
            )
        };
        let shown = place.clone();
        // Wrapped to the field's width: the line is longer than the dialog in some languages.
        super::create::collapsing(
            super::common::muted_dynamic_wrapped(t, schnellui::widgets::TextAlign::Start, place),
            move || refused() || shown().is_empty(),
        )
    });
    let column = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .width(wide)
        .child(input);
    let column = match read {
        Some(line) => column.child(line),
        None => column,
    };
    // The reason for a refused latitude or longitude stands under the pair, across both
    // halves (`pair_error`): in a half's width it wrapped after a few words.
    if pair {
        return boxed(column);
    }
    boxed(column.child(super::create::collapsing(
        error_dynamic(t, move || {
            let said = local.get();
            match said.as_ref() {
                Some(m) if refused_field(m.id()) == Some(field) => said_ui.said(Some(m)),
                _ => String::new(),
            }
        }),
        move || !refused(),
    )))
}

/// Why the latitude or the longitude was refused, under the two fields and as wide as both.
/// No refusal, no line and no gap: a kept empty line read as a hole between the pair and the
/// description. The gap over the line lies inside it, so it goes with the line.
fn pair_error(ui: &Ui, t: &Theme) -> AnyView {
    let (local, said_ui) = (ui.inner.sig.dialog_local, ui.clone());
    let refused = move || {
        local.get().is_some_and(|m| {
            matches!(
                refused_field(m.id()),
                Some(LocationField::Latitude | LocationField::Longitude)
            )
        })
    };
    let shown = refused;
    super::create::collapsing(
        boxed(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                top: space::xs(),
                ..schnellui::layout::EdgeInsets::default()
            })
            .child(error_dynamic(t, move || {
                if refused() {
                    said_ui.said(local.get().as_ref())
                } else {
                    String::new()
                }
            })),
        ),
        move || !shown(),
    )
}

/// The number a pasted place gives a latitude or longitude field, where the field stands
/// while the paste wins: as wide and as tall as the field, on the ground of a field that is
/// off, with the number in the text color, so it reads as a value that cannot be typed into.
/// Without a paste it takes no room and draws nothing.
fn read_field(
    t: &Theme,
    width: f32,
    value: impl Fn() -> Option<String> + Clone + 'static,
) -> AnyView {
    let (words, wide, tall, locked) = (value.clone(), value.clone(), value.clone(), value);
    let (ink, muted) = (t.text, t.text_muted);
    // A stack stretches what lies in it; the column lets the panel keep its own size, which
    // is nothing without a paste.
    boxed(
        Column::new().align(Align::Start).child(
            Panel::new()
                .padding(space::none())
                .no_outline()
                .radius(size::ROW_RADIUS)
                .surface(t.surface_muted)
                .child(
                    Row::new()
                        .fill()
                        .height(size::field())
                        .align(Align::Center)
                        .child(
                            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                                left: space::s(),
                                ..schnellui::layout::EdgeInsets::default()
                            })
                            .child(
                                Text::dynamic(move || words().unwrap_or_default())
                                    .size(text::body())
                                    .reactive_attr(Attribute::Color, move || ink),
                            ),
                        )
                        .child(Spacer::new())
                        // A lock at the end: the number comes from the paste, and the filled
                        // ground alone looked as editable as the fields around it.
                        .child(
                            MdIcon::outlined("lock", outlined::ICON_LOCK)
                                .size(size::glyph_small())
                                .color(muted)
                                .reactive_attr(Attribute::Color, move || {
                                    if locked().is_some() {
                                        muted
                                    } else {
                                        crate::theme::CLEAR
                                    }
                                }),
                        )
                        .child(Column::new().width(space::s())),
                )
                .reactive_attr(Attribute::Width, move || {
                    if wide().is_some() {
                        width
                    } else {
                        space::none()
                    }
                })
                .reactive_attr(Attribute::Height, move || {
                    if tall().is_some() {
                        size::field()
                    } else {
                        space::none()
                    }
                }),
        ),
    )
}

/// The latitude and longitude in pasted text that is not a `geo:` URI: "52.5163, 13.3777",
/// or a map link that carries them (`#map=17/52.5163/13.3777`, `mlat=…&mlon=…`,
/// `@52.5163,13.3777,17z`, `q=52.5163,13.3777`). `None` when it holds no such pair.
fn pasted_pair(text: &str) -> Option<(String, String)> {
    // The keys of map links that hold a place: not words, parts of an address.
    const OSM_LAT: &str = "mlat=";
    const OSM_LON: &str = "mlon=";
    const OSM_MAP: &str = "map=";
    const MAP_QUERY: &str = "q=";
    if text.starts_with("geo:") {
        return None;
    }
    let number = |s: &str| {
        let s = s.trim();
        s.parse::<f64>().ok().map(|_| s.to_owned())
    };
    let pair = |a: &str, b: &str| Some((number(a)?, number(b)?));
    // A plain pair, split by a comma or by space.
    if let Some((a, b)) = text.split_once(',').or_else(|| text.split_once(' '))
        && let Some(found) = pair(a, b)
    {
        return Some(found);
    }
    // OpenStreetMap: mlat and mlon, or the map fragment of zoom, latitude and longitude.
    let value = |key: &str| {
        text.split(['?', '&', '#'])
            .find_map(|part| part.strip_prefix(key))
            .map(|v| v.split(['&', '#']).next().unwrap_or(v).to_owned())
    };
    if let (Some(lat), Some(lon)) = (value(OSM_LAT), value(OSM_LON))
        && let Some(found) = pair(&lat, &lon)
    {
        return Some(found);
    }
    if let Some(map) = value(OSM_MAP) {
        let mut parts = map.split('/').skip(1);
        if let (Some(a), Some(b)) = (parts.next(), parts.next())
            && let Some(found) = pair(a, b)
        {
            return Some(found);
        }
    }
    // Google Maps: the centre after "@", or the query.
    let after_at = text.split_once('@').map(|(_, rest)| rest.to_owned());
    for candidate in [after_at, value(MAP_QUERY)].into_iter().flatten() {
        let mut parts = candidate.split(',');
        if let (Some(a), Some(b)) = (parts.next(), parts.next())
            && let Some(found) = pair(a, b)
        {
            return Some(found);
        }
    }
    None
}

/// The Send location dialog: latitude and longitude, or a pasted `geo:` URI, and an optional
/// description. Send checks the ranges before anything goes.
pub(super) fn dialog(ui: &Ui, t: &Theme, key: &LocationKey) -> AnyView {
    let (close_ui, dismiss_ui, send_ui) = (ui.clone(), ui.clone(), ui.clone());
    // Pasting is what most people do: the paste field comes first, typing the two numbers
    // is the other way. It stays above the scroll, so the dialog opens with it focused: a
    // scroll area is a tab stop of its own and would take the first focus.
    let head = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        // No line of help above it: the field's name says what it takes, and the rule under
        // it names the other way. A third copy of the same words was only more to read.
        .child(field(
            ui,
            t,
            LocationField::GeoUri,
            ui.t("location.geo_uri"),
        ));
    // A rule with words between the paste and the number fields says they are two ways to
    // one answer: the paste fills the numbers, or the user types them.
    let muted = t.text_muted;
    let or_line = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .width(dialog_body())
        .child(
            schnellui::widgets::Flex::new()
                .grow(GROW)
                .basis(space::none())
                .child(schnellui::widgets::Divider::new()),
        )
        .child(
            Text::new(ui.t("location.or_manual"))
                .size(text::caption())
                .reactive_attr(Attribute::Color, move || muted),
        )
        .child(
            schnellui::widgets::Flex::new()
                .grow(GROW)
                .basis(space::none())
                .child(schnellui::widgets::Divider::new()),
        );
    let mut body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(or_line)
        // The two numbers side by side, as a pair is written: each is a few digits, and two
        // full-width fields made the form a field taller than it needs to be.
        .child(
            Column::new()
                .align(Align::Stretch)
                .width(dialog_body())
                .child(
                    Row::new()
                        .gap(space::s())
                        .align(Align::Start)
                        .width(dialog_body())
                        .child(field(
                            ui,
                            t,
                            LocationField::Latitude,
                            ui.t("location.latitude"),
                        ))
                        .child(field(
                            ui,
                            t,
                            LocationField::Longitude,
                            ui.t("location.longitude"),
                        )),
                )
                .child(pair_error(ui, t)),
        );
    // A refusal no field owns stands above the buttons. No refusal, no line: an empty one
    // reads as a hole between the fields and the buttons. It lies in the description's
    // column, so its gap is not left under the last field while it is away.
    let (local, said_ui) = (ui.inner.sig.dialog_local, ui.clone());
    let unowned = move || local.get().is_some_and(|m| refused_field(m.id()).is_none());
    body = body.child(
        Column::new()
            .align(Align::Stretch)
            .child(field(
                ui,
                t,
                LocationField::Description,
                ui.t("location.description"),
            ))
            .child(super::create::collapsing(
                error_dynamic(t, move || {
                    if unowned() {
                        said_ui.said(local.get().as_ref())
                    } else {
                        String::new()
                    }
                }),
                move || !unowned(),
            )),
    );
    let sending = key.state == LocationState::Sending;
    // How the send went stays beside the buttons, out of the scroll, so it is never under
    // the fold.
    let outcome = match &key.state {
        LocationState::Editing => None,
        LocationState::Sending => Some(super::common::loading_line(t, ui.t("location.sending"))),
        LocationState::Failed(why) => Some(super::common::error_with_cause(
            t,
            &ui.t("location.failed"),
            &ui.why(why),
        )),
    };
    // In a short window or with large text the fields scroll and the buttons stay in view.
    // The outcome takes up to two lines and its gap from what the fields may have, and so
    // does the head: three lines of help, the paste field with its name and the two lines
    // that say what it read.
    let head_tall = crate::theme::location_head_tall();
    let below = if outcome.is_some() {
        crate::theme::location_outcome_tall()
    } else {
        space::none()
    };
    let most = crate::theme::room_form_height(crate::theme::dialog_window(ui.inner.window.get().1))
        - below
        - head_tall;
    let mut body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(head)
        .child(schnellui::widgets::Flex::new().max_height(most).child(
            super::common::scroll_edges(
                t.surface,
                schnellui::widgets::Scroll::new().fit_width().child(body),
            ),
        ));
    if let Some(outcome) = outcome {
        body = body.child(outcome);
    }
    let body = body.child(
        Row::new()
            .gap(space::s())
            .width(dialog_body())
            .child(Spacer::new())
            .child(
                button(ui.t("dialog.cancel"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || close_ui.close_location()),
            )
            // Off while a refusal shows: a field is wrong, and a click would only say so
            // again. Typing in a field takes the refusal away and turns Send back on.
            .child(
                button(ui.t("location.send"))
                    .on_click(move || {
                        if !sending {
                            send_ui.send_location();
                        }
                    })
                    .reactive_attr(Attribute::Disabled, move || {
                        sending || local.get().is_some_and(|m| refused_field(m.id()).is_some())
                    }),
            ),
    );
    super::common::dialog_frame(ui, t, ui.t("location.title"), body, move || {
        dismiss_ui.close_location()
    })
}

#[cfg(test)]
mod pasted_tests {
    use super::pasted_pair;

    fn pair(text: &str) -> Option<(String, String)> {
        pasted_pair(text)
    }

    #[test]
    fn a_pasted_pair_or_map_link_gives_its_coordinates() {
        let want = Some(("52.5163".to_owned(), "13.3777".to_owned()));
        assert_eq!(pair("52.5163, 13.3777"), want);
        assert_eq!(pair("52.5163 13.3777"), want);
        assert_eq!(
            pair("https://www.openstreetmap.org/#map=17/52.5163/13.3777"),
            want
        );
        assert_eq!(
            pair("https://www.openstreetmap.org/?mlat=52.5163&mlon=13.3777#map=17/1/2"),
            want
        );
        assert_eq!(
            pair("https://www.google.com/maps/@52.5163,13.3777,17z"),
            want
        );
        assert_eq!(pair("https://maps.google.com/?q=52.5163,13.3777"), want);
        assert_eq!(pair("geo:52.5163,13.3777"), None);
        assert_eq!(pair("Brandenburger Tor"), None);
    }
}
