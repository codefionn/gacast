//! What a message row offers: reactions, the actions, the Delete question, saving an
//! attachment and loading a picture.

mod common;

use common::{button_names, click, flatten, mentions, serial, settle, start};
use gacast_core::{Command, Event, ItemOpKind, ListDiff, Message, TimelineId, TimelineItem};
use gacast_ui::names::message as names;
use gacast_ui::{RecordingSink, Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::raw_keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey};
use schnellui::testing::Simulator;
use schnellui::{FocusedInputEvent, RawInputState, RawKeyEvent, RawModifiers};

/// A key pressed in a multiline field, as the window reports it.
fn raw_key(named: NamedKey, code: KeyCode) -> FocusedInputEvent {
    FocusedInputEvent::Key(RawKeyEvent {
        logical_key: Key::Named(named),
        physical_key: PhysicalKey::Code(code),
        key_without_modifiers: Key::Named(named),
        location: KeyLocation::Standard,
        modifiers: RawModifiers::default(),
        state: RawInputState::Pressed,
        repeat: false,
        text: None,
        text_with_all_modifiers: None,
    })
}

fn open_help(items: Vec<TimelineItem>) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

fn help() -> gacast_core::RoomId {
    fixtures::room_id("help")
}

/// The id of the first fixture message, and of the last.
fn ends(items: &[TimelineItem]) -> (TimelineId, TimelineId) {
    let first = items.first().expect("a first message").id.clone();
    let last = items.last().expect("a last message").id.clone();
    (first, last)
}

fn count(sim: &Simulator, name: &str) -> usize {
    button_names(sim).iter().filter(|n| *n == name).count()
}

#[test]
fn a_reaction_pill_toggles_the_reaction() {
    let _guard = serial();
    let items = fixtures::reaction_messages();
    let (reacted, _) = ends(&items);
    let key = items[0].reactions[0].key.clone();
    let (ui, mut sim, sink) = open_help(items);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::reaction("Thumbs up", 3),
    );
    assert_eq!(
        sink.commands().last(),
        Some(&Command::ToggleReaction {
            room: help(),
            item: reacted,
            key,
        })
    );
    // On its way until the server answers.
    assert!(mentions(&sim, "Sending reaction…"));
}

#[test]
fn a_key_without_a_picture_shows_as_text() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_help(fixtures::reaction_messages());
    assert_eq!(count(&sim, &names::reaction("gg", 2)), 1);
    assert!(mentions(&sim, names::EDITED));
}

#[test]
fn the_picker_adds_a_reaction() {
    let _guard = serial();
    let items = fixtures::action_messages();
    let (own, _) = ends(&items);
    let (ui, mut sim, sink) = open_help(items);
    assert_eq!(count(&sim, names::REACT), 0, "no actions show at first");
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, names::REACT);
    click(&ui, &mut sim, Role::Button, &names::pick("Heart"));
    assert!(matches!(
        sink.commands().last(),
        Some(Command::ToggleReaction { room, item, key })
            if *room == help() && *item == own && key.starts_with('\u{2764}')
    ));
    assert_eq!(
        count(&sim, &names::pick("Heart")),
        0,
        "the picker closes after a pick"
    );
}

#[test]
fn reply_and_edit_hand_the_message_to_the_composer() {
    let _guard = serial();
    let items = fixtures::action_messages();
    let (own, _) = ends(&items);
    let (ui, mut sim, _sink) = open_help(items);
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, names::REPLY);
    assert_eq!(ui.composing_reply(), Some(own.clone()));
    assert_eq!(count(&sim, names::COPY), 0, "the actions close");

    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, names::EDIT);
    assert_eq!(ui.composing_edit(), Some(own));
}

#[test]
fn a_message_of_somebody_else_has_no_edit_and_no_delete() {
    let _guard = serial();
    let items = fixtures::action_messages();
    let (_, other) = ends(&items);
    let (ui, mut sim, _sink) = open_help(items);
    ui.toggle_message_actions(&other);
    settle(&ui, &mut sim);
    assert_eq!(count(&sim, names::REPLY), 1);
    assert_eq!(count(&sim, names::COPY), 1);
    assert_eq!(count(&sim, names::EDIT), 0);
    assert_eq!(count(&sim, names::DELETE), 0);
}

#[test]
fn delete_asks_first_and_then_deletes() {
    let _guard = serial();
    let items = fixtures::action_messages();
    let (own, _) = ends(&items);
    let (ui, mut sim, sink) = open_help(items);
    let deletes = |sink: &RecordingSink| {
        sink.commands()
            .iter()
            .filter(|c| matches!(c, Command::DeleteMessage { .. }))
            .count()
    };

    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, names::DELETE);
    assert!(mentions(&sim, names::DELETE_TITLE));
    assert_eq!(deletes(&sink), 0, "the question deletes nothing");
    click(&ui, &mut sim, Role::Button, names::CANCEL);
    assert!(!mentions(&sim, names::DELETE_TITLE));
    assert_eq!(deletes(&sink), 0);

    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, names::DELETE);
    // The dialog's Delete is the only one: the actions closed when the question opened.
    click(&ui, &mut sim, Role::Button, names::DELETE);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::DeleteMessage {
            room: help(),
            item: own,
        })
    );
    assert!(!mentions(&sim, names::DELETE_TITLE));
}

#[test]
fn a_failed_reaction_says_why_and_can_be_dismissed() {
    let _guard = serial();
    let items = fixtures::action_messages();
    let (_, other) = ends(&items);
    let (ui, mut sim, sink) = open_help(items);
    ui.react(&other, "\u{1F525}");
    ui.apply_event(Event::ItemOpFinished {
        room: help(),
        item: other.clone(),
        kind: ItemOpKind::React,
        error: Some(Message::new("err.rate_limited")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Reaction not sent"));
    assert!(mentions(&sim, "Too many attempts"));
    click(&ui, &mut sim, Role::Button, names::DISMISS);
    // Core drops the error itself: the server hears nothing of it.
    assert!(ui.item_op(&other).is_none());
    assert!(matches!(
        sink.commands().last(),
        Some(Command::ToggleReaction { .. })
    ));
    assert!(!mentions(&sim, "Reaction not sent"));
}

#[test]
fn the_plus_after_the_quick_reactions_reacts_with_any_emoji() {
    let _guard = serial();
    let items = fixtures::action_messages();
    let (own, _) = ends(&items);
    let (ui, mut sim, sink) = open_help(items);
    let field = sim
        .find(Role::MultilineTextInput, Some("Message"))
        .expect("composer");
    sim.app_mut().set_text_value(field, "half a thought");
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, names::REACT);
    click(&ui, &mut sim, Role::Button, names::MORE_REACTIONS);
    assert!(ui.emoji_open(), "the emoji picker opens");
    assert_eq!(ui.emoji_reacts_to(), Some(own.clone()));
    assert_eq!(
        count(&sim, &names::pick("Heart")),
        0,
        "the quick ones close"
    );
    // An emoji that is not among the quick reactions.
    let glyph = gacast_ui::emoji::GROUPS[0].emoji[3].glyph;
    click(&ui, &mut sim, Role::Button, glyph);
    assert!(matches!(
        sink.commands().last(),
        Some(Command::ToggleReaction { room, item, key })
            if *room == help() && *item == own && key == glyph
    ));
    assert!(!ui.emoji_open(), "the picker closes after the pick");
    assert_eq!(ui.emoji_reacts_to(), None);
    let draft = common::flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "multiline_text_input" && n.name.as_deref() == Some("Message"))
        .and_then(|n| n.value.clone());
    assert_eq!(draft.as_deref(), Some("half a thought"), "the draft stays");
}

#[test]
fn a_long_saved_path_loses_its_middle_on_screen() {
    let _guard = serial();
    let items = fixtures::attachment_messages();
    let (file, _) = ends(&items);
    let (ui, mut sim, _sink) = open_help(items);
    let path = "/home/alice/Documents/work/2026/releases/candidates/release-notes.pdf";
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::save("release-notes.pdf"),
    );
    ui.apply_event(Event::AttachmentSaved {
        room: help(),
        item: file,
        result: Ok(path.to_owned()),
    });
    settle(&ui, &mut sim);
    // The start of the folder and the file's name stay, with one ellipsis between them.
    assert!(mentions(
        &sim,
        "Saved as /home/alice/\u{2026}/release-notes.pdf"
    ));
    // A screen reader gets the whole path.
    assert!(mentions(&sim, path));
}

