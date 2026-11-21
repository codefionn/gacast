//! A list diff patches the retained list. It does not rebuild it.

mod common;

use common::{button_names, serial, settle, start};
use gacast_core::{Event, ListDiff};
use gacast_ui::{KeyedList, fixtures};
use schnellui::a11y::Role;

#[test]
fn spaces_diff_patches_the_sidebar_list() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let widget = |sim: &schnellui::testing::Simulator, name: &str| {
        sim.find(Role::Button, Some(name))
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let before = ["Rust Lang", "Book Club", "Matrix HQ", "Gardeners"].map(|n| widget(&sim, n));
    let stats = ui.server_stats();

    // Insert between Book Club and Matrix HQ.
    let hikers = fixtures::space("hike", "Hikers", None);
    let mut pins = fixtures::spaces();
    pins.push(hikers.clone());
    ui.apply_event(fixtures::pinned(&pins));
    ui.apply_event(Event::SpacesChanged(ListDiff::Insert {
        index: 2,
        value: hikers,
    }));
    settle(&ui, &mut sim);

    let after = ["Rust Lang", "Book Club", "Matrix HQ", "Gardeners"].map(|n| widget(&sim, n));
    assert_eq!(
        before, after,
        "rows that were not touched keep their widgets"
    );
    let names = button_names(&sim);
    let at = |n: &str| names.iter().position(|x| x == n).unwrap();
    assert!(
        at("Book Club") < at("Hikers") && at("Hikers") < at("Matrix HQ"),
        "{names:?}"
    );

    let now = ui.server_stats();
    assert_eq!(now.inserts, stats.inserts + 1);
    assert_eq!(
        now.replaces, stats.replaces,
        "no rebuild of the key sequence"
    );

    // Remove one.
    ui.apply_event(Event::SpacesChanged(ListDiff::Remove { index: 1 }));
    settle(&ui, &mut sim);
    assert!(sim.find(Role::Button, Some("Book Club")).is_err());
    assert_eq!(widget(&sim, "Rust Lang"), before[0]);
    assert_eq!(widget(&sim, "Gardeners"), before[3]);
    assert_eq!(ui.server_stats().removes, now.removes + 1);
    assert_eq!(ui.server_stats().replaces, stats.replaces);
}

#[test]
fn set_diff_refreshes_only_that_row() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let rust = sim.find(Role::Button, Some("Rust Lang")).expect("rust");
    let garden = sim.find(Role::Button, Some("Gardeners")).expect("garden");
    let stats = ui.server_stats();

    let renamed = fixtures::space("books", "Reading Circle", None);
    ui.apply_event(Event::SpacesChanged(ListDiff::Set {
        index: 1,
        value: renamed,
    }));
    settle(&ui, &mut sim);

    assert!(sim.find(Role::Button, Some("Reading Circle")).is_ok());
    assert!(sim.find(Role::Button, Some("Book Club")).is_err());
    assert_eq!(sim.find(Role::Button, Some("Rust Lang")).unwrap(), rust);
    assert_eq!(sim.find(Role::Button, Some("Gardeners")).unwrap(), garden);
    assert_eq!(ui.server_stats().refreshes, stats.refreshes + 1);
    assert_eq!(ui.server_stats().replaces, stats.replaces);
}

#[test]
fn every_diff_variant_matches_core_semantics() {
    let _guard = serial();
    let make = || KeyedList::new(10.0, |_, v: &u32| *v);
    let diffs: Vec<ListDiff<u32>> = vec![
        ListDiff::Append(vec![1, 2, 3]),
        ListDiff::PushFront(0),
        ListDiff::PushBack(4),
        ListDiff::Insert {
            index: 2,
            value: 10,
        },
        ListDiff::Set {
            index: 3,
            value: 11,
        },
        ListDiff::Remove { index: 0 },
        ListDiff::PopFront,
        ListDiff::PopBack,
        ListDiff::Insert {
            index: 99,
            value: 20,
        },
        ListDiff::Remove { index: 99 },
        ListDiff::Set {
            index: 99,
            value: 5,
        },
        ListDiff::Truncate { length: 2 },
        ListDiff::Reset(vec![7, 8, 9]),
        ListDiff::Clear,
    ];
    let list = make();
    let mut mirror: Vec<u32> = Vec::new();
    for diff in &diffs {
        diff.apply(&mut mirror);
        list.apply(diff);
        assert_eq!(list.values(), mirror, "after {diff:?}");
    }
}

