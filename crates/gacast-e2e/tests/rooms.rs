//! Room and space management through the built app, against the testbed's homeservers. Each
//! test drives the app through its accessibility tree and checks what the other person sees.
//!
//! Every test runs on Synapse and Conduit through `server_matrix!`, with no capability
//! exclusion: knocking, tags, room upgrades, `/hierarchy`, `m.space.child`, power levels and
//! moderation are in the spec and both servers implement them.
//!
//! - `alice_kicks_bans_and_unbans_from_the_member_menu`: Alice (admin) kicks Carol with a
//!   reason, bans Dave and unbans him. Bob, a plain member, gets no moderation menu and reads
//!   the reason in the kick notice. The room leaves Carol's list, and her home page has a
//!   notice that Alice removed her, with the reason. The notice comes from her own member
//!   event, so it does not depend on the server sending the kick in the timeline.
//! - `alice_makes_bob_a_moderator`: the power levels editor from Bob's person panel. Both see
//!   "Moderator" in Bob's member row.
//! - `bob_knocks_from_explore_and_alice_lets_him_in`: Bob asks to join a knock room from
//!   Explore with a reason, Alice approves it from Requests to join, Bob accepts the invite.
//! - `alice_renames_the_room_and_sets_its_topic`: the Room settings dialog; Bob sees both.
//! - `bob_browses_a_space_and_joins_a_room`: Browse rooms of a space and Join on one row.
//! - `alice_adds_an_existing_room_to_her_space`: the Add existing rooms picker; the room shows
//!   in the space's list for Bob.
//! - `alice_reads_and_renames_her_space_from_its_menu`: the menu of a space's row. Mark as
//!   read clears the unread count of a room of the space that was never opened, and Space
//!   settings renames the space, which nothing but the dialog watches.
//! - `alice_marks_a_room_favourite`: the row menu's Favourite moves the room to the top of the
//!   list and puts the tag in its accessible value.
//! - `bob_follows_an_upgraded_room`: the room is upgraded through the upgrade endpoint, since
//!   the app has no upgrade button. Bob joins the new room from the banner, the old room
//!   leaves his list, and the new room leads back to the old one.
//!
//! The rooms each test starts from are made with bare SDK clients, so only the flow under test
//! goes through the app.

#[path = "support/rooms.rs"]
mod support;

use gacast_core::Membership;
use gacast_testbed::{ServerKind, Testbed};
use gacast_ui::names::{
    hierarchy, knock, members, moderation, power, room_settings, rooms, space_children, tombstone,
};
use schnellui::a11y::{A11yTreeDump, Role};
use support::*;

fn testbed(rt: &tokio::runtime::Runtime, server: ServerKind) -> Testbed {
    rt.block_on(Testbed::start(Testbed::server(server)))
        .unwrap()
}

fn moderate_menus(d: &A11yTreeDump) -> bool {
    has_node(d, Role::Button, |n| n.starts_with("Moderate "))
}

/// True when a node's name is exactly `text`.
fn named(d: &A11yTreeDump, text: &str) -> bool {
    let mut found = false;
    walk(d, |n| found |= n.name.as_deref() == Some(text));
    found
}

/// True when the room `name` is joined in core's list.
fn joined(s: &gacast_core::AppState, name: &str) -> bool {
    s.rooms
        .iter()
        .any(|r| r.name == name && r.membership == Membership::Joined)
}

// ---- moderation ----