#[test]
fn save_writes_the_attachment_and_names_the_path() {
    let _guard = serial();
    let items = fixtures::attachment_messages();
    let (file, _) = ends(&items);
    let (ui, mut sim, sink) = open_help(items);
    assert!(mentions(&sim, "1.4 MB"));
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::save("release-notes.pdf"),
    );
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SaveAttachment {
            room: help(),
            item: file.clone(),
        })
    );
    assert!(mentions(&sim, names::SAVING));
    ui.apply_event(Event::AttachmentSaved {
        room: help(),
        item: file,
        result: Ok("/home/alice/Downloads/release-notes.pdf".to_owned()),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "/home/alice/Downloads/release-notes.pdf"));
}

/// Show in folder beside the saved path hands the path to the app's file manager, and why it
/// could not show the file stands under the path.
#[test]
fn show_in_folder_asks_for_the_saved_file_and_tells_a_failure() {
    let _guard = serial();
    let items = fixtures::attachment_messages();
    let (file, _) = ends(&items);
    let (ui, mut sim, _sink) = open_help(items);
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    ui.set_folder_opener({
        let asked = asked.clone();
        move |path| asked.borrow_mut().push(path.to_owned())
    });
    // Nothing to show before the file is saved.
    assert!(
        !button_names(&sim)
            .iter()
            .any(|n| n == names::SHOW_IN_FOLDER)
    );
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::save("release-notes.pdf"),
    );
    let path = "/home/alice/Downloads/release-notes.pdf";
    ui.apply_event(Event::AttachmentSaved {
        room: help(),
        item: file,
        result: Ok(path.to_owned()),
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::SHOW_IN_FOLDER);
    assert_eq!(*asked.borrow(), vec![path.to_owned()]);
    ui.show_in_folder_failed(Message::new("folder.gone"));
    settle(&ui, &mut sim);
    assert!(mentions(
        &sim,
        "Could not open the folder: the file is no longer there"
    ));
}

#[test]
fn an_own_file_on_its_way_has_no_save_button() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_help(fixtures::attachment_messages());
    assert!(mentions(&sim, "Uploading"));
    assert_eq!(count(&sim, &names::save("server-log.txt")), 0);
}

#[test]
fn a_picture_row_asks_for_its_pixels_once() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::attachment_messages());
    let loads = |sink: &RecordingSink| {
        sink.commands()
            .iter()
            .filter(|c| {
                matches!(c, Command::LoadMedia { room, media }
                    if *room == help() && *media == fixtures::picture_media())
            })
            .count()
    };
    assert_eq!(loads(&sink), 1);
    assert!(mentions(&sim, names::PICTURE_LOADING));
    // More frames and a rebuilt row ask for nothing new.
    settle(&ui, &mut sim);
    assert_eq!(loads(&sink), 1);

    ui.apply_event(Event::MediaLoaded {
        media: fixtures::picture_media(),
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, names::PICTURE_LOADING));
    assert!(mentions(&sim, "Picture sync-flow.png"));
    assert_eq!(loads(&sink), 1);
}

#[test]
fn a_picture_that_failed_can_be_asked_for_again() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::attachment_messages());
    ui.apply_event(Event::MediaLoaded {
        media: fixtures::picture_media(),
        result: Err(Message::new("err.rate_limited")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "The picture could not be loaded"));
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::PICTURE_RETRY);
    assert!(matches!(
        sink.commands().last(),
        Some(Command::LoadMedia { media, .. }) if *media == fixtures::picture_media()
    ));
}

#[test]
fn a_reply_shows_what_it_answers() {
    let _guard = serial();
    let (_ui, sim, _sink) = open_help(fixtures::reply_messages());
    assert!(mentions(&sim, "I will look at it after lunch."));
    assert!(mentions(&sim, names::QUOTE_MISSING));
}

/// The middle of the first label that says `text`, where it is drawn.
fn middle_of(sim: &Simulator, text: &str) -> schnellui::scene::Point {
    let id = sim.find(Role::Label, Some(text)).expect("the message");
    let rect = sim.app().scene().composited_rect(id);
    schnellui::scene::Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    }
}

fn point_at(ui: &Ui, sim: &mut Simulator, point: schnellui::scene::Point) {
    sim.app_mut().update_pointer_proximity(point);
    settle(ui, sim);
}

#[test]
fn the_row_under_the_pointer_shows_its_actions() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::action_messages());
    assert!(sim.find(Role::Group, Some(names::ACTIONS)).is_err());
    // Every row keeps the button that opens them, for the keyboard.
    assert_eq!(count(&sim, names::ACTIONS), 2);

    let own = middle_of(&sim, "The build is green again, merging now.");
    point_at(&ui, &mut sim, own);
    assert!(sim.find(Role::Group, Some(names::ACTIONS)).is_ok());
    for name in [names::REACT, names::REPLY, names::EDIT] {
        assert_eq!(count(&sim, name), 1, "{name}");
    }
    // Copy and Delete wait in the menu that More opens: the hover bar keeps the frequent ones.
    assert_eq!(count(&sim, names::COPY), 0);
    assert_eq!(count(&sim, names::DELETE), 0);
    // The actions float at the row's top right: right of the words, and no lower than them.
    let group = sim.find(Role::Group, Some(names::ACTIONS)).unwrap();
    let bar = sim.app().scene().composited_rect(group);
    assert!(bar.x > own.x, "{bar:?} is not right of {own:?}");
    assert!(bar.y <= own.y, "{bar:?} is under {own:?}");
    // Each action is a target of 28 px.
    let reply = sim.find(Role::Button, Some(names::REPLY)).unwrap();
    let target = sim.app().scene().composited_rect(reply);
    assert!(target.width >= 28.0 && target.height >= 28.0, "{target:?}");

    // On the other row they follow the pointer, without Edit and Delete.
    let other = middle_of(&sim, "Thanks. I will tag it tonight.");
    point_at(&ui, &mut sim, other);
    assert_eq!(count(&sim, names::REPLY), 1);
    assert_eq!(count(&sim, names::EDIT), 0);

    // Off the rows they go.
    point_at(&ui, &mut sim, schnellui::scene::Point { x: 1.0, y: 1.0 });
    assert!(sim.find(Role::Group, Some(names::ACTIONS)).is_err());
}

/// The emoji picker lies over the end of the timeline. The actions of a row beside it come
/// after the picker opened, and must still go under it: the pointer on the picker is on the
/// picker, not on the actions, and the row loses its hover.
#[test]
fn the_emoji_picker_covers_the_actions_of_a_row_under_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::action_messages());
    click(
        &ui,
        &mut sim,
        Role::Button,
        gacast_ui::names::composer::EMOJI,
    );
    let picker = sim
        .find(Role::Group, Some(gacast_ui::names::composer::PICKER))
        .expect("the emoji picker");
    let panel = sim.app().scene().composited_rect(picker);

    // The pointer on the words of the last row, left of the picker, shows its actions. The
    // picker's right edge lines up with the Emoji button, so it reaches over the middle of the
    // words: the pointer rests on their start.
    let words = middle_of(&sim, "Thanks. I will tag it tonight.");
    let words = schnellui::scene::Point {
        x: words.x.min(panel.x - 24.0),
        ..words
    };
    assert!(!panel.contains(words), "{words:?} is under {panel:?}");
    point_at(&ui, &mut sim, words);
    let group = sim
        .find(Role::Group, Some(names::ACTIONS))
        .expect("the actions show");
    let bar = sim.app().scene().composited_rect(group);
    let shared = bar.intersect(&panel);
    assert!(
        shared.width > 0.0 && shared.height > 0.0,
        "the actions {bar:?} do not reach under the picker {panel:?}"
    );

    // The pointer moves onto the picker, where the actions are under it.
    let on_both = schnellui::scene::Point {
        x: shared.x + shared.width / 2.0,
        y: shared.y + shared.height / 2.0,
    };
    point_at(&ui, &mut sim, on_both);
    assert!(
        sim.find(Role::Group, Some(names::ACTIONS)).is_err(),
        "the row keeps its actions under the picker"
    );
}

