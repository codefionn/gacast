//! Link previews in the UI: the setting's switch, no request with it off or in an encrypted
//! room, and the card once the preview is there.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{click, flatten, mentions, open_tab, serial, settle, start};
use gacast_core::{Command, Event, LinkPreview, ListDiff};
use gacast_ui::names::settings;
use gacast_ui::{RecordingSink, SettingsTab, Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

const URL: &str = "https://example.org/notes";

fn previews_asked(sink: &RecordingSink) -> Vec<Command> {
    sink.commands()
        .into_iter()
        .filter(|c| matches!(c, Command::LoadPreview { .. }))
        .collect()
}

/// Opens `room` of Rust Lang with a message that has a link, previews on or off.
fn open_with_link(room: &str, on: bool) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    ui.apply_event(Event::LinkPreviewsLoaded(on));
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, room);
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id(room),
        diff: ListDiff::Reset(vec![fixtures::message(
            "bob",
            "Bob",
            &format!("notes at {URL} today"),
            1,
        )]),
    });
    settle(&ui, &mut sim);
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

#[test]
fn the_switch_is_off_by_default_and_sends_the_setting() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::General);
    let on = |sim: &Simulator| {
        flatten(&sim.tree())
            .into_iter()
            .find(|n| n.role == "switch" && n.name.as_deref() == Some(settings::LINK_PREVIEWS))
            .expect("no link previews switch")
            .state
            .iter()
            .any(|s| s == "checked")
    };
    assert!(!on(&sim), "off by default");
    sink.clear();
    click(&ui, &mut sim, Role::Switch, settings::LINK_PREVIEWS);
    assert_eq!(sink.commands(), vec![Command::SetLinkPreviews(true)]);
    assert!(on(&sim));
}

#[test]
fn with_previews_off_no_request_is_made() {
    let _guard = serial();
    let (_ui, _sim, sink) = open_with_link("general", false);
    assert_eq!(previews_asked(&sink), vec![]);
}

#[test]
fn an_encrypted_room_makes_no_request() {
    let _guard = serial();
    let (_ui, _sim, sink) = open_with_link("help", true);
    assert_eq!(previews_asked(&sink), vec![]);
}

#[test]
fn an_unencrypted_room_asks_once_and_shows_the_card() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_with_link("general", true);
    assert_eq!(
        previews_asked(&sink),
        vec![Command::LoadPreview {
            room: fixtures::room_id("general"),
            url: URL.to_owned(),
        }]
    );
    ui.apply_event(Event::PreviewLoaded {
        url: URL.to_owned(),
        result: Ok(LinkPreview {
            title: Some("Release notes".to_owned()),
            description: Some("What changed this week.".to_owned()),
            image: None,
        }),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "What changed this week."));
    assert_eq!(previews_asked(&sink).len(), 1, "cached, not asked again");
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = opened.clone();
    ui.set_url_opener(move |url| seen.borrow_mut().push(url.to_owned()));
    click(&ui, &mut sim, Role::Button, "Release notes");
    assert_eq!(*opened.borrow(), vec![URL.to_owned()]);
}

#[test]
fn a_failed_preview_shows_nothing() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_with_link("general", true);
    ui.apply_event(Event::PreviewLoaded {
        url: URL.to_owned(),
        result: Err(gacast_core::Message::new("err.external")),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "Link preview"));
}