#[test]
fn only_reset_and_clear_replace_keys() {
    let _guard = serial();
    let list = KeyedList::new(10.0, |_, v: &u32| *v);
    list.apply(&ListDiff::Append(vec![1, 2, 3]));
    list.apply(&ListDiff::PushBack(4));
    list.apply(&ListDiff::Insert { index: 1, value: 9 });
    list.apply(&ListDiff::Remove { index: 0 });
    list.apply(&ListDiff::Set { index: 0, value: 9 });
    assert_eq!(list.stats().replaces, 0);
    list.apply(&ListDiff::Reset(vec![1]));
    assert_eq!(list.stats().replaces, 1);
}

#[test]
fn duplicate_keys_update_instead_of_panicking() {
    let _guard = serial();
    let list = KeyedList::new(10.0, |_, v: &(u32, &'static str)| v.0);
    list.apply(&ListDiff::Append(vec![(1, "a"), (2, "b")]));
    list.apply(&ListDiff::PushBack((1, "again")));
    assert_eq!(list.values(), vec![(1, "again"), (2, "b")]);
    list.apply(&ListDiff::Reset(vec![(5, "x"), (5, "y")]));
    assert_eq!(list.values(), vec![(5, "y")]);
}

fn renamed_spaces() -> Vec<gacast_core::Space> {
    let mut spaces = fixtures::spaces();
    spaces[1] = fixtures::space("books", "Reading Circle", None);
    spaces
}

#[test]
fn clear_then_append_of_the_same_keys_in_one_frame_leaves_the_right_rows() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let replaces = ui.server_stats().replaces;
    ui.apply_event(Event::SpacesChanged(ListDiff::Clear));
    ui.apply_event(Event::SpacesChanged(ListDiff::Append(renamed_spaces())));
    settle(&ui, &mut sim);

    let names = button_names(&sim);
    for want in ["Rust Lang", "Reading Circle", "Matrix HQ", "Gardeners"] {
        assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
    }
    assert!(!names.iter().any(|n| n == "Book Club"), "{names:?}");
    assert_eq!(ui.server_stats().replaces, replaces + 1);
}

#[test]
fn remove_then_insert_of_the_same_key_in_one_frame_leaves_the_right_row() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.apply_event(Event::SpacesChanged(ListDiff::Remove { index: 1 }));
    ui.apply_event(Event::SpacesChanged(ListDiff::Insert {
        index: 1,
        value: fixtures::space("books", "Reading Circle", None),
    }));
    settle(&ui, &mut sim);

    let names = button_names(&sim);
    let at = |n: &str| names.iter().position(|x| x == n);
    assert!(at("Reading Circle").is_some(), "{names:?}");
    assert!(at("Book Club").is_none(), "{names:?}");
    assert!(at("Rust Lang") < at("Reading Circle") && at("Reading Circle") < at("Matrix HQ"));
}

#[test]
fn remove_insert_then_reset_in_one_frame_still_rebuilds_the_row() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.apply_event(Event::SpacesChanged(ListDiff::Remove { index: 1 }));
    ui.apply_event(Event::SpacesChanged(ListDiff::Insert {
        index: 1,
        value: fixtures::space("books", "Reading Circle", None),
    }));
    ui.apply_event(Event::SpacesChanged(ListDiff::Reset(renamed_spaces())));
    settle(&ui, &mut sim);
    let names = button_names(&sim);
    assert!(names.iter().any(|n| n == "Reading Circle"), "{names:?}");
    assert!(!names.iter().any(|n| n == "Book Club"), "{names:?}");
}