#[test]
fn the_actions_of_a_continued_message_stay_on_the_way_up_to_them() {
    let _guard = serial();
    let items = fixtures::grouped_own_messages();
    let (ui, mut sim, _sink) = open_help(items.clone());
    let middle = items[1].id.clone();

    // The middle message has no name line: its actions straddle its row's top edge, their
    // middle between the words of the message before and its own.
    let words = middle_of(&sim, "Then the tests.");
    point_at(&ui, &mut sim, words);
    let edit = sim.find(Role::Button, Some(names::EDIT)).unwrap();
    let target = sim.app().scene().composited_rect(edit);
    let first = sim
        .find(Role::Label, Some("First I fixed the parser."))
        .unwrap();
    let above = sim.app().scene().composited_rect(first);
    let own = sim.find(Role::Label, Some("Then the tests.")).unwrap();
    let own = sim.app().scene().composited_rect(own);
    let middle_y = target.y + target.height / 2.0;
    assert!(
        middle_y >= above.y + above.height - 1.0 && middle_y <= own.y + 1.0,
        "the actions' middle {middle_y} is not between the words above {above:?} and the row's own {own:?}"
    );

    // The pointer goes up to Edit and the actions stay where they are.
    let on_edit = schnellui::scene::Point {
        x: target.x + target.width / 2.0,
        y: target.y + target.height / 2.0,
    };
    point_at(&ui, &mut sim, on_edit);
    assert_eq!(count(&sim, names::EDIT), 1);
    let still = sim.find(Role::Button, Some(names::EDIT)).unwrap();
    assert_eq!(sim.app().scene().composited_rect(still), target);

    // A click there edits the middle message, not the one under the actions.
    assert!(sim.click_at(on_edit));
    settle(&ui, &mut sim);
    assert_eq!(ui.composing_edit(), Some(middle));
}

/// The menu of More hangs from the bar over the rows under it, or above it on the last rows.
/// The pointer on its way from More to an entry crosses those rows, and the menu stays open
/// the whole way.
#[test]
fn the_more_menu_stays_open_on_the_way_to_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::conversation());
    for words in [
        "Same here since the upgrade. I will try the new image tomorrow.",
        "I can look at it in the morning.",
        "Yes, pulled it an hour ago. Sliding sync works.",
        "Pushed the fix. Tagging the release after lunch.",
    ] {
        let on_words = middle_of(&sim, words);
        point_at(&ui, &mut sim, on_words);
        let bar = sim.find(Role::Group, Some(names::ACTIONS)).expect(words);
        let bar = sim.app().scene().composited_rect(bar);
        // More is the last button of the bar, as wide as Reply.
        let reply = sim.find(Role::Button, Some(names::REPLY)).expect("Reply");
        let edge = sim.app().scene().composited_rect(reply).width;
        let from = schnellui::scene::Point {
            x: bar.x + bar.width - edge / 2.0,
            y: bar.y + bar.height / 2.0,
        };
        point_at(&ui, &mut sim, from);
        assert!(sim.click_at(from));
        settle(&ui, &mut sim);
        let menu = sim.find(Role::Menu, None).expect("the menu opens");
        let menu = sim.app().scene().composited_rect(menu);
        // Its far entry, at its left end: the longest way there.
        let up = menu.y < from.y;
        let to = schnellui::scene::Point {
            x: menu.x + 12.0,
            y: if up {
                menu.y + 12.0
            } else {
                menu.y + menu.height - 12.0
            },
        };
        for (straight, steps) in [(true, 80), (false, 80)] {
            for step in 0..=steps {
                let f = step as f32 / steps as f32;
                // Straight down or up first and then across, or the diagonal.
                let at = if straight {
                    if f < 0.5 {
                        schnellui::scene::Point {
                            x: from.x,
                            y: from.y + (to.y - from.y) * f * 2.0,
                        }
                    } else {
                        schnellui::scene::Point {
                            x: from.x + (to.x - from.x) * (f - 0.5) * 2.0,
                            y: to.y,
                        }
                    }
                } else {
                    schnellui::scene::Point {
                        x: from.x + (to.x - from.x) * f,
                        y: from.y + (to.y - from.y) * f,
                    }
                };
                point_at(&ui, &mut sim, at);
                assert!(
                    sim.find(Role::Menu, None).is_ok(),
                    "{words}: the menu closed at {at:?} on the way from {from:?} to {to:?}"
                );
            }
            point_at(&ui, &mut sim, from);
        }
        assert!(sim.click_at(from));
        settle(&ui, &mut sim);
        assert!(sim.find(Role::Menu, None).is_err(), "More closes its menu");
    }
    // The pointer that leaves the menu for another row still closes it.
    let first = middle_of(
        &sim,
        "Same here since the upgrade. I will try the new image tomorrow.",
    );
    point_at(&ui, &mut sim, first);
    let bar = sim.find(Role::Group, Some(names::ACTIONS)).unwrap();
    let bar = sim.app().scene().composited_rect(bar);
    let more = schnellui::scene::Point {
        x: bar.x + bar.width - 4.0,
        y: bar.y + bar.height / 2.0,
    };
    point_at(&ui, &mut sim, more);
    assert!(sim.click_at(more));
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Menu, None).is_ok());
    let elsewhere = middle_of(&sim, "Pushed the fix. Tagging the release after lunch.");
    point_at(&ui, &mut sim, elsewhere);
    assert!(
        sim.find(Role::Menu, None).is_err(),
        "the menu stays on another row"
    );
}

#[test]
fn the_rows_of_a_group_meet_so_the_pointer_never_falls_between_them() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::grouped_own_messages());
    let first = middle_of(&sim, "First I fixed the parser.");
    let second = middle_of(&sim, "Then the tests.");
    // Every point on the way down from one message to the next is on one of them.
    let mut y = first.y;
    while y <= second.y {
        point_at(&ui, &mut sim, schnellui::scene::Point { x: first.x, y });
        assert!(
            sim.find(Role::Group, Some(names::ACTIONS)).is_ok(),
            "no message under the pointer at y {y}"
        );
        y += 1.0;
    }
}

#[test]
fn react_swaps_the_actions_for_the_quick_reactions_in_place() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::action_messages());
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    let group = sim.find(Role::Group, Some(names::ACTIONS)).unwrap();
    let before = sim.app().scene().composited_rect(group);
    let words = middle_of(&sim, "Thanks. I will tag it tonight.");

    click(&ui, &mut sim, Role::Button, names::REACT);
    let picker = sim.find(Role::Group, Some(names::PICKER)).unwrap();
    let strip = sim.app().scene().composited_rect(picker);
    // Where the actions were: same top and same right edge, and nothing under it moved.
    assert!((strip.y - before.y).abs() < 0.5, "{strip:?} {before:?}");
    assert!(
        (strip.x + strip.width - before.x - before.width).abs() < 0.5,
        "{strip:?} {before:?}"
    );
    assert_eq!(middle_of(&sim, "Thanks. I will tag it tonight."), words);
    assert_eq!(count(&sim, names::REPLY), 0);

    // No button closes them: Escape does, and the actions go with them.
    sim.key(schnellui::UiKey::Escape);
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Group, Some(names::PICKER)).is_err());
    assert_eq!(count(&sim, names::REPLY), 0);
}

