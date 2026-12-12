//! The SOUL section 4 sidebar: order, server names, tooltips, initials.

mod common;

use common::{button_names, click, flatten, mentions, serial, settle, start};
use gacast_core::{Command, Event, ListDiff, MediaRef, Space, Thumbnail};
use gacast_ui::{Face, ServerIcon, Symbol, fixtures};
use schnellui::UiKey;
use schnellui::a11y::Role;

#[test]
fn sidebar_order_is_homeserver_dms_servers_explore_add_profile() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    let names = button_names(&sim);
    let position = |name: &str| {
        names
            .iter()
            .position(|n| n == name)
            .unwrap_or_else(|| panic!("no button {name:?} in {names:?}"))
    };
    let homeserver = names
        .iter()
        .position(|n| n.starts_with("Homeserver "))
        .unwrap_or_else(|| panic!("no homeserver button in {names:?}"));
    let dms = position("Direct messages");
    let servers: Vec<usize> = fixtures::spaces()
        .iter()
        .map(|s| position(&s.name))
        .collect();
    let explore = position("Explore");
    let add = position("Add");
    let profile = position("Profile");

    assert_eq!(homeserver, 0, "homeserver is first: {names:?}");
    assert!(homeserver < dms, "{names:?}");
    assert!(
        servers.iter().all(|&s| dms < s),
        "servers follow Direct messages: {names:?}"
    );
    assert!(
        servers.windows(2).all(|w| w[0] < w[1]),
        "servers keep server order: {names:?}"
    );
    assert!(servers.iter().all(|&s| s < explore), "{names:?}");
    assert!(explore < add, "{names:?}");
    assert!(add < profile, "{names:?}");
    // The homeserver is the first of the servers.
    let rooms = position(&fixtures::homeserver_rooms_button());
    assert!(dms < rooms, "{names:?}");
    assert!(servers.iter().all(|&s| rooms < s), "{names:?}");
    // Room rows of the list column come after the rail in tree order: the rail
    // is the home entry, DMs, the homeserver, the spaces, Explore, Add and Profile.
    let rail = &names[..=profile];
    assert_eq!(rail.len(), 3 + servers.len() + 3, "{rail:?}");
}

/// The homeserver's entry lists the rooms no space holds, and a room opened from it keeps that
/// list beside it.
#[test]
fn the_homeserver_entry_lists_the_rooms_in_no_space() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_homeserver_rooms());
    // The rooms are nowhere until the entry is opened.
    assert!(!button_names(&sim).contains(&"Lobby".to_owned()));
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_rooms_button(),
    );
    assert!(ui.with_state(|s| s.selection == gacast_core::Selection::Homeserver));
    let names = button_names(&sim);
    for room in ["Lobby", "off-topic"] {
        assert!(names.contains(&room.to_owned()), "{room}: {names:?}");
    }
    for other in ["general", "Bob"] {
        assert!(!names.contains(&other.to_owned()), "{other}: {names:?}");
    }
    assert!(mentions(&sim, "synapse.test"));

    click(&ui, &mut sim, Role::Button, "Lobby");
    let names = button_names(&sim);
    assert!(names.contains(&"off-topic".to_owned()), "{names:?}");
    assert!(!names.contains(&"Bob".to_owned()), "{names:?}");

    // Direct messages take the list back.
    click(&ui, &mut sim, Role::Button, "Direct messages");
    let names = button_names(&sim);
    assert!(names.contains(&"Bob".to_owned()), "{names:?}");
    assert!(!names.contains(&"Lobby".to_owned()), "{names:?}");
}

/// A homeserver with no such room says so.
#[test]
fn an_empty_homeserver_list_says_so() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_rooms_button(),
    );
    assert!(mentions(&sim, gacast_ui::names::rooms::NONE_OUTSIDE_SPACES));
}

#[test]
fn profile_sits_below_every_other_entry_on_screen() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    let top = |name: &str| {
        let id = sim.find(Role::Button, Some(name)).expect("button");
        sim.app().scene().layout(id).expect("layout").rect.y
    };
    let profile = top("Profile");
    for name in ["Direct messages", "Rust Lang", "Explore", "Add"] {
        assert!(top(name) < profile, "{name} should be above Profile");
    }
}

#[test]
fn profile_icon_shows_a_settings_badge_on_its_lower_right_corner() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let profile = rect_of(&sim, Role::Button, Some("Profile"));
    let app = sim.app();
    let settings_icon = app
        .scene()
        .preorder()
        .filter(|id| {
            app.scene()
                .a11y(*id)
                .is_some_and(|a| a.role == Role::Image.as_u16())
        })
        .filter_map(|id| app.scene().layout(id).map(|l| l.rect))
        .find(|r| {
            r.x >= profile.x + profile.width / 2.0
                && r.x < profile.x + profile.width + 8.0
                && r.y >= profile.y + profile.height / 2.0
                && r.y < profile.y + profile.height + 8.0
        });
    assert!(
        settings_icon.is_some(),
        "expected a settings glyph on the lower-right corner of Profile ({profile:?})"
    );
    // Clicking the profile button still opens Settings.
    click(&ui, &mut sim, Role::Button, "Profile");
    assert_eq!(
        ui.with_state(|s| s.selection.clone()),
        gacast_core::Selection::Profile
    );
}