fn alice_kicks_bans_and_unbans_from_the_member_menu(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let alice_c = rt.block_on(person(&tb, server, "alice", "Alice"));
    let room = rt.block_on(make_room(&alice_c, "Town Hall", false, false));
    for (user, name) in [("bob", "Bob"), ("carol", "Carol"), ("dave", "Dave")] {
        let c = rt.block_on(person(&tb, server, user, name));
        rt.block_on(join(&c, &room));
    }
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut alice = signed_in(&tb, dirs[0].path(), "alice");
    let mut bob = signed_in(&tb, dirs[1].path(), "bob");
    let mut carol = signed_in(&tb, dirs[2].path(), "carol");
    for s in [&mut alice, &mut bob, &mut carol] {
        s.open_room("Town Hall");
    }
    alice.open_members();
    bob.open_members();

    // Kick Carol with a reason.
    alice.wait_and_click(&members::moderate("Carol"));
    alice.click_role(Role::MenuItem, members::KICK);
    alice.type_into(moderation::REASON, "spamming the hall");
    alice.click(&moderation::kick("Carol"));
    let reason = "removed Carol: spamming the hall";
    wait_all(
        &mut [&mut alice, &mut bob],
        "the kick with its reason",
        |i, d| match i {
            0 => !has_node(d, Role::Button, |n| n == "Carol") && mentions(d, reason),
            _ => mentions(d, reason),
        },
    );
    // Carol's home page says who removed her and why.
    carol.wait_state("the room left carol's list", |s| {
        !s.rooms.iter().any(|r| r.name == "Town Hall")
    });
    carol.click_starting_with("Homeserver ");
    carol.wait_for("the removal notice for carol", |d| {
        mentions(d, "Alice removed you from Town Hall") && mentions(d, "spamming the hall")
    });
    drop(carol);

    // Ban Dave: he moves to the Banned section, with Unban as his only action.
    alice.wait_and_click(&members::moderate("Dave"));
    alice.click_role(Role::MenuItem, members::BAN);
    alice.click(&moderation::ban("Dave"));
    wait_all(&mut [&mut alice, &mut bob], "the ban", |i, d| match i {
        0 => named(d, members::BANNED),
        _ => mentions(d, "banned Dave") && named(d, members::BANNED),
    });
    // A banned member's row has the name the ban event carries: Conduit copies the display
    // name into it, Synapse does not, so the row shows the id there.
    let candidates = [
        ("Dave".to_owned(), members::moderate("Dave")),
        (uid(&tb, "dave"), members::moderate(&uid(&tb, "dave"))),
    ];
    alice.wait_for("dave's banned row", |d| {
        candidates
            .iter()
            .any(|(_, m)| has_node(d, Role::Button, |n| n == m))
    });
    let tree = alice.sim.tree();
    let (dave, menu) = candidates
        .iter()
        .find(|(_, m)| has_node(&tree, Role::Button, |n| n == m))
        .unwrap()
        .clone();
    alice.click(&menu);
    assert!(
        !has_node(&alice.sim.tree(), Role::MenuItem, |n| n == members::KICK),
        "a banned member offers no kick"
    );
    alice.click_role(Role::MenuItem, members::UNBAN);
    alice.click(&moderation::unban(&dave));
    wait_all(&mut [&mut alice, &mut bob], "the unban", |i, d| {
        !named(d, members::BANNED) && (i == 0 || mentions(d, "unbanned"))
    });

    // Bob, a plain member, had the member list open all along and never got a menu.
    let d = bob.sim.tree();
    assert!(
        has_node(&d, Role::Button, |n| n == "Alice"),
        "{}",
        dump_text(&d)
    );
    assert!(!moderate_menus(&d), "{}", dump_text(&d));
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_kicks_bans_and_unbans_from_the_member_menu);

// ---- power levels ----

fn alice_makes_bob_a_moderator(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let alice_c = rt.block_on(person(&tb, server, "alice", "Alice"));
    let bob_c = rt.block_on(person(&tb, server, "bob", "Bob"));
    let room = rt.block_on(make_room(&alice_c, "Council", false, false));
    rt.block_on(join(&bob_c, &room));
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = signed_in(&tb, dirs.0.path(), "alice");
    let mut bob = signed_in(&tb, dirs.1.path(), "bob");
    alice.open_room("Council");
    bob.open_room("Council");
    alice.open_members();
    bob.open_members();
    let role = format!("{}, {}", uid(&tb, "bob"), members::MODERATOR);
    assert!(!mentions(&alice.sim.tree(), &role));

    alice.wait_and_click("Bob");
    alice.wait_and_click(&power::open_named("Bob"));
    alice.wait_for("the role choice", |d| {
        has_node(d, Role::Radio, |n| n == power::MODERATOR)
    });
    alice.click_role(Role::Radio, power::MODERATOR);
    alice.click(power::SAVE);
    alice.wait_for("the editor closed", |d| {
        !has_node(d, Role::Radio, |n| n == power::MODERATOR)
    });
    alice.open_members();
    wait_all(&mut [&mut alice, &mut bob], "Bob a moderator", |_, d| {
        mentions(d, &role)
    });
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_makes_bob_a_moderator);