#[test]
fn the_name_in_a_quote_scrolls_to_the_answered_message() {
    let _guard = serial();
    let items = fixtures::reply_messages();
    let answered = items
        .iter()
        .find_map(|i| i.reply_to.as_ref().filter(|r| r.quoted.is_some()))
        .expect("a reply fixture")
        .event_id
        .clone();
    let (ui, sim, _sink) = open_help(items);
    // The quote of a loaded message has the link, the one of a missing message has not.
    assert_eq!(count(&sim, names::QUOTE_SHOW), 1);
    assert!(mentions(&sim, names::QUOTE_MISSING));
    assert!(ui.show_message(&answered));
}

#[test]
fn edited_opens_the_edit_history_which_loads_then_lists_the_versions() {
    use gacast_ui::names::edit_history as history;
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::edited_messages());
    click(&ui, &mut sim, Role::Button, names::EDITED);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::OpenEditHistory {
            room: help(),
            item: fixtures::edited_message(),
            event: gacast_core::EventId::new("$fixture-alice-32").unwrap(),
        })
    );
    assert!(mentions(&sim, history::TITLE));
    assert!(mentions(&sim, history::LOADING));

    ui.apply_event(Event::EditHistoryLoaded {
        room: help(),
        item: fixtures::edited_message(),
        result: Ok(fixtures::edit_versions()),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, history::LOADING));
    assert!(mentions(&sim, history::ORIGINAL));
    assert!(mentions(&sim, "Changelog is up, with the fix."));

    click(&ui, &mut sim, Role::Button, history::CLOSE);
    assert!(!mentions(&sim, history::TITLE));
}

#[test]
fn a_failed_edit_history_says_so() {
    use gacast_ui::names::edit_history as history;
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::edited_messages());
    click(&ui, &mut sim, Role::Button, names::EDITED);
    ui.apply_event(Event::EditHistoryLoaded {
        room: help(),
        item: fixtures::edited_message(),
        result: Err(Message::new("err.unknown_message")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, history::FAILED));
}

#[test]
fn reply_in_thread_opens_the_messages_thread_in_the_panel() {
    let _guard = serial();
    let items = fixtures::action_messages();
    let root = items[0]
        .event_id
        .clone()
        .expect("the first message is remote");
    let (ui, mut sim, sink) = open_help(items);
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, "Reply in thread");
    assert_eq!(
        sink.commands().last(),
        Some(&Command::OpenThread {
            room: help(),
            root: root.clone(),
        })
    );
    // The panel shows the thread with its own composer, and the room's composer is untouched.
    assert!(mentions(&sim, "Loading thread…"));
    ui.apply_event(Event::ThreadTimelineChanged {
        room: help(),
        root: root.clone(),
        diff: ListDiff::Reset(vec![fixtures::action_messages().remove(0)]),
    });
    settle(&ui, &mut sim);
    assert_eq!(ui.composing_reply(), None);
    // A send from the thread composer goes into the thread.
    ui.set_thread_draft("in the thread");
    ui.send_thread_reply();
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SendThreadReply {
            room: help(),
            root,
            body: "in the thread".into(),
            mentions: Vec::new(),
            spoiler: false,
        })
    );
    assert_eq!(ui.thread_draft(), "");
}

#[test]
fn a_thread_of_a_replaced_room_takes_no_reply() {
    let _guard = serial();
    let items = fixtures::action_messages();
    let root = items[0]
        .event_id
        .clone()
        .expect("the first message is remote");
    let (ui, mut sim, sink) = open_help(items);
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, "Reply in thread");
    ui.apply_event(Event::ThreadTimelineChanged {
        room: help(),
        root,
        diff: ListDiff::Reset(vec![fixtures::action_messages().remove(0)]),
    });
    ui.apply_event(Event::ReplacementChanged {
        room: help(),
        replacement: gacast_core::Replacement {
            successor: Some(fixtures::room_id("help-v2")),
            predecessor: None,
            via: vec!["example.org".into()],
        },
    });
    settle(&ui, &mut sim);
    // The thread says why, as the room's composer does, and its field is off.
    assert!(mentions(&sim, gacast_ui::names::tombstone::COMPOSER));
    assert!(
        sim.has_state(
            Role::MultilineTextInput,
            Some("Reply in thread"),
            "disabled"
        ),
        "the thread's field takes no text"
    );
    let before = sink.commands().len();
    ui.set_thread_draft("still here");
    ui.send_thread_reply();
    assert_eq!(sink.commands().len(), before, "nothing is sent");
    assert_eq!(ui.thread_draft(), "still here");
}

#[test]
fn a_thread_list_row_opens_a_thread_whose_root_is_not_loaded() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::thread_messages());
    click(&ui, &mut sim, Role::Button, "Threads");
    ui.apply_event(Event::ThreadsChanged {
        room: help(),
        threads: fixtures::thread_rows(),
    });
    settle(&ui, &mut sim);
    let dave = button_names(&sim)
        .into_iter()
        .find(|n| n.starts_with("Dave: Release notes"))
        .expect("the old thread's row");
    click(&ui, &mut sim, Role::Button, &dave);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::OpenThread {
            room: help(),
            root: gacast_core::EventId::new("$fixture-thread-old").unwrap(),
        })
    );
    assert!(button_names(&sim).iter().any(|n| n == "Close thread"));
}

/// The summary under the thread's root in the room.
const THREAD_SUMMARY: &str = "Open thread, 2 replies";
/// The thread composer.
const THREAD_INPUT: &str = "Reply in thread";

fn thread_root() -> gacast_core::EventId {
    fixtures::thread_root()
        .event_id
        .expect("the root has an event id")
}