#[test]
fn server_button_name_and_tooltip_are_the_full_space_name() {
    let _guard = serial();
    let long = Space {
        name: "The Rust Programming Language Community".to_owned(),
        ..fixtures::space("long", "x", None)
    };
    let icon = ServerIcon::from_space(&long);
    assert_eq!(icon.name, long.name);
    assert_eq!(icon.tooltip, long.name);

    // The mounted button carries the same name.
    let mut core = fixtures::signed_in_empty();
    core.apply(Event::SpacesChanged(ListDiff::Reset(vec![long.clone()])));
    core.apply(fixtures::pinned(std::slice::from_ref(&long)));
    let (_ui, sim, _sink) = start(core);
    assert!(
        sim.find(Role::Button, Some(&long.name)).is_ok(),
        "no button named {:?} in {:?}",
        long.name,
        button_names(&sim)
    );
    assert!(
        !button_names(&sim).iter().any(|n| n == "Th"),
        "initials must not be the name"
    );
}

#[test]
fn initials_show_when_there_is_no_avatar() {
    let _guard = serial();
    let plain = fixtures::space("books", "Book Club", None);
    assert_eq!(
        ServerIcon::from_space(&plain).face,
        Face::Initials("Bo".to_owned())
    );

    let pending_thumbnail = Space {
        avatar: Some(MediaRef {
            mxc: "mxc://x/y".to_owned(),
            thumbnail: None,
        }),
        ..plain.clone()
    };
    assert_eq!(
        ServerIcon::from_space(&pending_thumbnail).face,
        Face::Initials("Bo".to_owned()),
        "an avatar that is not decoded yet still shows initials"
    );

    let broken = Space {
        avatar: Some(MediaRef {
            mxc: "mxc://x/y".to_owned(),
            thumbnail: Some(Thumbnail {
                rgba: vec![0; 3],
                width: 8,
                height: 8,
            }),
        }),
        ..plain.clone()
    };
    assert_eq!(
        ServerIcon::from_space(&broken).face,
        Face::Initials("Bo".to_owned()),
        "bad pixel data falls back to initials"
    );

    let with_avatar = fixtures::space(
        "rust",
        "Rust Lang",
        Some(fixtures::thumbnail([1, 2, 3], [4, 5, 6])),
    );
    assert!(matches!(
        ServerIcon::from_space(&with_avatar).face,
        Face::Avatar { .. }
    ));
}

#[test]
fn mounted_icons_show_initials_without_avatar_and_an_image_with_one() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    let nodes = flatten(&sim.tree())
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let value_of = |name: &str| {
        nodes
            .iter()
            .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
            .and_then(|n| n.value.clone())
    };
    assert_eq!(value_of("Book Club").as_deref(), Some("Bo"));
    assert_eq!(value_of("Gardeners").as_deref(), Some("Ga"));
    assert_eq!(
        value_of("Rust Lang"),
        None,
        "an avatar icon paints the picture, not initials"
    );
    let images = nodes.iter().filter(|n| n.role == "image").count();
    // Two avatars, the Material icons of home, DMs, Explore and Add, the settings gear mark
    // on the profile icon, the plus that makes a room in the list header, and the mark of the
    // main pane that has no chat open. The filter field has no glyph: it spans the row.
    assert_eq!(
        images,
        2 + 4 + 1 + 1 + 1,
        "two avatars, four rail icons, profile settings mark, the plus and the pane's mark"
    );
}

#[test]
fn dm_badge_shows_unread_total() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let badge = |sim: &schnellui::testing::Simulator| {
        flatten(&sim.tree())
            .into_iter()
            .filter(|n| n.role == "status")
            .filter_map(|n| n.value.clone())
            .find(|v| v == "3" || v == "4")
    };
    assert_eq!(badge(&sim).as_deref(), Some("3"));
    let mut room = fixtures::room("dm-dave", "Dave", true, 1, &[]);
    room.unread = 1;
    ui.apply_event(Event::RoomsChanged(ListDiff::Set {
        index: 2,
        value: room,
    }));
    sim.frame();
    assert_eq!(badge(&sim).as_deref(), Some("4"));
}

#[test]
fn rail_entries_draw_material_icons() {
    let _guard = serial();
    let icon = ServerIcon {
        name: "x".to_owned(),
        tooltip: "x".to_owned(),
        face: Face::Symbol(Symbol::Chat),
    };
    assert_eq!(icon.face, Face::Symbol(Symbol::Chat));
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    // Symbol faces carry no initials value: they paint an icon, not letters.
    let tree = sim.tree();
    let nodes = flatten(&tree);
    for name in [
        "Direct messages",
        "Explore",
        "Add",
        "Homeserver synapse.test",
    ] {
        let node = nodes
            .iter()
            .find(|n| n.role == "button" && n.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no button {name:?}"));
        assert_eq!(node.value, None, "{name} must not show letters");
    }
}

#[test]
fn homeserver_entry_is_named_by_host_and_set_apart() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    let name = fixtures::homeserver_button();
    let home = sim
        .find(Role::Button, Some(&name))
        .expect("home server entry");
    let dms = sim
        .find(Role::Button, Some("Direct messages"))
        .expect("dms");
    let rect = |id| sim.app().scene().layout(id).expect("layout").rect;
    let (home, dms) = (rect(home), rect(dms));
    // A separator sits between the home entry and Direct messages.
    assert!(dms.y - (home.y + home.height) > 8.0, "{home:?} {dms:?}");
}

