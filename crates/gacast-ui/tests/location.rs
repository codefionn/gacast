//! Stickers and locations in the timeline, and the Send location dialog of the composer.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{click, mentions, serial, settle, start, type_into};
use gacast_core::{Command, Event, ListDiff, MediaId};
use gacast_ui::names::location as names;
use gacast_ui::{LocationField, RecordingSink, Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn open_places() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::sticker_location_messages()),
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

fn media_asked(sink: &RecordingSink) -> Vec<MediaId> {
    sink.commands()
        .into_iter()
        .filter_map(|c| match c {
            Command::LoadMedia { media, .. } => Some(media),
            _ => None,
        })
        .collect()
}

#[test]
fn a_sticker_asks_for_its_pixels_like_a_picture() {
    let _guard = serial();
    let (_ui, _sim, sink) = open_places();
    assert_eq!(media_asked(&sink), vec![fixtures::sticker_media()]);
}

#[test]
fn open_in_browser_opens_openstreetmap_at_the_place() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_places();
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = opened.clone();
    ui.set_url_opener(move |url| seen.borrow_mut().push(url.to_owned()));
    click(&ui, &mut sim, Role::Button, names::OPEN);
    assert_eq!(
        *opened.borrow(),
        vec![
            "https://www.openstreetmap.org/?mlat=52.5163&mlon=13.3777#map=16/52.5163/13.3777"
                .to_owned()
        ]
    );
}

fn sent_locations(sink: &RecordingSink) -> Vec<(String, String)> {
    sink.commands()
        .into_iter()
        .filter_map(|c| match c {
            Command::SendLocation {
                description,
                geo_uri,
                ..
            } => Some((description, geo_uri)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_dialog_sends_typed_coordinates() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_places();
    click(&ui, &mut sim, Role::Button, names::SHARE);
    type_into(&ui, &mut sim, names::LATITUDE, "52.5163");
    type_into(&ui, &mut sim, names::LONGITUDE, "13.3777");
    type_into(&ui, &mut sim, names::DESCRIPTION, " Brandenburg Gate ");
    click(&ui, &mut sim, Role::Button, names::SEND);
    assert_eq!(
        sent_locations(&sink),
        vec![(
            "Brandenburg Gate".to_owned(),
            "geo:52.5163,13.3777".to_owned()
        )]
    );
    assert!(mentions(&sim, "Sending location…"));
}

#[test]
fn a_pasted_geo_uri_wins_over_the_fields() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_places();
    click(&ui, &mut sim, Role::Button, names::SHARE);
    type_into(&ui, &mut sim, names::LATITUDE, "1");
    type_into(&ui, &mut sim, names::GEO_URI, "geo:48.8584,2.2945;u=10");
    click(&ui, &mut sim, Role::Button, names::SEND);
    assert_eq!(
        sent_locations(&sink),
        vec![(String::new(), "geo:48.8584,2.2945;u=10".to_owned())]
    );
}

#[test]
fn out_of_range_or_bad_input_sends_nothing_and_says_why() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_places();
    click(&ui, &mut sim, Role::Button, names::SHARE);
    type_into(&ui, &mut sim, names::LATITUDE, "45");
    type_into(&ui, &mut sim, names::LONGITUDE, "190");
    click(&ui, &mut sim, Role::Button, names::SEND);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "The longitude must be between -180 and 180"));
    type_into(&ui, &mut sim, names::GEO_URI, "Brandenburger Tor");
    click(&ui, &mut sim, Role::Button, names::SEND);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Not coordinates or a map link"));
    assert!(sent_locations(&sink).is_empty());
}

#[test]
fn a_changed_field_takes_back_the_refusal() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_places();
    click(&ui, &mut sim, Role::Button, names::SHARE);
    type_into(&ui, &mut sim, names::LATITUDE, "95");
    type_into(&ui, &mut sim, names::LONGITUDE, "10");
    click(&ui, &mut sim, Role::Button, names::SEND);
    let refusal = "The latitude must be between -90 and 90";
    assert!(mentions(&sim, refusal));
    type_into(&ui, &mut sim, names::LATITUDE, "45");
    assert!(!mentions(&sim, refusal), "the line was about the old value");
    // What was typed stays: the dialog was not built again under the user's hands.
    assert_eq!(ui.location_field(LocationField::Latitude), "45");
    click(&ui, &mut sim, Role::Button, names::SEND);
    assert_eq!(
        sent_locations(&sink),
        vec![(String::new(), "geo:45,10".to_owned())]
    );
}

#[test]
fn the_fields_are_named_by_captions() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_places();
    click(&ui, &mut sim, Role::Button, names::SHARE);
    for name in [
        names::LATITUDE,
        names::LONGITUDE,
        names::GEO_URI,
        names::DESCRIPTION,
    ] {
        sim.find(Role::TextInput, Some(name))
            .unwrap_or_else(|e| panic!("field {name:?}: {e}"));
        // The caption shows the name as text, not only as a hint inside an empty field.
        let captions = common::flatten(&sim.tree())
            .into_iter()
            .filter(|n| n.role != "text_input" && n.name.as_deref() == Some(name))
            .count();
        assert!(captions >= 1, "{name} has a caption");
    }
}

#[test]
fn a_location_can_be_copied_but_not_forwarded() {
    let _guard = serial();
    let items = fixtures::sticker_location_messages();
    let place = items[1].id.clone();
    let (ui, mut sim, _sink) = open_places();
    ui.toggle_message_actions(&place);
    settle(&ui, &mut sim);
    let buttons = common::button_names(&sim);
    assert!(buttons.iter().any(|b| b == gacast_ui::names::message::COPY));
    assert!(
        !buttons
            .iter()
            .any(|b| b == gacast_ui::names::message::FORWARD)
    );
}
