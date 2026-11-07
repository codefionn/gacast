//! Locations (`m.location`): parsing and writing `geo:` URIs, range checks, and the
//! OpenStreetMap link a location opens. No map tiles, no live location.

use crate::{Message, RoomId};

/// The zoom level of the OpenStreetMap link.
const OSM_ZOOM: u8 = 16;

/// A place on the globe, in degrees (WGS 84, as a `geo:` URI gives it), with the altitude in
/// metres when the URI has one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coordinates {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: Option<f64>,
}

/// Why a typed or pasted location is not one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationError {
    /// Neither coordinates nor a `geo:` URI were given.
    Empty,
    /// The text does not start with `geo:` or has no `latitude,longitude` after it.
    NotGeoUri,
    /// The latitude is not a number.
    Latitude,
    /// The longitude is not a number.
    Longitude,
    /// The latitude is outside -90 to 90.
    LatitudeRange,
    /// The longitude is outside -180 to 180.
    LongitudeRange,
    /// The altitude of a `geo:` URI is not a number.
    Altitude,
    /// The `geo:` URI names a coordinate reference system other than WGS 84.
    Crs,
}

impl LocationError {
    /// The sentence the dialog shows.
    #[must_use]
    pub fn message(self) -> Message {
        Message::new(match self {
            LocationError::Empty => "err.location.empty",
            LocationError::NotGeoUri => "err.location.geo_uri",
            LocationError::Latitude => "err.location.latitude",
            LocationError::Longitude => "err.location.longitude",
            LocationError::LatitudeRange => "err.location.latitude_range",
            LocationError::LongitudeRange => "err.location.longitude_range",
            LocationError::Altitude => "err.location.altitude",
            LocationError::Crs => "err.location.crs",
        })
    }
}

fn number(text: &str, bad: LocationError) -> Result<f64, LocationError> {
    let n: f64 = text.trim().parse().map_err(|_| bad)?;
    if n.is_finite() { Ok(n) } else { Err(bad) }
}

impl Coordinates {
    /// Checks the ranges: latitude -90 to 90, longitude -180 to 180.
    pub fn new(latitude: f64, longitude: f64) -> Result<Self, LocationError> {
        if !(-90.0..=90.0).contains(&latitude) {
            return Err(LocationError::LatitudeRange);
        }
        if !(-180.0..=180.0).contains(&longitude) {
            return Err(LocationError::LongitudeRange);
        }
        Ok(Coordinates {
            latitude,
            longitude,
            altitude: None,
        })
    }

    /// Reads the latitude and longitude fields of the dialog.
    pub fn from_fields(latitude: &str, longitude: &str) -> Result<Self, LocationError> {
        if latitude.trim().is_empty() && longitude.trim().is_empty() {
            return Err(LocationError::Empty);
        }
        let lat = number(latitude, LocationError::Latitude)?;
        let lon = number(longitude, LocationError::Longitude)?;
        Self::new(lat, lon)
    }

    /// Reads a `geo:` URI (RFC 5870): `geo:lat,lon[,alt][;params][?query]`. A `crs`
    /// parameter must name WGS 84, in any case; the other parameters are ignored.
    pub fn parse_geo(uri: &str) -> Result<Self, LocationError> {
        let uri = uri.trim();
        if uri.is_empty() {
            return Err(LocationError::Empty);
        }
        let rest = uri
            .get(..4)
            .filter(|scheme| scheme.eq_ignore_ascii_case("geo:"))
            .map(|_| &uri[4..])
            .ok_or(LocationError::NotGeoUri)?;
        let path = rest.split('?').next().unwrap_or_default();
        let mut params = path.split(';');
        let coords = params.next().unwrap_or_default();
        // Other systems put other numbers in the same places: their latitude is not ours.
        for param in params {
            let (name, value) = param.split_once('=').unwrap_or((param, ""));
            if name.trim().eq_ignore_ascii_case("crs")
                && !value.trim().eq_ignore_ascii_case("wgs84")
            {
                return Err(LocationError::Crs);
            }
        }
        let mut parts = coords.split(',');
        let (Some(lat), Some(lon)) = (parts.next(), parts.next()) else {
            return Err(LocationError::NotGeoUri);
        };
        let alt = parts.next();
        if parts.next().is_some() {
            return Err(LocationError::NotGeoUri);
        }
        let lat = number(lat, LocationError::Latitude)?;
        let lon = number(lon, LocationError::Longitude)?;
        let altitude = alt
            .map(|a| number(a, LocationError::Altitude))
            .transpose()?;
        Ok(Coordinates {
            altitude,
            ..Self::new(lat, lon)?
        })
    }

    /// The `geo:` URI to send, with the altitude when there is one.
    #[must_use]
    pub fn geo_uri(&self) -> String {
        match self.altitude {
            Some(alt) => format!("geo:{},{},{alt}", self.latitude, self.longitude),
            None => format!("geo:{},{}", self.latitude, self.longitude),
        }
    }

    /// The coordinates as the user reads them: `52.52, 13.405`.
    #[must_use]
    pub fn display(&self) -> String {
        format!("{}, {}", self.latitude, self.longitude)
    }

    /// The OpenStreetMap page that shows the place with a marker.
    #[must_use]
    pub fn osm_link(&self) -> String {
        let (lat, lon) = (self.latitude, self.longitude);
        format!("https://www.openstreetmap.org/?mlat={lat}&mlon={lon}#map={OSM_ZOOM}/{lat}/{lon}")
    }
}

/// A shared location as it came in (`m.location`): what the sender called it and its
/// `geo:` URI, read through the extensible `m.text` and `m.location` fields when present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub body: String,
    pub geo_uri: String,
}

impl Location {
    /// The coordinates, or `None` when the sender's URI is not one gacast can read.
    #[must_use]
    pub fn coordinates(&self) -> Option<Coordinates> {
        Coordinates::parse_geo(&self.geo_uri).ok()
    }

    /// What the sender called the place. `None` when the body only repeats the URI.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        let body = self.body.trim();
        (!body.is_empty() && body != self.geo_uri.trim() && !body.starts_with("geo:"))
            .then_some(body)
    }
}

/// Where the Send location dialog is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocationState {
    Editing,
    /// The location is on its way to the room.
    Sending,
    /// It could not be sent. The user can try again.
    Failed(Message),
}

/// The open Send location dialog of the open room. Kept in `AppState::location`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationDialog {
    pub room: RoomId,
    pub state: LocationState,
}