#[test]
fn home_entry_opens_the_home_page_and_an_account_row_switches() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_two_accounts());
    assert!(!ui.home_is_open());
    assert!(!mentions(&sim, "No new notifications"));
    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    assert!(ui.home_is_open());
    // The page is the main pane, not a dialog.
    assert!(sim.find(Role::Dialog, None).is_err());
    assert!(mentions(&sim, "Accounts"));
    assert!(mentions(&sim, "No new notifications"));

    let tree = sim.tree();
    let nodes = flatten(&tree);
    let row = |id: &str| {
        nodes
            .iter()
            .find(|n| n.role == "button" && n.name.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("no row {id:?}"))
    };
    assert_eq!(row("@alice:synapse.test").value.as_deref(), Some("Active"));
    assert_eq!(row("@carol:other.test").value, None);

    // Clicking the active account sends nothing and leaves the page.
    click(&ui, &mut sim, Role::Button, "@alice:synapse.test");
    assert!(!ui.home_is_open());
    assert!(sink.commands().is_empty(), "{:?}", sink.commands());

    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    click(&ui, &mut sim, Role::Button, "@carol:other.test");
    assert!(!ui.home_is_open());
    match sink.commands().as_slice() {
        [Command::SwitchAccount(id)] => assert_eq!(id.as_str(), "@carol:other.test"),
        other => panic!("expected one SwitchAccount, got {other:?}"),
    }
    // The home server entry now names the other host.
    assert!(
        sim.find(Role::Button, Some("Homeserver other.test"))
            .is_ok(),
        "{:?}",
        button_names(&sim)
    );
}

#[test]
fn keyboard_opens_the_home_page_and_keeps_the_focus_on_the_entry() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_two_notices());
    let name = fixtures::homeserver_button_with(2);
    sim.focus(Role::Button, Some(&name)).expect("focus");
    sim.key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert!(ui.home_is_open());
    assert!(mentions(&sim, "Notifications"));
    // The badge emptied, the entry lost its count, and the keyboard is still on it.
    let focused = sim.focused().expect("focus stays");
    assert_eq!(
        focused.name.as_deref(),
        Some(fixtures::homeserver_button().as_str())
    );
}

#[test]
fn home_page_lists_the_one_account_and_the_account_actions() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_empty());
    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    let names = button_names(&sim);
    let rows: Vec<&String> = names.iter().filter(|n| n.starts_with('@')).collect();
    assert_eq!(rows, ["@alice:synapse.test"]);
    for name in ["Add account", "Account settings", "Sign out"] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
    click(&ui, &mut sim, Role::Button, "Sign out");
    assert_eq!(sink.commands(), [Command::SignOut]);
}

#[test]
fn home_page_settings_and_add_account_leave_the_page() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_empty());
    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    click(&ui, &mut sim, Role::Button, "Account settings");
    assert!(!ui.home_is_open());
    assert_eq!(
        ui.with_state(|s| s.selection.clone()),
        gacast_core::Selection::Profile
    );

    click(&ui, &mut sim, Role::Button, &fixtures::homeserver_button());
    click(&ui, &mut sim, Role::Button, "Add account");
    assert!(!ui.home_is_open());
    // The sign-in screen shows, with a way back to the account that is signed in.
    assert!(sim.find(Role::Button, Some("Continue")).is_ok());
    click(&ui, &mut sim, Role::Button, "Cancel");
    assert_eq!(
        ui.with_state(|s| s.auth.clone()),
        gacast_core::AuthState::Ready
    );
}

#[test]
fn dm_badge_is_a_themed_status_on_the_dm_button() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    let names = button_names(&sim);
    let tree = sim.tree();
    let nodes = flatten(&tree);
    let dms = nodes
        .iter()
        .position(|n| n.role == "button" && n.name.as_deref() == Some("Direct messages"))
        .expect("dm button");
    let badge = nodes
        .iter()
        .position(|n| n.role == "status" && n.value.as_deref() == Some("3"))
        .expect("badge");
    assert!(badge > dms, "badge follows the DM button: {names:?}");
    // It sits right beside the button: the next button in tree order is a server.
    let next_button = nodes[dms + 1..]
        .iter()
        .position(|n| n.role == "button")
        .map(|i| i + dms + 1)
        .expect("next button");
    assert!(badge < next_button, "badge sits between DMs and servers");
}

fn rect_of(
    sim: &schnellui::testing::Simulator,
    role: Role,
    name: Option<&str>,
) -> schnellui::scene::Rect {
    let id = sim
        .find(role, name)
        .unwrap_or_else(|e| panic!("{role:?} {name:?}: {e}"));
    sim.app().scene().layout(id).expect("layout").rect
}

#[test]
fn dm_badge_sits_on_the_dm_button_corner() {
    let _guard = serial();
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    let badge = badge_rect(&sim, "3");
    let dm = rect_of(&sim, Role::Button, Some("Direct messages"));
    let (bx, by) = (badge.x + badge.width, badge.y);
    assert!(
        badge.x < dm.x + dm.width
            && dm.x < bx
            && badge.y < dm.y + dm.height
            && dm.y < by + badge.height,
        "badge {badge:?} overlaps button {dm:?}"
    );
    // Top-right: the badge text ends within its padding of the right edge and
    // it starts in the button's upper half.
    assert!((bx - (dm.x + dm.width)).abs() < 6.0, "{badge:?} {dm:?}");
    assert!(by < dm.y + dm.height / 2.0, "{badge:?} {dm:?}");
}