// ---- knocking ----

fn bob_knocks_from_explore_and_alice_lets_him_in(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let alice_c = rt.block_on(person(&tb, server, "alice", "Alice"));
    rt.block_on(person(&tb, server, "bob", "Bob"));
    rt.block_on(make_room(&alice_c, "Knock Club", true, true));
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = signed_in(&tb, dirs.0.path(), "alice");
    let mut bob = signed_in(&tb, dirs.1.path(), "bob");
    alice.open_room("Knock Club");
    alice.open_members();

    bob.click(gacast_ui::names::sidebar::EXPLORE);
    bob.wait_and_click(&knock::ask("Knock Club"));
    bob.type_into(knock::REASON, "I run the meetup");
    bob.click(knock::SEND);
    bob.wait_for("the pending request", |d| {
        mentions(d, "Your request is pending approval")
    });
    bob.click("Close");
    bob.wait_for_button(&knock::requested("Knock Club"));

    alice.wait_for("bob's request", |d| {
        named(d, knock::REQUESTS) && mentions(d, "I run the meetup")
    });
    alice.wait_and_click(&knock::approve("Bob"));

    bob.wait_and_click(&knock::accept("Knock Club"));
    bob.wait_state("Knock Club joined", |s| joined(s, "Knock Club"));
    alice.wait_for("Bob in the member list", |d| {
        has_node(d, Role::Button, |n| n == "Bob") && !named(d, knock::REQUESTS)
    });
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(bob_knocks_from_explore_and_alice_lets_him_in);

// ---- room settings ----

fn alice_renames_the_room_and_sets_its_topic(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let alice_c = rt.block_on(person(&tb, server, "alice", "Alice"));
    let bob_c = rt.block_on(person(&tb, server, "bob", "Bob"));
    let room = rt.block_on(make_room(&alice_c, "Workshop", false, false));
    rt.block_on(join(&bob_c, &room));
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = signed_in(&tb, dirs.0.path(), "alice");
    let mut bob = signed_in(&tb, dirs.1.path(), "bob");
    alice.open_room("Workshop");
    bob.open_room("Workshop");

    alice.open_room_settings();
    alice.wait_for("the settings form", |d| {
        has_node(d, Role::TextInput, |n| n == room_settings::NAME)
    });
    alice.type_into(room_settings::NAME, "Atelier");
    alice.click(room_settings::SAVE_NAME);
    alice.wait_state("the new name", |s| joined(s, "Atelier"));
    alice.type_into(room_settings::TOPIC, "Tools and paint");
    alice.click(room_settings::SAVE_TOPIC);
    alice.wait_state("the new topic", |s| {
        s.header
            .as_ref()
            .is_some_and(|(_, h)| h.topic.as_deref() == Some("Tools and paint"))
    });
    alice.click(room_settings::DONE);

    bob.wait_for("the new name in bob's list", |d| {
        has_node(d, Role::Button, |n| n == "Atelier")
            && !has_node(d, Role::Button, |n| n == "Workshop")
    });
    bob.open_room_settings();
    bob.wait_for("the topic in bob's settings", |d| {
        value_of(d, Role::TextInput, room_settings::TOPIC).as_deref() == Some("Tools and paint")
    });
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_renames_the_room_and_sets_its_topic);

// ---- spaces ----

fn bob_browses_a_space_and_joins_a_room(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let alice_c = rt.block_on(person(&tb, server, "alice", "Alice"));
    let bob_c = rt.block_on(person(&tb, server, "bob", "Bob"));
    let space = rt.block_on(make_space(&alice_c, "Garden Club"));
    for name in ["Roses", "Tulips"] {
        let child = rt.block_on(make_room(&alice_c, name, false, false));
        rt.block_on(add_child(&alice_c, &space, &child, tb.server_name()));
    }
    rt.block_on(join(&bob_c, &space));
    let dir = tempfile::tempdir().unwrap();
    let mut bob = signed_in(&tb, dir.path(), "bob");

    bob.wait_and_click("Garden Club");
    bob.wait_and_click(hierarchy::BROWSE);
    bob.wait_for("both rooms of the space", |d| {
        has_node(d, Role::Button, |n| n == hierarchy::join("Roses"))
            && has_node(d, Role::Button, |n| n == hierarchy::join("Tulips"))
    });
    bob.click(&hierarchy::join("Tulips"));
    bob.wait_for("Tulips joined", |d| {
        has_node(d, Role::Button, |n| n == hierarchy::open("Tulips"))
            && has_node(d, Role::Button, |n| n == hierarchy::join("Roses"))
    });
    bob.wait_state("Tulips in bob's rooms", |s| {
        joined(s, "Tulips") && !s.rooms.iter().any(|r| r.name == "Roses")
    });
    // Alice's side: Bob is a member of Tulips.
    let bob_id = uid(&tb, "bob");
    let tulips = rt.block_on(async {
        alice_c.sync_once(Default::default()).await.unwrap();
        alice_c
            .joined_rooms()
            .into_iter()
            .find(|r| r.name().as_deref() == Some("Tulips"))
            .expect("alice is in Tulips")
    });
    let member = rt
        .block_on(tulips.get_member_no_sync(&matrix_sdk::ruma::UserId::parse(&bob_id).unwrap()))
        .unwrap();
    assert_eq!(
        member.map(|m| m.membership().clone()),
        Some(matrix_sdk::ruma::events::room::member::MembershipState::Join)
    );
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(bob_browses_a_space_and_joins_a_room);

fn alice_reads_and_renames_her_space_from_its_menu(server: ServerKind) {
    use matrix_sdk::ruma::events::room::message::RoomMessageEventContent;
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let alice_c = rt.block_on(person(&tb, server, "alice", "Alice"));
    let bob_c = rt.block_on(person(&tb, server, "bob", "Bob"));
    let space = rt.block_on(make_space(&alice_c, "Garden Club"));
    let roses = rt.block_on(make_room(&alice_c, "Roses", false, false));
    rt.block_on(add_child(&alice_c, &space, &roses, tb.server_name()));
    rt.block_on(join(&bob_c, &roses));
    let dir = tempfile::tempdir().unwrap();
    let mut alice = signed_in(&tb, dir.path(), "alice");
    alice.wait_for_button("Garden Club");
    rt.block_on(async {
        room(&bob_c, &roses)
            .await
            .send(RoomMessageEventContent::text_plain("The buds are out."))
            .await
            .unwrap();
    });
    let unread =
        |s: &gacast_core::AppState| s.rooms.iter().find(|r| r.name == "Roses").map(|r| r.unread);
    alice.wait_state("Bob's message unread in Roses", |s| {
        unread(s).is_some_and(|n| n > 0)
    });
    // Roses was never opened: the adapter finds its newest event itself.
    alice.open_menu("Garden Club");
    alice.click_role(Role::MenuItem, rooms::MARK_READ);
    alice.wait_state("Roses read", |s| unread(s) == Some(0));

    alice.open_menu("Garden Club");
    alice.click_role(Role::MenuItem, room_settings::SPACE_OPEN);
    alice.wait_for("the settings form of the space", |d| {
        has_node(d, Role::TextInput, |n| n == room_settings::SPACE_NAME)
    });
    alice.type_into(room_settings::SPACE_NAME, "Orchard");
    alice.click(room_settings::SAVE_NAME);
    alice.wait_state("the new name of the space", |s| {
        s.spaces.iter().any(|space| space.name == "Orchard")
    });
    alice.click(room_settings::DONE);
    alice.wait_for("the renamed space in the list", |d| {
        has_node(d, Role::Button, |n| n == "Orchard")
            && !has_node(d, Role::Dialog, |n| n == room_settings::SPACE_OPEN)
    });
    drop(alice);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_reads_and_renames_her_space_from_its_menu);

fn alice_adds_an_existing_room_to_her_space(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let alice_c = rt.block_on(person(&tb, server, "alice", "Alice"));
    let bob_c = rt.block_on(person(&tb, server, "bob", "Bob"));
    let space = rt.block_on(make_space(&alice_c, "Book Nook"));
    let room = rt.block_on(make_room(&alice_c, "Reading Room", false, false));
    rt.block_on(join(&bob_c, &space));
    rt.block_on(join(&bob_c, &room));
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = signed_in(&tb, dirs.0.path(), "alice");
    let mut bob = signed_in(&tb, dirs.1.path(), "bob");

    bob.wait_and_click("Book Nook");
    bob.wait_for_button(hierarchy::BROWSE);
    assert!(
        !has_node(&bob.sim.tree(), Role::Button, |n| n == "Reading Room"),
        "the room is not in the space yet"
    );

    alice.wait_and_click("Book Nook");
    alice.wait_and_click(space_children::ADD_EXISTING);
    alice.wait_for("the room in the picker", |d| {
        has_node(d, Role::CheckBox, |n| n == "Reading Room")
    });
    alice.click_role(Role::CheckBox, "Reading Room");
    alice.click(space_children::ADD);
    wait_all(
        &mut [&mut alice, &mut bob],
        "Reading Room in the space",
        |_, d| {
            has_node(d, Role::Button, |n| n == "Reading Room")
                && !has_node(d, Role::Button, |n| n == space_children::ADD)
        },
    );
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_adds_an_existing_room_to_her_space);

// ---- tags ----

/// The three rooms' row names in list order.
fn order(d: &A11yTreeDump, names: &[&str]) -> Vec<String> {
    in_order(d)
        .into_iter()
        .filter(|n| n.role == Role::Button.label())
        .filter_map(|n| n.name.clone())
        .filter(|n| names.contains(&n.as_str()))
        .collect()
}

fn alice_marks_a_room_favourite(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let alice_c = rt.block_on(person(&tb, server, "alice", "Alice"));
    let names = ["Alpha", "Bravo", "Charlie"];
    for name in names {
        rt.block_on(make_room(&alice_c, name, false, false));
    }
    let dir = tempfile::tempdir().unwrap();
    let mut alice = signed_in(&tb, dir.path(), "alice");
    alice.click_starting_with("Rooms on ");
    alice.wait_for("the three rooms", |d| order(d, &names).len() == 3);
    let last = order(&alice.sim.tree(), &names).pop().unwrap();

    alice.open_menu(&last);
    alice.click_role(Role::MenuItem, rooms::FAVOURITE);
    alice.wait_for("the favourite at the top with its mark", |d| {
        order(d, &names).first() == Some(&last)
            && value_of(d, Role::Button, &last)
                .is_some_and(|v| v.starts_with(&en("rooms.tag.favourite_value")))
    });
    // The tag is on the server: another client of alice reads it.
    let tags = rt.block_on(async {
        alice_c.sync_once(Default::default()).await.unwrap();
        let room = alice_c
            .joined_rooms()
            .into_iter()
            .find(|r| r.name().as_deref() == Some(last.as_str()))
            .unwrap();
        room.tags().await.unwrap().unwrap_or_default()
    });
    assert!(
        tags.contains_key(&matrix_sdk::ruma::events::tag::TagName::Favorite),
        "{tags:?}"
    );
    drop(alice);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_marks_a_room_favourite);

// ---- tombstones ----

fn bob_follows_an_upgraded_room(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let alice_c = rt.block_on(person(&tb, server, "alice", "Alice"));
    let bob_c = rt.block_on(person(&tb, server, "bob", "Bob"));
    let old = rt.block_on(make_room(&alice_c, "Old Hall", false, false));
    rt.block_on(join(&bob_c, &old));
    let dir = tempfile::tempdir().unwrap();
    let mut bob = signed_in(&tb, dir.path(), "bob");
    bob.open_room("Old Hall");

    let new = rt.block_on(upgrade(&alice_c, &old));
    bob.wait_for("the banner", |d| {
        mentions(d, tombstone::REPLACED) && has_node(d, Role::Button, |n| n == tombstone::JOIN)
    });
    bob.click(tombstone::JOIN);
    let (new_id, old_id) = (
        gacast_core::RoomId::new(new.to_string()).unwrap(),
        gacast_core::RoomId::new(old.to_string()).unwrap(),
    );
    bob.wait_state("the new room in, the old one out of the list", |s| {
        gacast_core::is_joined(s, &new_id)
            && gacast_core::replaced_and_joined(s, &old_id)
            && gacast_core::arrange(s, s.rooms.clone())
                .iter()
                .all(|r| r.id != old_id)
    });
    bob.wait_and_click(tombstone::OPEN);
    bob.wait_for("the link back", |d| {
        mentions(d, tombstone::CONTINUES) && has_node(d, Role::Button, |n| n == tombstone::OPEN_OLD)
    });
    drop(bob);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(bob_follows_an_upgraded_room);
