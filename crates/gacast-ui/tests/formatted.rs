//! Formatted messages: a link opens in the system browser, a spoiler shows on a click.

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{click, serial, settle, start};
use gacast_core::{Event, ListDiff};
use gacast_ui::names::message as names;
use gacast_ui::{Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn open_formatted() -> (Ui, Simulator) {
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(fixtures::formatted_messages()),
    });
    settle(&ui, &mut sim);
    (ui, sim)
}

#[test]
fn a_link_opens_in_the_browser() {
    let _guard = serial();
    let (ui, mut sim) = open_formatted();
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = opened.clone();
    ui.set_url_opener(move |url| seen.borrow_mut().push(url.to_owned()));
    click(&ui, &mut sim, Role::Link, "the changelog");
    assert_eq!(*opened.borrow(), vec!["https://matrix.org/".to_owned()]);
}

#[test]
fn a_spoiler_shows_its_words_after_a_click_and_opens_nothing() {
    let _guard = serial();
    let (ui, mut sim) = open_formatted();
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = opened.clone();
    ui.set_url_opener(move |url| seen.borrow_mut().push(url.to_owned()));
    let spoiler = fixtures::spoiler_message();
    assert!(!ui.spoiler_shown(&spoiler, 0));
    click(&ui, &mut sim, Role::Link, names::SPOILER);
    assert!(ui.spoiler_shown(&spoiler, 0));
    assert!(opened.borrow().is_empty(), "a spoiler is no link to open");
}

/// A mail link goes to the opener as it is: the platform hands it to the mail app.
#[test]
fn a_mail_link_reaches_the_opener() {
    use gacast_core::{RichBlock, RichSpan, TimelineBody};
    let _guard = serial();
    let (ui, mut sim) = open_formatted();
    let mut items = fixtures::formatted_messages();
    let TimelineBody::Rich(rich) = &mut items[0].body else {
        panic!("the first message is formatted");
    };
    rich.blocks.push(RichBlock::Paragraph(vec![RichSpan {
        link: Some("mailto:release@example.org".into()),
        ..RichSpan::plain("write to us")
    }]));
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut sim);
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = opened.clone();
    ui.set_url_opener(move |url| seen.borrow_mut().push(url.to_owned()));
    click(&ui, &mut sim, Role::Link, "write to us");
    assert_eq!(
        *opened.borrow(),
        vec!["mailto:release@example.org".to_owned()]
    );
}