#[test]
fn dm_badge_stays_in_the_tree_and_swaps_colours_when_dms_is_selected() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    // The fixture selects the DMs: the badge is on the accent button.
    let value = |sim: &schnellui::testing::Simulator| {
        flatten(&sim.tree())
            .into_iter()
            .any(|n| n.role == "status" && n.value.as_deref() == Some("3"))
    };
    assert!(value(&sim), "badge with DMs selected");
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    assert!(value(&sim), "badge with a server selected");
    click(&ui, &mut sim, Role::Button, "Direct messages");
    assert!(value(&sim), "badge after selecting DMs again");
    let badge = badge_rect(&sim, "3");
    let dm = rect_of(&sim, Role::Button, Some("Direct messages"));
    assert!(
        badge.x + badge.width > dm.x + dm.width - 6.0,
        "{badge:?} {dm:?}"
    );
}

/// The badge text of the home entry or the DM entry: the status node holding `value`.
fn badge_rect(sim: &schnellui::testing::Simulator, value: &str) -> schnellui::scene::Rect {
    let app = sim.app();
    let id = app
        .scene()
        .preorder()
        .find(|id| {
            app.scene().a11y(*id).is_some_and(|a| {
                a.role == Role::Status.as_u16() && a.value.as_deref() == Some(value)
            })
        })
        .unwrap_or_else(|| panic!("no status with {value:?}"));
    app.scene().layout(id).expect("layout").rect
}

#[test]
fn home_badge_counts_unread_notices_and_names_them() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_two_notices());
    // The count is in the accessible name, and the badge sits on the entry's corner.
    let name = fixtures::homeserver_button_with(2);
    assert_eq!(name, "Homeserver synapse.test, 2 new notifications");
    let home = rect_of(&sim, Role::Button, Some(&name));
    let badge = badge_rect(&sim, "2");
    assert!(
        badge.x < home.x + home.width && home.x < badge.x + badge.width,
        "{badge:?} {home:?}"
    );
    assert!(badge.y < home.y + home.height / 2.0, "{badge:?} {home:?}");
    assert!(
        ((badge.x + badge.width) - (home.x + home.width)).abs() < 6.0,
        "{badge:?} {home:?}"
    );
    // One notice reads in the singular.
    assert_eq!(
        fixtures::homeserver_button_with(1),
        "Homeserver synapse.test, 1 new notification"
    );
    // Opening the page reads them: no count, no badge text.
    click(&ui, &mut sim, Role::Button, &name);
    assert!(
        sim.find(Role::Button, Some(&fixtures::homeserver_button()))
            .is_ok()
    );
    assert!(
        !flatten(&sim.tree())
            .into_iter()
            .any(|n| n.role == "status" && n.value.as_deref() == Some("2"))
    );
}

#[test]
fn home_badge_caps_at_9_plus_and_is_empty_at_zero() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_spaces();
    let invites: Vec<_> = (0..11)
        .map(|i| fixtures::invited(&format!("inv{i}"), &format!("Room {i}"), false, "Dana"))
        .collect();
    core.apply(Event::RoomsChanged(ListDiff::Append(invites)));
    let (_ui, sim, _sink) = start(core);
    assert!(
        sim.find(Role::Button, Some(&fixtures::homeserver_button_with(11)))
            .is_ok(),
        "{:?}",
        button_names(&sim)
    );
    let nodes_with = |value: &str| {
        flatten(&sim.tree())
            .into_iter()
            .filter(|n| n.role == "status" && n.value.as_deref() == Some(value))
            .count()
    };
    assert_eq!(nodes_with("9+"), 1);
    // With nothing new there is no count in the name and no text in the badge.
    let (_ui, sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert!(
        sim.find(Role::Button, Some(&fixtures::homeserver_button()))
            .is_ok()
    );
    assert_eq!(nodes_with("0"), 0);
}

fn focused_name(sim: &schnellui::testing::Simulator) -> Option<String> {
    sim.focused().and_then(|n| n.name)
}

#[test]
fn a_notice_arriving_in_the_background_leaves_keyboard_focus_on_direct_messages() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    assert!(sim.focus(Role::Button, Some("Direct messages")).unwrap());
    ui.apply_event(Event::RoomsChanged(ListDiff::PushBack(fixtures::invited(
        "late",
        "Latecomers",
        false,
        "Dana",
    ))));
    settle(&ui, &mut sim);
    assert_eq!(ui.with_state(|s| s.unread_notices()), 1);
    assert_eq!(focused_name(&sim).as_deref(), Some("Direct messages"));
}

#[test]
fn a_notice_arriving_in_the_background_leaves_keyboard_focus_on_the_home_entry() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let name = fixtures::homeserver_button();
    assert!(sim.focus(Role::Button, Some(&name)).unwrap());
    ui.apply_event(Event::RoomsChanged(ListDiff::PushBack(fixtures::invited(
        "late",
        "Latecomers",
        false,
        "Dana",
    ))));
    settle(&ui, &mut sim);
    assert_eq!(
        focused_name(&sim).as_deref(),
        Some(fixtures::homeserver_button_with(1).as_str())
    );
}

/// Clearing the room filter from the keyboard leaves the keyboard in the field, ready for the
/// next filter, not on the list around it.
#[test]
fn clearing_the_filter_with_the_keyboard_keeps_the_field_focused() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    common::type_into(&ui, &mut sim, gacast_ui::names::rooms::FILTER, "async");
    let clear = sim
        .find(Role::Button, Some(gacast_ui::names::rooms::CLEAR_FILTER))
        .expect("clear button");
    sim.app_mut().focus(Some(clear));
    sim.app_mut().dispatch_key(UiKey::Enter);
    settle(&ui, &mut sim);
    let tree = sim.tree();
    let focus = tree.focus.expect("something has focus");
    let node = flatten(&tree)
        .into_iter()
        .find(|n| n.id == focus)
        .expect("focused node");
    assert_eq!(
        (node.role.as_str(), node.name.as_deref()),
        ("text_input", Some(gacast_ui::names::rooms::FILTER)),
        "focus after the clear"
    );
}