/// Opens the help room's thread and fills it with `items`.
fn open_thread(items: Vec<TimelineItem>) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = open_help(fixtures::thread_messages());
    click(&ui, &mut sim, Role::Button, THREAD_SUMMARY);
    ui.apply_event(Event::ThreadTimelineChanged {
        room: help(),
        root: thread_root(),
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

/// The root of the open thread, then `more` as its replies.
fn thread_with(more: Vec<TimelineItem>) -> Vec<TimelineItem> {
    let mut root = fixtures::thread_root();
    root.thread = None;
    let mut items = vec![root];
    items.extend(more);
    items
}

fn thread_reads(sink: &RecordingSink) -> Vec<Option<gacast_core::EventId>> {
    sink.commands()
        .into_iter()
        .filter_map(|c| match c {
            Command::MarkThreadRead { up_to, .. } => Some(up_to),
            _ => None,
        })
        .collect()
}

#[test]
fn a_thread_shows_its_spoiler_and_its_picture_once_they_change() {
    let _guard = serial();
    let spoiler = fixtures::formatted_messages()
        .into_iter()
        .find(|i| i.id == fixtures::spoiler_message())
        .expect("the spoiler message");
    let picture = TimelineItem {
        id: TimelineId::new("fixture-thread-picture"),
        ..fixtures::attachment_messages().remove(1)
    };
    let (ui, mut sim, _sink) = open_thread(thread_with(vec![spoiler, picture]));
    assert!(!mentions(&sim, "the butler did it"));
    click(&ui, &mut sim, Role::Link, names::SPOILER);
    assert!(ui.spoiler_shown(&fixtures::spoiler_message(), 0));
    assert!(mentions(&sim, "the butler did it"), "the words show");
    assert!(!mentions(&sim, names::SPOILER));

    assert!(mentions(&sim, names::PICTURE_LOADING));
    ui.apply_event(Event::MediaLoaded {
        media: fixtures::picture_media(),
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, names::PICTURE_LOADING));
    assert!(mentions(&sim, "Picture sync-flow.png"));
}

#[test]
fn a_failed_thread_send_shows_why_after_details() {
    let _guard = serial();
    let failed = TimelineItem {
        id: TimelineId::new("fixture-thread-failed"),
        own: true,
        event_id: None,
        send_state: gacast_core::SendState::Failed(Message::new("err.rate_limited")),
        ..fixtures::message("alice", "Alice", "lost in thread", 60)
    };
    let (ui, mut sim, _sink) = open_thread(thread_with(vec![failed.clone()]));
    assert!(!mentions(&sim, "Too many attempts"));
    click(&ui, &mut sim, Role::Button, "Details");
    assert!(ui.send_details_open(&failed.id));
    assert!(mentions(&sim, "Too many attempts"), "the row shows why");
}

#[test]
fn a_thread_reply_that_came_while_away_is_read_on_focus() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_thread(fixtures::thread_replies());
    let read = fixtures::thread_replies()
        .last()
        .and_then(|i| i.event_id.clone());
    assert_eq!(thread_reads(&sink), vec![read]);
    ui.set_window_focused(false);
    let late = fixtures::message("carol", "Carol", "one more thing", 80);
    ui.apply_event(Event::ThreadTimelineChanged {
        room: help(),
        root: thread_root(),
        diff: ListDiff::PushBack(late.clone()),
    });
    settle(&ui, &mut sim);
    assert_eq!(thread_reads(&sink).len(), 1, "not read while away");
    ui.set_window_focused(true);
    assert_eq!(thread_reads(&sink).last(), Some(&late.event_id));
}

#[test]
fn a_thread_is_read_once_the_receipt_setting_loads() {
    let _guard = serial();
    let mut core = gacast_core::Core::new();
    core.apply(Event::SignedIn(fixtures::account()));
    core.apply(Event::SpacesChanged(ListDiff::Reset(fixtures::spaces())));
    core.apply(fixtures::pinned(&fixtures::spaces()));
    core.apply(Event::RoomsChanged(ListDiff::Reset(fixtures::rooms())));
    let (ui, mut sim, sink) = common::start(core);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Reset(fixtures::thread_messages()),
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, THREAD_SUMMARY);
    ui.apply_event(Event::ThreadTimelineChanged {
        room: help(),
        root: thread_root(),
        diff: ListDiff::Reset(fixtures::thread_replies()),
    });
    settle(&ui, &mut sim);
    assert!(
        thread_reads(&sink).is_empty(),
        "held back until the setting"
    );
    ui.apply_event(Event::SendReadReceipts(true));
    assert_eq!(
        sink.commands()
            .into_iter()
            .filter(|c| matches!(c, Command::MarkThreadRead { .. }))
            .collect::<Vec<_>>(),
        vec![Command::MarkThreadRead {
            room: help(),
            root: thread_root(),
            up_to: fixtures::thread_replies()
                .last()
                .and_then(|i| i.event_id.clone()),
            private: false,
        }]
    );
}

#[test]
fn the_thread_composer_offers_mentions_and_sends_the_pill() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_thread(fixtures::thread_replies());
    ui.apply_event(Event::MembersChanged {
        room: help(),
        members: fixtures::mention_members(),
    });
    settle(&ui, &mut sim);
    sim.focus(Role::MultilineTextInput, Some(THREAD_INPUT))
        .expect("the thread composer");
    let id = sim
        .find(Role::MultilineTextInput, Some(THREAD_INPUT))
        .expect("the thread composer");
    sim.app_mut().set_text_value(id, "Hi @");
    settle(&ui, &mut sim);
    let rows: Vec<String> = ui
        .mention_key()
        .map(|(rows, _)| rows.into_iter().map(|r| r.label).collect())
        .unwrap_or_default();
    assert_eq!(rows, ["@room", "Bob", "Carol"]);
    assert!(sim.find(Role::List, Some("Mention suggestions")).is_ok());
    // Down moves over the list while the keyboard stays in the field.
    sim.app_mut()
        .dispatch_focused_input(raw_key(NamedKey::ArrowDown, KeyCode::ArrowDown));
    settle(&ui, &mut sim);
    assert_eq!(ui.mention_key().map(|(_, at)| at), Some(1));
    // Enter takes the row and sends nothing.
    sim.app_mut()
        .dispatch_focused_input(raw_key(NamedKey::Enter, KeyCode::Enter));
    settle(&ui, &mut sim);
    assert_eq!(ui.thread_draft(), "Hi Bob ");
    assert!(!ui.mention_open());
    assert!(
        !sink
            .commands()
            .iter()
            .any(|c| matches!(c, Command::SendThreadReply { .. }))
    );
    // The field kept the keyboard: the next Enter sends the reply with its pill.
    sim.app_mut()
        .dispatch_focused_input(raw_key(NamedKey::Enter, KeyCode::Enter));
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::SendThreadReply {
            room: help(),
            root: thread_root(),
            body: "Hi Bob".to_owned(),
            mentions: vec![gacast_core::Mention {
                start: 3,
                end: 6,
                target: gacast_core::MentionTarget::User(fixtures::user_id("bob")),
            }],
            spoiler: false,
        })
    );
    assert_eq!(ui.thread_draft(), "");
}

#[test]
fn forward_opens_a_room_picker_and_a_room_click_sends_the_copy() {
    use gacast_ui::names::forward;
    let _guard = serial();
    let items = fixtures::action_messages();
    let (own, _) = ends(&items);
    let (ui, mut sim, sink) = open_help(items);
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, names::FORWARD);
    assert!(mentions(&sim, forward::TITLE));
    // Rooms of every space are offered, not only the open space's.
    assert_eq!(count(&sim, "this-months-book"), 1);
    assert_eq!(count(&sim, "Dave"), 1);
    common::type_into(&ui, &mut sim, forward::FILTER, "BOOK");
    assert_eq!(count(&sim, "this-months-book"), 1);
    assert_eq!(count(&sim, "Dave"), 0, "the filter leaves it out");
    // A click picks the room and sends nothing; Forward sends the copy.
    let before = sink.commands().len();
    click(&ui, &mut sim, Role::Button, "this-months-book");
    assert!(
        !sink.commands()[before..]
            .iter()
            .any(|c| matches!(c, Command::ForwardMessage { .. })),
        "a click on a room only picks it"
    );
    click(&ui, &mut sim, Role::Button, forward::SEND);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::ForwardMessage {
            room: help(),
            item: own.clone(),
            to: fixtures::room_id("reading"),
        })
    );
    assert!(mentions(&sim, &forward::sending("this-months-book")));
    ui.apply_event(Event::Forwarded {
        room: help(),
        item: own,
        to: fixtures::room_id("reading"),
        result: Ok(()),
    });
    settle(&ui, &mut sim);
    assert!(
        !mentions(&sim, forward::TITLE),
        "the dialog closes once sent"
    );
}

#[test]
fn a_failed_forward_says_so_and_cancel_closes() {
    use gacast_ui::names::forward;
    let _guard = serial();
    let items = fixtures::action_messages();
    let (own, _) = ends(&items);
    let (ui, mut sim, _sink) = open_help(items);
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, names::FORWARD);
    click(&ui, &mut sim, Role::Button, "this-months-book");
    click(&ui, &mut sim, Role::Button, forward::SEND);
    ui.apply_event(Event::Forwarded {
        room: help(),
        item: own,
        to: fixtures::room_id("reading"),
        result: Err(Message::new("err.rate_limited")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, forward::FAILED));
    click(&ui, &mut sim, Role::Button, "Cancel");
    assert!(!mentions(&sim, forward::TITLE));
}

