//! Locations: `geo:` URIs, range checks, the OpenStreetMap link and the Send location dialog.

use crate::{
    Account, AccountId, Command, Coordinates, Core, Event, ListDiff, Location, LocationError,
    LocationState, Membership, Message, Protection, RoomId, RoomSummary,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn open_room() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    let summary = |id: &str| RoomSummary {
        id: rid(id),
        name: id.into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: true,
        membership: Membership::Joined,
        dm_peer: None,
        can_join_call: true,
        marked_unread: false,
        alias: None,
        can_notify_room: false,
        can_pin: false,
        can_redact: false,
        is_call: false,
        preview: None,
        avatar: None,
    };
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        summary("!r:x"),
        summary("!o:x"),
    ])));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c
}

fn send(geo: &str) -> Command {
    Command::SendLocation {
        room: rid("!r:x"),
        description: "Brandenburg Gate".into(),
        geo_uri: geo.into(),
    }
}

#[test]
fn geo_uris_parse_with_altitude_and_parameters() {
    let c = Coordinates::parse_geo("geo:52.5163,13.3777").unwrap();
    assert_eq!((c.latitude, c.longitude), (52.5163, 13.3777));
    assert_eq!(c.altitude, None);
    let c = Coordinates::parse_geo(" GEO:-33.8,151.2,30;u=35?z=1 ").unwrap();
    assert_eq!((c.latitude, c.longitude), (-33.8, 151.2));
    assert_eq!(c.altitude, Some(30.0));
    assert_eq!(c.geo_uri(), "geo:-33.8,151.2,30");
    assert_eq!(c.display(), "-33.8, 151.2");
    let c = Coordinates::parse_geo("geo:1,2,-12.5").unwrap();
    assert_eq!(c.altitude, Some(-12.5));
}

#[test]
fn a_crs_parameter_must_name_wgs84() {
    use LocationError as E;
    for uri in [
        "geo:52.5,13.4;crs=wgs84",
        "geo:52.5,13.4;CRS=WGS84;u=20",
        "geo:52.5,13.4;u=20;crs=Wgs84",
    ] {
        let c = Coordinates::parse_geo(uri).unwrap();
        assert_eq!((c.latitude, c.longitude), (52.5, 13.4), "{uri}");
    }
    assert_eq!(
        Coordinates::parse_geo("geo:52.5,13.4;crs=nad27"),
        Err(E::Crs)
    );
    assert_eq!(Coordinates::parse_geo("geo:1,2;crs="), Err(E::Crs));
    assert_eq!(E::Crs.message(), Message::new("err.location.crs"));
}

#[test]
fn an_altitude_must_be_a_number() {
    use LocationError as E;
    assert_eq!(Coordinates::parse_geo("geo:1,2,high"), Err(E::Altitude));
    assert_eq!(Coordinates::parse_geo("geo:1,2,inf"), Err(E::Altitude));
    assert_eq!(Coordinates::parse_geo("geo:1,2,"), Err(E::Altitude));
    assert_eq!(E::Altitude.message(), Message::new("err.location.altitude"));
}

#[test]
fn bad_input_names_what_is_wrong() {
    use LocationError as E;
    assert_eq!(Coordinates::parse_geo(""), Err(E::Empty));
    assert_eq!(Coordinates::parse_geo("52,13"), Err(E::NotGeoUri));
    assert_eq!(Coordinates::parse_geo("geo:52"), Err(E::NotGeoUri));
    assert_eq!(Coordinates::parse_geo("geo:1,2,3,4"), Err(E::NotGeoUri));
    assert_eq!(Coordinates::parse_geo("geo:x,13"), Err(E::Latitude));
    assert_eq!(Coordinates::parse_geo("geo:91,13"), Err(E::LatitudeRange));
    assert_eq!(
        Coordinates::parse_geo("geo:52,-180.5"),
        Err(E::LongitudeRange)
    );
    assert_eq!(Coordinates::parse_geo("geo:NaN,1"), Err(E::Latitude));
    assert_eq!(Coordinates::from_fields(" ", ""), Err(E::Empty));
    assert_eq!(Coordinates::from_fields("12", ""), Err(E::Longitude));
    assert_eq!(
        Coordinates::from_fields("-90", "180").unwrap().latitude,
        -90.0
    );
    assert_eq!(
        Coordinates::from_fields("-90.1", "0"),
        Err(E::LatitudeRange)
    );
    assert_eq!(
        E::LatitudeRange.message(),
        Message::new("err.location.latitude_range")
    );
}

#[test]
fn the_link_opens_openstreetmap_at_the_place() {
    let c = Coordinates::new(52.5163, 13.3777).unwrap();
    assert_eq!(
        c.osm_link(),
        "https://www.openstreetmap.org/?mlat=52.5163&mlon=13.3777#map=16/52.5163/13.3777"
    );
}

#[test]
fn a_body_that_repeats_the_uri_is_no_description() {
    let l = Location {
        body: "geo:1,2".into(),
        geo_uri: "geo:1,2".into(),
    };
    assert_eq!(l.description(), None);
    assert!(l.coordinates().is_some());
    let l = Location {
        body: "Home".into(),
        geo_uri: "geo:bad".into(),
    };
    assert_eq!(l.description(), Some("Home"));
    assert!(l.coordinates().is_none());
}

#[test]
fn a_location_goes_only_from_the_open_dialog_with_a_valid_uri() {
    let mut c = open_room();
    assert!(c.dispatch(send("geo:1,2")).is_none(), "no dialog");
    c.dispatch(Command::OpenLocation { room: rid("!o:x") });
    assert!(c.state().location.is_none(), "not the open room");
    assert!(
        c.dispatch(Command::OpenLocation { room: rid("!r:x") })
            .is_none()
    );
    assert_eq!(
        c.state().location.as_ref().unwrap().state,
        LocationState::Editing
    );
    assert!(c.dispatch(send("geo:100,2")).is_none());
    assert!(c.dispatch(send("geo:52.5,13.4")).is_some());
    assert_eq!(
        c.state().location.as_ref().unwrap().state,
        LocationState::Sending
    );
    assert!(c.dispatch(send("geo:52.5,13.4")).is_none(), "once");
    c.apply(Event::LocationSent {
        room: rid("!r:x"),
        result: Err(Message::new("err.external")),
    });
    assert_eq!(
        c.state().location.as_ref().unwrap().state,
        LocationState::Failed(Message::new("err.external"))
    );
    assert!(
        c.dispatch(send("geo:52.5,13.4")).is_some(),
        "again after a failure"
    );
    c.apply(Event::LocationSent {
        room: rid("!r:x"),
        result: Ok(()),
    });
    assert!(c.state().location.is_none());
}

#[test]
fn the_dialog_closes_with_the_room() {
    let mut c = open_room();
    c.dispatch(Command::OpenLocation { room: rid("!r:x") });
    c.dispatch(Command::SelectRoom(rid("!o:x")));
    assert!(c.state().location.is_none());
    c.dispatch(Command::OpenLocation { room: rid("!o:x") });
    c.dispatch(Command::CloseLocation);
    assert!(c.state().location.is_none());
}