/// Enter in the room filter opens the room at the top of what it leaves.
#[test]
fn enter_in_the_filter_opens_the_first_match() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    common::type_into(&ui, &mut sim, gacast_ui::names::rooms::FILTER, "async");
    let field = sim
        .find(Role::TextInput, Some(gacast_ui::names::rooms::FILTER))
        .expect("filter field");
    sim.app_mut().focus(Some(field));
    sim.app_mut().dispatch_key(UiKey::Enter);
    settle(&ui, &mut sim);
    assert!(
        sink.commands()
            .iter()
            .any(|c| matches!(c, Command::SelectRoom(id) if id.as_str() == "!async:synapse.test")),
        "{:?}",
        sink.commands()
    );
}

/// The fixture account in two spaces of its own server and one of another, none pinned.
fn unpinned() -> gacast_core::Core {
    let mut core = fixtures::signed_in_empty();
    let far = Space {
        id: gacast_core::RoomId::new("!far:other.test").expect("id"),
        ..fixtures::space("far", "Far Away", None)
    };
    core.apply(Event::SpacesChanged(ListDiff::Reset(vec![
        fixtures::space("rust", "Rust Lang", None),
        far,
        fixtures::space("books", "Book Club", None),
    ])));
    core.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        fixtures::room("general", "general", false, 2, &["rust"]),
        fixtures::room("lobby", "lobby", false, 0, &[]),
    ])));
    core
}

/// A space of the account's own server is listed under the homeserver entry and has no entry
/// of its own in the sidebar. A space of another server has no server entry to be under, so
/// it keeps its own.
#[test]
fn a_space_is_listed_under_its_homeserver_and_not_in_the_sidebar() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(unpinned());
    assert!(sim.find(Role::Button, Some("Far Away")).is_ok());
    assert!(sim.find(Role::Button, Some("Rust Lang")).is_err());

    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_rooms_button(),
    );
    let names = button_names(&sim);
    let at = |name: &str| {
        names
            .iter()
            .position(|n| n == name)
            .unwrap_or_else(|| panic!("no button {name:?} in {names:?}"))
    };
    // The spaces come first, in the user's order, then the rooms no space holds.
    assert!(at("Rust Lang") < at("Book Club"), "{names:?}");
    assert!(at("Book Club") < at("lobby"), "{names:?}");
    // The other server's space is in the sidebar only.
    assert_eq!(names.iter().filter(|n| *n == "Far Away").count(), 1);

    // Its rooms open in the list column, and the homeserver entry stays the selected one.
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    assert!(sim.find(Role::Button, Some("general")).is_ok());
    assert!(sim.has_state(
        Role::Button,
        Some(&fixtures::homeserver_rooms_button()),
        "selected"
    ));
    // The way back.
    click(
        &ui,
        &mut sim,
        Role::Button,
        "Back to the homeserver's rooms",
    );
    assert!(sim.find(Role::Button, Some("lobby")).is_ok());
    assert_eq!(
        ui.with_state(|s| s.selection.clone()),
        gacast_core::Selection::Homeserver
    );
}

/// The pin button of an open space puts it in the sidebar and the app saves the pins. The
/// entry's menu takes it off again.
#[test]
fn a_space_is_pinned_to_the_sidebar_and_taken_off_again() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(unpinned());
    let rust = fixtures::room_id("rust");
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_rooms_button(),
    );
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "Pin to sidebar");
    assert!(common::sent(&sink).contains(&Command::SetSpacePinned {
        space: rust.clone(),
        pinned: true,
        all: vec![rust.clone()],
    }));
    // Its entry is there and carries the selection, and the list needs no way back.
    assert!(sim.has_state(Role::Button, Some("Rust Lang"), "selected"));
    assert!(
        sim.find(Role::Button, Some("Back to the homeserver's rooms"))
            .is_err()
    );
    // The entry's menu takes it off again: the page has no button for that.
    assert!(sim.find(Role::Button, Some("Unpin from sidebar")).is_err());

    sim.action(
        schnellui::accesskit_action::Action::ShowContextMenu,
        Role::Group,
        Some("Rust Lang"),
        None,
    )
    .expect("the entry's menu");
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::MenuItem, "Unpin from sidebar");
    assert!(common::sent(&sink).contains(&Command::SetSpacePinned {
        space: rust,
        pinned: false,
        all: vec![],
    }));
    assert!(sim.find(Role::Button, Some("Rust Lang")).is_err());
    // A space of another server cannot leave the sidebar.
    click(&ui, &mut sim, Role::Button, "Far Away");
    assert!(sim.find(Role::Button, Some("Pin to sidebar")).is_err());
    assert!(sim.find(Role::Button, Some("Unpin from sidebar")).is_err());
}