#[test]
fn pin_and_unpin_follow_the_pinned_list() {
    let _guard = serial();
    let items = fixtures::action_messages();
    let event = items[0]
        .event_id
        .clone()
        .expect("the first message is remote");
    let (ui, mut sim, sink) = open_help(items);
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    assert_eq!(count(&sim, names::UNPIN), 0);
    click(&ui, &mut sim, Role::Button, names::PIN);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::PinMessage {
            room: help(),
            event: event.clone(),
        })
    );
    ui.apply_event(Event::PinsChanged {
        room: help(),
        pins: vec![gacast_core::PinnedMessage {
            event: event.clone(),
            sender: Some("Alice".into()),
            sender_id: None,
            timestamp_ms: None,
            body: Some(gacast_core::TimelineBody::Text("pinned words".into())),
            thread_root: None,
        }],
    });
    settle(&ui, &mut sim);
    // One pin has its count and the toggle at the end of the line, as more pins have. Unpin
    // waits in the opened list.
    assert!(mentions(&sim, &gacast_ui::names::pins::count(1)));
    assert!(!mentions(
        &sim,
        &gacast_ui::names::pins::unpin("Alice: pinned words")
    ));
    assert!(mentions(&sim, gacast_ui::names::pins::SHOW_ALL));
    click(
        &ui,
        &mut sim,
        Role::Button,
        gacast_ui::names::pins::SHOW_ALL,
    );
    assert!(mentions(
        &sim,
        &gacast_ui::names::pins::unpin("Alice: pinned words")
    ));
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    click(&ui, &mut sim, Role::Button, names::UNPIN);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::UnpinMessage {
            room: help(),
            event
        })
    );
}

#[test]
fn pin_is_not_offered_without_the_power_to_pin() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_spaces();
    let mut rooms = fixtures::rooms();
    for room in &mut rooms {
        room.can_pin = false;
    }
    core.apply(Event::RoomsChanged(ListDiff::Reset(rooms)));
    let (ui, mut sim, _sink) = start(core);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Reset(fixtures::action_messages()),
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::ACTIONS);
    assert_eq!(count(&sim, names::FORWARD), 1);
    assert_eq!(count(&sim, names::PIN), 0);
}

#[test]
fn a_pin_that_is_not_loaded_is_loaded_then_shown() {
    use gacast_ui::names::pins;
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::action_messages());
    ui.apply_event(Event::PinsChanged {
        room: help(),
        pins: fixtures::pins(),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, &pins::count(3)));
    click(&ui, &mut sim, Role::Button, pins::SHOW_ALL);
    let old = gacast_core::EventId::new("$pin-old:example.org").unwrap();
    click(
        &ui,
        &mut sim,
        Role::Button,
        &pins::jump("Carol: Release checklist is in the wiki."),
    );
    assert_eq!(
        sink.commands().last(),
        Some(&Command::JumpToEvent {
            room: help(),
            event: old.clone(),
        })
    );
    assert!(mentions(&sim, pins::LOADING));
    ui.apply_event(Event::JumpLoaded {
        room: help(),
        event: old,
        result: Err(Message::new("err.message_not_found")),
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, pins::LOADING));
    assert!(mentions(
        &sim,
        "That message could not be found in the room's history."
    ));
}

#[test]
fn a_loaded_pin_scrolls_without_asking_the_server() {
    use gacast_ui::names::pins;
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::action_messages());
    ui.apply_event(Event::PinsChanged {
        room: help(),
        pins: fixtures::pins(),
    });
    settle(&ui, &mut sim);
    let before = sink.commands().len();
    click(
        &ui,
        &mut sim,
        Role::Button,
        &pins::jump("Bob: Thanks. I will tag it tonight."),
    );
    assert_eq!(
        sink.commands().len(),
        before,
        "a loaded message needs no load"
    );
}

#[test]
fn another_room_opens_its_pinned_bar_with_only_the_newest_pin() {
    use gacast_ui::names::pins;
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::action_messages());
    let show_pins = |ui: &Ui, sim: &mut Simulator| {
        ui.apply_event(Event::PinsChanged {
            room: help(),
            pins: fixtures::pins(),
        });
        settle(ui, sim);
    };
    show_pins(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, pins::SHOW_ALL);
    assert_eq!(count(&sim, pins::SHOW_LESS), 1);
    click(&ui, &mut sim, Role::Button, "general");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Reset(fixtures::action_messages()),
    });
    show_pins(&ui, &mut sim);
    assert_eq!(count(&sim, pins::SHOW_ALL), 1);
    assert_eq!(count(&sim, pins::SHOW_LESS), 0);
}

fn votes(sink: &RecordingSink) -> Vec<(TimelineId, String)> {
    sink.commands()
        .into_iter()
        .filter_map(|c| match c {
            Command::VotePoll { item, answer, .. } => Some((item, answer)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_click_on_an_answer_votes_for_it() {
    let _guard = serial();
    let poll = fixtures::poll_message(gacast_core::PollKind::Disclosed, false);
    let id = poll.id.clone();
    let (ui, mut sim, sink) = open_help(vec![poll]);
    click(&ui, &mut sim, Role::Button, "Thursday evening");
    assert_eq!(votes(&sink), vec![(id, "thu".to_owned())]);
    assert!(mentions(&sim, "Sending your vote…"));
}

#[test]
fn a_poll_in_a_thread_takes_a_vote_and_an_end() {
    let _guard = serial();
    let id = TimelineId::new("fixture-thread-poll");
    let poll = TimelineItem {
        id: id.clone(),
        own: true,
        ..fixtures::poll_message(gacast_core::PollKind::Disclosed, false)
    };
    let (ui, mut sim, sink) = open_thread(thread_with(vec![poll]));
    click(&ui, &mut sim, Role::Button, "Thursday evening");
    assert_eq!(votes(&sink), vec![(id.clone(), "thu".to_owned())]);
    assert!(mentions(&sim, "Sending your vote…"), "the thread shows it");
    ui.apply_event(Event::ItemOpFinished {
        room: help(),
        item: id.clone(),
        kind: ItemOpKind::Vote,
        error: None,
    });
    settle(&ui, &mut sim);
    // The first End poll asks; the End poll of the question ends it.
    click(&ui, &mut sim, Role::Button, gacast_ui::names::poll::END);
    assert!(
        mentions(&sim, gacast_ui::names::poll::KEEP_OPEN),
        "it asks first"
    );
    click(&ui, &mut sim, Role::Button, gacast_ui::names::poll::END);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::EndPoll {
            room: help(),
            item: id,
        })
    );
    assert!(mentions(&sim, "Ending poll…"));
}

/// The name of the control with keyboard focus.
fn focused_name(sim: &Simulator) -> Option<String> {
    sim.focused().and_then(|node| node.name)
}

/// Enter on a row's actions button opens the bar and the keyboard stays on that button,
/// now the bar's close; the arrows walk the bar, and Escape closes it with the keyboard
/// back on the button.
#[test]
fn the_keyboard_keeps_its_place_while_the_actions_open_and_close() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::action_messages());
    let first = sim
        .find(Role::Button, Some(names::ACTIONS))
        .expect("an actions button");
    sim.app_mut().focus(Some(first));
    sim.key(schnellui::UiKey::Enter);
    settle(&ui, &mut sim);
    assert_eq!(count(&sim, names::REPLY), 1, "the bar opened");
    // The menu takes the keyboard on its first entry, as a menu does.
    assert_eq!(focused_name(&sim).as_deref(), Some(names::COPY));

    sim.key(schnellui::UiKey::Escape);
    settle(&ui, &mut sim);
    assert_eq!(count(&sim, names::COPY), 0, "the menu closed");
    assert_eq!(focused_name(&sim).as_deref(), Some(names::ACTIONS));

    // The bar stays while the keyboard is in the row, and the arrows walk it.
    sim.key(schnellui::UiKey::Left {
        shift: false,
        ctrl: false,
    });
    settle(&ui, &mut sim);
    let walked = focused_name(&sim);
    assert!(
        walked.is_some() && walked.as_deref() != Some(names::ACTIONS),
        "{walked:?}"
    );
    assert_eq!(count(&sim, names::REPLY), 1, "the bar stays");
}

