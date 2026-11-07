//! Locations: the card of an `m.location` message (what the sender called the place, its
//! coordinates and a link to OpenStreetMap) and the Send location dialog, which takes a
//! latitude and a longitude or a pasted `geo:` URI. No map tiles, no live location.

use gacast_core::{Command, Coordinates, Location, LocationState, TimelineItem};
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Dialog, Flex, Panel, Row, Spacer, Text,
    TextInput, Theme, View as _, WrapMode,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    body_wrapped, boxed, button, error_dynamic, error_line, muted_wrapped, named_caption, titled,
};
use crate::theme::{GROW, SHRINK, dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the tests look for.
pub mod names {
    pub const OPEN: &str = "Open in browser";
    pub const SHARE: &str = "Share location";
    pub const TITLE: &str = "Share location";
    pub const LATITUDE: &str = "Latitude";
    pub const LONGITUDE: &str = "Longitude";
    pub const GEO_URI: &str = "Paste coordinates, a map link or a geo: URI";
    pub const DESCRIPTION: &str = "Description";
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
        .size(text::body())
        .wrap(WrapMode::Word),
    );
    let place = coordinates.map_or_else(|| location.geo_uri.clone(), |c| c.display());
    column = column.child(
        Text::new(ui.f("location.coordinates", &[("place", &place)]))
            .size(text::caption())
            .wrap(WrapMode::Anywhere)
            .reactive_attr(Attribute::Color, move || muted),
    );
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
    let pasted = move || {
        typed.get();
        matches!(field, LocationField::Latitude | LocationField::Longitude) && {
            let form = paste_ui.inner.location_form.borrow();
            let text = form.geo_uri.trim();
            !text.is_empty() && read_paste(text).is_ok()
        }
    };
    let refused = move || {
        local
            .get()
            .is_some_and(|m| refused_field(m.id()) == Some(field))
    };
    let input = named_caption(
        name,
        TextInput::new(ui.location_field(field))
            .text_size(text::body())
            .height(size::field())
            .width(dialog_body())
            .on_input(move |typed| input_ui.set_location_field(field, typed))
            .on_submit(move || submit_ui.send_location())
            .reactive_attr(Attribute::Invalid, refused)
            .reactive_attr(Attribute::Disabled, pasted),
    );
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
        super::create::collapsing(super::common::muted_dynamic(t, place), move || {
            refused() || shown().is_empty()
        })
    });
    let column = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(input);
    let column = match read {
        Some(line) => column.child(line),
        None => column,
    };
    let whole = boxed(column.child(super::create::collapsing(
        error_dynamic(t, move || {
            let said = local.get();
            match said.as_ref() {
                Some(m) if refused_field(m.id()) == Some(field) => said_ui.said(Some(m)),
                _ => String::new(),
            }
        }),
        move || !refused(),
    )));
    whole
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
    if let Some((a, b)) = text.split_once(',').or_else(|| text.split_once(' ')) {
        if let Some(found) = pair(a, b) {
            return Some(found);
        }
    }
    // OpenStreetMap: mlat and mlon, or the map fragment of zoom, latitude and longitude.
    let value = |key: &str| {
        text.split(['?', '&', '#'])
            .find_map(|part| part.strip_prefix(key))
            .map(|v| v.split(['&', '#']).next().unwrap_or(v).to_owned())
    };
    if let (Some(lat), Some(lon)) = (value(OSM_LAT), value(OSM_LON)) {
        if let Some(found) = pair(&lat, &lon) {
            return Some(found);
        }
    }
    if let Some(map) = value(OSM_MAP) {
        let mut parts = map.split('/').skip(1);
        if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
            if let Some(found) = pair(a, b) {
                return Some(found);
            }
        }
    }
    // Google Maps: the centre after "@", or the query.
    let after_at = text.split_once('@').map(|(_, rest)| rest.to_owned());
    for candidate in [after_at, value(MAP_QUERY)].into_iter().flatten() {
        let mut parts = candidate.split(',');
        if let (Some(a), Some(b)) = (parts.next(), parts.next()) {
            if let Some(found) = pair(a, b) {
                return Some(found);
            }
        }
    }
    None
}

/// The Send location dialog: latitude and longitude, or a pasted `geo:` URI, and an optional
/// description. Send checks the ranges before anything goes.
pub(super) fn dialog(ui: &Ui, t: &Theme, key: &LocationKey) -> AnyView {
    let (close_ui, dismiss_ui, send_ui) = (ui.clone(), ui.clone(), ui.clone());
    let mut body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(body_wrapped(ui.t("location.about")))
        // Pasting is what most people do: the paste field comes first, typing the two
        // numbers is the other way.
        .child(field(
            ui,
            t,
            LocationField::GeoUri,
            ui.t("location.geo_uri"),
        ))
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
        ))
        .child(field(
            ui,
            t,
            LocationField::Description,
            ui.t("location.description"),
        ));
    // A refusal no field owns stands above the buttons. No refusal, no line: an empty one
    // reads as a hole between the fields and the buttons.
    let (local, said_ui) = (ui.inner.sig.dialog_local, ui.clone());
    let unowned = move || local.get().is_some_and(|m| refused_field(m.id()).is_none());
    body = body.child(super::create::collapsing(
        error_dynamic(t, move || {
            if unowned() {
                said_ui.said(local.get().as_ref())
            } else {
                String::new()
            }
        }),
        move || !unowned(),
    ));
    let sending = key.state == LocationState::Sending;
    match &key.state {
        LocationState::Editing => {}
        LocationState::Sending => {
            body = body.child(super::common::loading_line(t, ui.t("location.sending")))
        }
        LocationState::Failed(why) => {
            body = body
                .child(error_line(t, &ui.t("location.failed")))
                .child(muted_wrapped(t, ui.why(why)));
        }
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
            .child(button(ui.t("location.send")).on_click(move || {
                if !sending {
                    send_ui.send_location();
                }
            })),
    );
    boxed(
        Dialog::new(ui.t("location.title"))
            .undecorated()
            .backdrop(crate::theme::scrim(t))
            .modal()
            .non_fixed()
            .width(size::dialog())
            .padding(space::l())
            .child(titled(ui.t("location.title"), body))
            .on_dismiss(move || dismiss_ui.close_location()),
    )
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