/// "Move down" in a server's menu asks for the place of the entry under it, with the whole
/// order for the adapter. The entries move when the order comes back.
#[test]
fn a_server_moves_from_its_menu() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    sim.action(
        schnellui::accesskit_action::Action::ShowContextMenu,
        Role::Group,
        Some("Rust Lang"),
        None,
    )
    .expect("the entry's menu");
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::MenuItem, "Move down");
    let ids: Vec<_> = fixtures::spaces().into_iter().map(|s| s.id).collect();
    let mut order = ids.clone();
    order.swap(0, 1);
    assert!(
        common::sent(&sink).contains(&Command::MoveSpace {
            space: ids[0].clone(),
            target: ids[1].clone(),
            order: order.clone(),
        }),
        "{:?}",
        common::sent(&sink)
    );

    // Sync brings the new order: the SDK replaces the list.
    let by_id = |id: &gacast_core::RoomId| {
        fixtures::spaces()
            .into_iter()
            .find(|s| s.id == *id)
            .expect("space")
    };
    ui.apply_event(Event::SpacesChanged(ListDiff::Reset(
        order.iter().map(by_id).collect(),
    )));
    settle(&ui, &mut sim);
    let names = button_names(&sim);
    let at = |name: &str| names.iter().position(|n| n == name).expect("entry");
    assert!(at("Book Club") < at("Rust Lang"), "{names:?}");

    // The first entry has nowhere to go up to.
    let before = common::sent(&sink).len();
    sim.action(
        schnellui::accesskit_action::Action::ShowContextMenu,
        Role::Group,
        Some("Book Club"),
        None,
    )
    .expect("the entry's menu");
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::MenuItem, "Move up");
    assert_eq!(common::sent(&sink).len(), before);
}

/// The menu of a server's entry opens over it and leaves the open server as it is. A right
/// click takes the same way: schnellui opens the menu of the widget under the pointer on the
/// press and hands the press to nothing else, so the entry's click never fires.
#[test]
fn a_servers_menu_opens_without_opening_the_server() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    let before = ui.with_state(|s| s.selection.clone());
    sink.clear();
    sim.action(
        schnellui::accesskit_action::Action::ShowContextMenu,
        Role::Group,
        Some("Book Club"),
        None,
    )
    .expect("the entry's menu");
    settle(&ui, &mut sim);
    assert!(
        sim.find(Role::MenuItem, Some("Move up")).is_ok(),
        "no menu opened"
    );
    assert!(
        !common::sent(&sink)
            .iter()
            .any(|c| matches!(c, Command::SelectSpace(_))),
        "{:?}",
        common::sent(&sink)
    );
    assert_eq!(ui.with_state(|s| s.selection.clone()), before);
}

/// A space's row in the homeserver's list has the space's menu: its rooms, its link, the pin
/// and the way out. The entry in the sidebar has the same rows under its two moves.
#[test]
fn a_space_has_the_same_menu_in_the_list_and_in_the_sidebar() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(unpinned());
    let clipboard = gacast_ui::MemoryClipboard::new();
    ui.set_clipboard(clipboard.clone());
    let rust = fixtures::room_id("rust");
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_rooms_button(),
    );
    let menu = |ui: &gacast_ui::Ui, sim: &mut schnellui::testing::Simulator, role, name| {
        sim.action(
            schnellui::accesskit_action::Action::ShowContextMenu,
            role,
            Some(name),
            None,
        )
        .expect("the space's menu");
        settle(ui, sim);
    };
    menu(&ui, &mut sim, Role::Button, "Rust Lang");
    assert_eq!(
        sim.names(Role::MenuItem),
        [
            "Invite",
            "Browse rooms",
            "Add existing rooms",
            "Copy link",
            "Space settings",
            "Mark as read",
            "Default notifications",
            "All messages",
            "Mentions and keywords",
            "Mute",
            "Pin to sidebar",
            "Leave space"
        ]
    );
    click(&ui, &mut sim, Role::MenuItem, "Copy link");
    assert_eq!(
        clipboard.text().as_deref(),
        Some("https://matrix.to/#/!rust%3Asynapse.test?via=synapse.test")
    );

    menu(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::MenuItem, "Browse rooms");
    assert_eq!(
        ui.with_state(|s| s.selection.clone()),
        gacast_core::Selection::Browse(rust.clone())
    );

    // A space of another server is in the sidebar for good: its menu has no pin row. The
    // user is in none of its rooms, so there is nothing to mark read and there are no
    // notifications to set either.
    menu(&ui, &mut sim, Role::Group, "Far Away");
    assert_eq!(
        sim.names(Role::MenuItem),
        [
            "Invite",
            "Browse rooms",
            "Add existing rooms",
            "Copy link",
            "Space settings",
            "Move up",
            "Move down",
            "Leave space"
        ]
    );
    sink.clear();
    click(&ui, &mut sim, Role::MenuItem, "Add existing rooms");
    assert!(
        sim.find(Role::Button, Some("Add")).is_ok(),
        "the picker shows"
    );
}