#[test]
fn a_sender_with_a_picture_shows_it_beside_their_messages() {
    let _guard = serial();
    let face = "mxc://synapse.test/bob-face";
    let mut items = fixtures::messages();
    for item in items.iter_mut().filter(|i| !i.own) {
        item.sender_avatar = Some(face.to_owned());
    }
    let (ui, mut sim, sink) = open_help(items);
    let images = |sim: &Simulator| {
        common::flatten(&sim.tree())
            .into_iter()
            .filter(|n| n.role == "image")
            .count()
    };
    let loads = |sink: &RecordingSink| {
        sink.commands()
            .iter()
            .filter(|c| matches!(c, Command::LoadAvatar { mxc } if mxc == face))
            .count()
    };
    assert_eq!(loads(&sink), 1);
    let before = images(&sim);
    ui.apply_event(Event::AvatarLoaded {
        mxc: face.to_owned(),
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&ui, &mut sim);
    assert!(images(&sim) > before);
    assert_eq!(loads(&sink), 1);
}

/// How many pictures, videos and other images named `name` show.
fn images(sim: &Simulator, name: &str) -> usize {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "image" && n.name.as_deref() == Some(name))
        .count()
}

/// Whether a dialog named `name` shows.
fn dialog_shows(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .any(|n| n.role == "dialog" && n.name.as_deref() == Some(name))
}

/// Clicks the button `name` inside the dialog `dialog` with the pointer, as one of the same name
/// under the scrim is found first by name.
fn click_in_dialog(ui: &Ui, sim: &mut Simulator, dialog: &str, name: &str) {
    let dialog = sim.find(Role::Dialog, Some(dialog)).expect("the dialog");
    let scene = sim.app().scene();
    let rect = scene
        .subtree_nodes(dialog)
        .into_iter()
        .find(|id| scene.a11y(*id).and_then(|a| a.name.as_deref()) == Some(name))
        .and_then(|id| scene.layout(id))
        .unwrap_or_else(|| panic!("no {name:?} in the dialog"))
        .rect;
    sim.click_at(schnellui::scene::Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    });
    settle(ui, sim);
}

/// The attachments with the picture's pixels loaded.
fn picture_loaded() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = open_help(fixtures::attachment_messages());
    ui.apply_event(Event::MediaLoaded {
        media: fixtures::picture_media(),
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

#[test]
fn a_picture_opens_bigger_and_close_or_escape_shuts_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = picture_loaded();
    let picture = "Picture sync-flow.png";
    assert_eq!(images(&sim, picture), 1);
    // A file has no picture to make bigger.
    assert_eq!(count(&sim, &names::enlarge("release-notes.pdf")), 0);
    // Nor has an own picture still on its way.
    assert_eq!(count(&sim, &names::enlarge("server-log.txt")), 0);

    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::enlarge("sync-flow.png"),
    );
    assert!(dialog_shows(&sim, "sync-flow.png"));
    // The viewer is modal: the reader has its picture, not the row's under the scrim.
    assert_eq!(images(&sim, picture), 1);

    click_in_dialog(
        &ui,
        &mut sim,
        "sync-flow.png",
        gacast_ui::names::viewer::CLOSE,
    );
    assert!(!dialog_shows(&sim, "sync-flow.png"));
    assert_eq!(images(&sim, picture), 1);

    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::enlarge("sync-flow.png"),
    );
    assert!(dialog_shows(&sim, "sync-flow.png"));
    sim.key(schnellui::UiKey::Escape);
    settle(&ui, &mut sim);
    assert!(!dialog_shows(&sim, "sync-flow.png"));
}

#[test]
fn a_spoiler_picture_or_video_stays_covered_until_clicked() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::spoiler_media_messages());
    for media in [fixtures::picture_media(), fixtures::video_poster_media()] {
        ui.apply_event(Event::MediaLoaded {
            media,
            result: Ok(fixtures::picture_pixels()),
        });
    }
    settle(&ui, &mut sim);
    let picture = "Picture sync-flow.png";
    let play = gacast_ui::names::film::PLAY_VIDEO;
    // Covered: no pixels, no Play, no Make bigger, and the viewer does not open for it.
    assert_eq!(images(&sim, picture), 0);
    assert_eq!(count(&sim, play), 0);
    assert_eq!(count(&sim, &names::enlarge("sync-flow.png")), 0);
    assert_eq!(count(&sim, &names::enlarge("harbour-walk.mp4")), 0);
    ui.enlarge_media(&TimelineId::new("spoiler-picture"));
    settle(&ui, &mut sim);
    assert!(!dialog_shows(&sim, "sync-flow.png"));
    // Saving it is no peek: Save stays.
    assert_eq!(count(&sim, &names::save("sync-flow.png")), 1);

    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::show_spoiler("sync-flow.png"),
    );
    assert_eq!(images(&sim, picture), 1);
    assert_eq!(count(&sim, &names::show_spoiler("sync-flow.png")), 0);
    // Only the picture: the video beside it stays covered.
    assert_eq!(count(&sim, &names::show_spoiler("harbour-walk.mp4")), 1);
    assert_eq!(count(&sim, play), 0);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::enlarge("sync-flow.png"),
    );
    assert!(dialog_shows(&sim, "sync-flow.png"));
    sim.key(schnellui::UiKey::Escape);
    settle(&ui, &mut sim);

    // Covered again, as a shown text spoiler is by a click.
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::cover_spoiler("sync-flow.png"),
    );
    assert_eq!(images(&sim, picture), 0);
    assert_eq!(count(&sim, &names::show_spoiler("sync-flow.png")), 1);

    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::show_spoiler("harbour-walk.mp4"),
    );
    assert_eq!(count(&sim, play), 1);
    assert_eq!(count(&sim, &names::enlarge("harbour-walk.mp4")), 1);
}

#[test]
fn the_viewer_draws_a_small_picture_at_its_own_size_in_the_middle() {
    let _guard = serial();
    let (ui, mut sim, _sink) = picture_loaded();
    let name = "Picture sync-flow.png";
    let scene = sim.app().scene();
    let row = sim
        .find(Role::Image, Some(name))
        .expect("the row's picture");
    let small = scene.layout(row).expect("laid out").rect.width;
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::enlarge("sync-flow.png"),
    );
    let dialog = sim
        .find(Role::Dialog, Some("sync-flow.png"))
        .expect("the viewer");
    let scene = sim.app().scene();
    let picture = scene
        .subtree_nodes(dialog)
        .into_iter()
        .find(|id| scene.a11y(*id).and_then(|a| a.name.as_deref()) == Some(name))
        .expect("the viewer's picture");
    let large = scene.layout(picture).expect("laid out").rect.width;
    // The row shows it at its own size already: the viewer does not scale it up to blur.
    assert!(
        (large - small).abs() < 1.0,
        "the viewer's picture is {large} wide, the row's {small}"
    );
    // It stands in the middle of the dialog.
    let (shown, frame) = (
        scene.composited_rect(picture),
        scene.composited_rect(dialog),
    );
    let off = (shown.x + shown.width / 2.0) - (frame.x + frame.width / 2.0);
    assert!(
        off.abs() < 1.0,
        "the picture {shown:?} is {off} off the dialog's middle {frame:?}"
    );
}

#[test]
fn a_picture_opens_bigger_from_the_more_menu() {
    let _guard = serial();
    let items = fixtures::attachment_messages();
    let id = items[1].id.clone();
    let (ui, mut sim, _sink) = open_help(items);
    ui.apply_event(Event::MediaLoaded {
        media: fixtures::picture_media(),
        result: Ok(fixtures::picture_pixels()),
    });
    ui.toggle_message_actions(&id);
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::ENLARGE);
    assert!(dialog_shows(&sim, "sync-flow.png"));
    // The menu went with the click.
    assert_eq!(count(&sim, names::ENLARGE), 0);
}

#[test]
fn a_picture_still_loading_opens_with_its_place_and_fills_in() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::attachment_messages());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::enlarge("sync-flow.png"),
    );
    assert!(dialog_shows(&sim, "sync-flow.png"));
    assert_eq!(images(&sim, "Picture sync-flow.png"), 0);
    ui.apply_event(Event::MediaLoaded {
        media: fixtures::picture_media(),
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&ui, &mut sim);
    assert_eq!(images(&sim, "Picture sync-flow.png"), 1);
}