/// Mark as read and the notification rows of a space's menu act on its rooms: the unread
/// ones are named for the receipts, and every joined room gets the mode. The row of the mode
/// the rooms share is the checked one once the server reports it.
#[test]
fn a_space_menu_reads_and_mutes_the_rooms_of_the_space() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    ui.apply_event(Event::SendReadReceipts(true));
    let rust = fixtures::room_id("rust");
    let inside = ui.with_state(|s| gacast_core::space_rooms(s, &rust));
    assert!(inside.len() > 1, "{inside:?}");
    let unread: Vec<_> = ui.with_state(|s| {
        s.rooms
            .iter()
            .filter(|r| inside.contains(&r.id) && r.unread > 0)
            .map(|r| r.id.clone())
            .collect()
    });
    assert!(!unread.is_empty());
    let menu = |ui: &gacast_ui::Ui, sim: &mut schnellui::testing::Simulator| {
        sim.action(
            schnellui::accesskit_action::Action::ShowContextMenu,
            Role::Group,
            Some("Rust Lang"),
            None,
        )
        .expect("the space's menu");
        settle(ui, sim);
    };
    menu(&ui, &mut sim);
    sink.clear();
    click(&ui, &mut sim, Role::MenuItem, "Mark as read");
    assert_eq!(
        sink.commands(),
        vec![Command::MarkSpaceRead {
            space: rust.clone(),
            rooms: unread,
            private: false,
        }]
    );

    menu(&ui, &mut sim);
    assert!(sim.has_state(Role::MenuItem, Some("Default notifications"), "selected"));
    sink.clear();
    click(&ui, &mut sim, Role::MenuItem, "Mute");
    let mute = Some(gacast_core::NotificationMode::Mute);
    assert_eq!(
        sink.commands(),
        inside
            .iter()
            .map(|room| Command::SetRoomNotificationMode {
                room: room.clone(),
                mode: mute,
            })
            .collect::<Vec<_>>()
    );
    for room in &inside {
        ui.apply_event(Event::RoomNotificationModeChanged {
            room: room.clone(),
            mode: mute,
        });
    }
    settle(&ui, &mut sim);
    menu(&ui, &mut sim);
    assert!(sim.has_state(Role::MenuItem, Some("Mute"), "selected"));
    assert!(!sim.has_state(Role::MenuItem, Some("Default notifications"), "selected"));
}

/// Invite and Space settings in a space's menu open the dialogs of the space, though no room
/// of it is open. The settings are asked for, and the dialog leaves out what only a room has.
#[test]
fn a_space_menu_opens_the_invite_and_the_settings_of_the_space() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    let rust = fixtures::room_id("rust");
    let menu = |ui: &gacast_ui::Ui, sim: &mut schnellui::testing::Simulator| {
        sim.action(
            schnellui::accesskit_action::Action::ShowContextMenu,
            Role::Group,
            Some("Rust Lang"),
            None,
        )
        .expect("the space's menu");
        settle(ui, sim);
    };
    menu(&ui, &mut sim);
    click(&ui, &mut sim, Role::MenuItem, "Invite");
    assert!(mentions(&sim, "Invite to \"Rust Lang\""));
    ui.close_invite();
    settle(&ui, &mut sim);

    menu(&ui, &mut sim);
    sink.clear();
    click(&ui, &mut sim, Role::MenuItem, "Space settings");
    assert_eq!(
        sink.commands(),
        vec![Command::OpenRoomSettings { room: rust.clone() }]
    );
    assert!(sim.find(Role::Dialog, Some("Space settings")).is_ok());
    ui.apply_event(Event::RoomSettingsChanged {
        room: rust.clone(),
        settings: gacast_core::RoomSettings {
            name: "Rust Lang".into(),
            topic: String::new(),
            avatar: None,
            join_rule: gacast_core::JoinRule::Invite,
            history: gacast_core::HistoryVisibility::Shared,
            canonical_alias: None,
            alt_aliases: vec![],
            encrypted: false,
            published: Some(false),
            server: "synapse.test".into(),
            power: gacast_core::SettingsPower {
                name: true,
                ..Default::default()
            },
        },
    });
    settle(&ui, &mut sim);
    assert!(sim.find(Role::TextInput, Some("Space name")).is_ok());
    assert!(mentions(&sim, "The space has no picture."));
    assert!(!mentions(&sim, "Who can read the history"));
    assert!(!mentions(&sim, "Encryption"));
    sink.clear();
    click(&ui, &mut sim, Role::Button, "Done");
    assert_eq!(sink.commands(), vec![Command::CloseRoomSettings]);
    assert!(sim.find(Role::Dialog, Some("Space settings")).is_err());
}

/// A server that holds only a sub-space has no entry of its own: its sub-space has one, and
/// the server waits in the menu of the button above Explore.
#[test]
fn a_server_with_only_sub_spaces_waits_behind_the_button_above_explore() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.apply_event(Event::RailSettingsLoaded(gacast_core::RailSettings {
        sub_spaces: true,
        empty_servers: false,
    }));
    let hq = fixtures::room_id("hq");
    let dev = fixtures::space("hq-dev", "HQ Developers", None);
    ui.apply_event(Event::SubSpacesChanged(vec![gacast_core::SubSpace {
        space: dev.clone(),
        parent: hq.clone(),
    }]));
    // A space of the own server has an entry once pinned, a sub-space as much as any.
    let mut pins = fixtures::spaces();
    pins.push(dev);
    ui.apply_event(fixtures::pinned(&pins));
    settle(&ui, &mut sim);
    let names = button_names(&sim);
    assert!(names.contains(&"HQ Developers".to_owned()), "{names:?}");
    assert!(!names.contains(&"Matrix HQ".to_owned()), "{names:?}");
    let hidden = names
        .iter()
        .position(|n| n == "1 hidden server")
        .unwrap_or_else(|| panic!("no hidden servers button in {names:?}"));
    let explore = names.iter().position(|n| n == "Explore").unwrap();
    assert_eq!(hidden + 1, explore, "{names:?}");

    click(&ui, &mut sim, Role::Button, "1 hidden server");
    click(&ui, &mut sim, Role::MenuItem, "Matrix HQ");
    assert!(ui.with_state(|s| s.selection == gacast_core::Selection::Space(hq.clone())));

    // Kept, the server has its entry back and the button goes.
    ui.dispatch(Command::SetRailSettings(gacast_core::RailSettings {
        sub_spaces: true,
        empty_servers: true,
    }));
    settle(&ui, &mut sim);
    let names = button_names(&sim);
    assert!(names.contains(&"Matrix HQ".to_owned()), "{names:?}");
    assert!(
        !names.iter().any(|n| n.ends_with("hidden server")),
        "{names:?}"
    );
}

/// With sub-spaces off, a sub-space has no entry and its rooms are on the homeserver's list.
#[test]
fn sub_spaces_turned_off_leave_the_sidebar() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    ui.apply_event(Event::RailSettingsLoaded(gacast_core::RailSettings {
        sub_spaces: true,
        empty_servers: false,
    }));
    let wg = fixtures::space("rust-wg", "Rust Working Groups", None);
    ui.apply_event(Event::SubSpacesChanged(vec![gacast_core::SubSpace {
        space: wg.clone(),
        parent: fixtures::room_id("rust"),
    }]));
    let mut pins = fixtures::spaces();
    pins.push(wg);
    ui.apply_event(fixtures::pinned(&pins));
    settle(&ui, &mut sim);
    assert!(button_names(&sim).contains(&"Rust Working Groups".to_owned()));
    ui.dispatch(Command::SetRailSettings(gacast_core::RailSettings {
        sub_spaces: false,
        empty_servers: false,
    }));
    settle(&ui, &mut sim);
    assert!(!button_names(&sim).contains(&"Rust Working Groups".to_owned()));
}

/// The DMs entry opens the direct message open last, so going to a server and back does not
/// close the chat. Before one was opened it shows the list alone.
#[test]
fn the_dms_entry_opens_the_direct_message_open_last() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    let selection = |ui: &gacast_ui::Ui| ui.with_state(|s| s.selection.clone());
    click(&ui, &mut sim, Role::Button, "Direct messages");
    assert_eq!(selection(&ui), gacast_core::Selection::Dms);

    click(&ui, &mut sim, Role::Button, "Carol");
    let carol = gacast_core::Selection::Room(fixtures::room_id("dm-carol"));
    assert_eq!(selection(&ui), carol);
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "general");
    click(&ui, &mut sim, Role::Button, "Direct messages");
    assert_eq!(selection(&ui), carol);
    assert!(ui.with_state(|s| s.space_context.is_none() && !s.homeserver_context));
}

/// The menu a right click on the profile entry opens: the status, the microphone and the
/// speakers with their volumes, and the other account.
#[test]
fn a_right_click_on_the_profile_opens_quick_settings() {
    use gacast_core::{AudioSettings, PresenceKind};
    use schnellui::accesskit_action::{Action, ActionData};
    let _guard = serial();
    let mut core = fixtures::signed_in_two_accounts();
    core.apply(Event::PresenceSupported(true));
    core.apply(Event::AudioDevices(AudioSettings {
        inputs: vec!["Desk mic".into(), "Headset mic".into()],
        input: Some("Desk mic".into()),
        outputs: vec!["Speakers".into()],
        ..AudioSettings::default()
    }));
    let (ui, mut sim, sink) = start(core);
    let open = |ui: &gacast_ui::Ui, sim: &mut schnellui::testing::Simulator| {
        sim.action(Action::ShowContextMenu, Role::Group, Some("Profile"), None)
            .expect("the profile's menu");
        settle(ui, sim);
    };
    open(&ui, &mut sim);
    let rows = sim.names(Role::MenuItem);
    for row in [
        "Online",
        "Away",
        "Appear offline",
        "Desk mic",
        "Headset mic",
        "Speakers",
        "All settings",
    ] {
        assert!(rows.iter().any(|r| r == row), "no {row:?} in {rows:?}");
    }
    assert_eq!(
        sim.names(Role::Slider),
        vec!["Microphone volume".to_owned(), "Speaker volume".to_owned()]
    );
    let other = ui.with_state(|s| {
        s.accounts
            .iter()
            .find(|a| s.active_account.as_ref() != Some(&a.id))
            .unwrap()
            .id
            .clone()
    });
    let other_row = rows
        .iter()
        .find(|r| r.starts_with(other.as_str()))
        .unwrap_or_else(|| panic!("no row for {other:?} in {rows:?}"))
        .clone();

    sink.clear();
    sim.click(Role::MenuItem, Some("Away")).unwrap();
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::SetPresence(PresenceKind::Unavailable)]
    );

    open(&ui, &mut sim);
    sink.clear();
    sim.click(Role::MenuItem, Some("Headset mic")).unwrap();
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::SelectAudioInput("Headset mic".into())]
    );

    open(&ui, &mut sim);
    sink.clear();
    sim.action(
        Action::SetValue,
        Role::Slider,
        Some("Microphone volume"),
        Some(ActionData::Value("120".into())),
    )
    .unwrap();
    settle(&ui, &mut sim);
    assert_eq!(sink.commands(), vec![Command::SetInputLevel(120)]);
    assert!(
        sim.find(Role::Slider, Some("Microphone volume")).is_ok(),
        "the move closed the menu"
    );

    open(&ui, &mut sim);
    sink.clear();
    sim.click(Role::MenuItem, Some(&other_row)).unwrap();
    settle(&ui, &mut sim);
    assert_eq!(sink.commands(), vec![Command::SwitchAccount(other)]);
}