#[test]
fn the_viewer_closes_when_its_message_leaves_the_timeline() {
    let _guard = serial();
    let (ui, mut sim, _sink) = picture_loaded();
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::enlarge("sync-flow.png"),
    );
    assert!(dialog_shows(&sim, "sync-flow.png"));
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Reset(fixtures::reply_messages()),
    });
    settle(&ui, &mut sim);
    assert!(!dialog_shows(&sim, "sync-flow.png"));
    // It stays shut when the picture comes back.
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Reset(fixtures::attachment_messages()),
    });
    settle(&ui, &mut sim);
    assert!(!dialog_shows(&sim, "sync-flow.png"));
}

#[test]
fn a_video_plays_in_the_viewer_and_on_in_its_row() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::video_messages());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::enlarge("harbour-walk.mp4"),
    );
    assert!(dialog_shows(&sim, "harbour-walk.mp4"));
    // The viewer is modal: its own Play over the picture is the one the reader has.
    assert_eq!(count(&sim, gacast_ui::names::film::PLAY_VIDEO), 1);

    sink.clear();
    click_in_dialog(
        &ui,
        &mut sim,
        "harbour-walk.mp4",
        gacast_ui::names::film::PLAY_VIDEO,
    );
    assert!(
        sink.commands().iter().any(
            |c| matches!(c, Command::StartVideo { media, .. } if *media == fixtures::video_media())
        ),
        "the viewer's Play plays the row's video: {:?}",
        sink.commands()
    );
    ui.apply_event(Event::AudioStarted {
        media: fixtures::video_media(),
        duration_ms: 32_000,
    });
    settle(&ui, &mut sim);
    // The clip the row plays is the viewer's: Pause and its frame are there.
    assert_eq!(count(&sim, gacast_ui::names::audio::PAUSE), 1);
    assert_eq!(images(&sim, "Video harbour-walk.mp4"), 1);
    assert!(dialog_shows(&sim, "harbour-walk.mp4"));
    // Closed, the row has the clip playing with its own Pause.
    click_in_dialog(
        &ui,
        &mut sim,
        "harbour-walk.mp4",
        gacast_ui::names::viewer::CLOSE,
    );
    assert_eq!(count(&sim, gacast_ui::names::audio::PAUSE), 1);
    assert!(!dialog_shows(&sim, "harbour-walk.mp4"));
}

/// One frame of the window as its host runs it: the updates, then the frame that builds what
/// they changed. No more: the host sleeps until something wakes it.
fn one_frame(ui: &Ui, sim: &mut Simulator) {
    ui.sync(sim.app_mut());
    sim.frame();
}

fn loads_of(sink: &RecordingSink, media: &gacast_core::MediaId) -> usize {
    sink.commands()
        .iter()
        .filter(|c| matches!(c, Command::LoadMedia { media: m, .. } if m == media))
        .count()
}

/// A picture that arrives in a new row, ours or anyone's, is asked for with the frame its
/// row wakes the window for. It waited for the next input before: the window sleeps between
/// events, and the row asked only with the frame after the one that built it.
#[test]
fn a_new_picture_row_wakes_the_window_to_load_its_picture() {
    use std::cell::Cell;
    use std::rc::Rc;
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::conversation());
    let wakes = Rc::new(Cell::new(0));
    ui.set_frame_wake({
        let wakes = wakes.clone();
        move || wakes.set(wakes.get() + 1)
    });
    let picture = fixtures::attachment_messages()
        .into_iter()
        .find(|i| matches!(i.body, gacast_core::TimelineBody::Image(_)))
        .expect("a picture message");
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::PushBack(picture),
    });
    one_frame(&ui, &mut sim);
    assert!(wakes.get() > 0, "the new row woke the window");
    // The frame the row woke the window for asks for the picture.
    one_frame(&ui, &mut sim);
    assert_eq!(loads_of(&sink, &fixtures::picture_media()), 1);
    // Once asked for, the row wakes nothing more.
    let woken = wakes.get();
    one_frame(&ui, &mut sim);
    one_frame(&ui, &mut sim);
    assert_eq!(wakes.get(), woken);
}

/// Our own picture whose upload finished: the message names the uploaded file now, and the
/// row shows the pixels it showed from this device's copy, with no fetch.
#[test]
fn an_own_picture_shows_on_when_its_upload_finishes() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::conversation());
    let local = gacast_core::MediaId::new("mxc://send-queue.localhost/fixture-sync-flow.png");
    let mut ours = fixtures::attachment_messages()
        .into_iter()
        .find(|i| matches!(i.body, gacast_core::TimelineBody::Image(_)))
        .expect("a picture message");
    ours.own = true;
    let with_media = |item: &TimelineItem, media: &gacast_core::MediaId| {
        let mut item = item.clone();
        if let gacast_core::TimelineBody::Image(a) = &mut item.body {
            a.media = Some(media.clone());
        }
        item
    };
    let at = fixtures::conversation().len();
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::PushBack(with_media(&ours, &local)),
    });
    settle(&ui, &mut sim);
    assert_eq!(loads_of(&sink, &local), 1);
    ui.apply_event(Event::MediaLoaded {
        media: local,
        result: Ok(fixtures::picture_pixels()),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Picture sync-flow.png"));
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Set {
            index: at,
            value: with_media(&ours, &fixtures::picture_media()),
        },
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, names::PICTURE_LOADING));
    assert!(mentions(&sim, "Picture sync-flow.png"));
    assert_eq!(loads_of(&sink, &fixtures::picture_media()), 0);
}

/// The English lines of the top of the timeline.
const LOADING_OLDER: &str = "Loading older messages…";
const OLDER_RETRY: &str = "Load older messages";
const ROOM_START: &str = "This is the beginning of the room.";

fn older_asks(sink: &RecordingSink) -> usize {
    sink.commands()
        .iter()
        .filter(|c| matches!(c, Command::LoadOlder { room } if *room == help()))
        .count()
}

/// Opens help with two messages and runs frames without answering the pages it asks for.
fn open_help_paging() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: help(),
        diff: ListDiff::Reset(vec![
            fixtures::message("bob", "Bob", "Did the sync fix land?", 8),
            fixtures::message("carol", "Carol", "Yes, this morning.", 14),
        ]),
    });
    for _ in 0..4 {
        one_frame(&ui, &mut sim);
    }
    (ui, sim, sink)
}

/// The first loaded message in view pages the history in, a page at a time, and the room's
/// start shows only once the server says nothing is older.
#[test]
fn the_first_message_in_view_loads_older_ones_until_the_room_starts() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help_paging();
    assert_eq!(older_asks(&sink), 1);
    assert!(mentions(&sim, LOADING_OLDER));
    assert!(!mentions(&sim, ROOM_START));
    // A page came in that showed nothing new: still at the top, the list asks for the next.
    ui.apply_event(Event::HistoryPaging {
        room: help(),
        paging: gacast_core::HistoryPaging::Idle,
    });
    for _ in 0..3 {
        one_frame(&ui, &mut sim);
    }
    assert_eq!(older_asks(&sink), 2);
    ui.apply_event(Event::HistoryPaging {
        room: help(),
        paging: gacast_core::HistoryPaging::Start,
    });
    for _ in 0..3 {
        one_frame(&ui, &mut sim);
    }
    assert!(mentions(&sim, ROOM_START));
    assert!(!mentions(&sim, LOADING_OLDER));
    assert_eq!(older_asks(&sink), 2, "nothing is older than the start");
}

#[test]
fn a_failed_page_of_older_messages_can_be_asked_for_again() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help_paging();
    ui.apply_event(Event::HistoryPaging {
        room: help(),
        paging: gacast_core::HistoryPaging::Failed(Message::new("err.rate_limited")),
    });
    for _ in 0..3 {
        one_frame(&ui, &mut sim);
    }
    assert!(!mentions(&sim, ROOM_START));
    // The failure stays: the timeline does not ask again by itself.
    assert_eq!(older_asks(&sink), 1);
    click(&ui, &mut sim, Role::Button, OLDER_RETRY);
    assert_eq!(older_asks(&sink), 2);
}
