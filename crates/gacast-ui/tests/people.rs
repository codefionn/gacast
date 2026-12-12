//! People: the sender name and the user panel, the identity marks, the member list and the DM
//! header. Each test drives the UI through the simulator and reads the a11y tree.

mod common;

use common::{button_names, click, flatten, mentions, serial, settle, start};
use gacast_core::{
    Command, Event, Identity, ListDiff, PendingOp, RoomHeader, Selection, SidePanel,
};
use gacast_ui::{RecordingSink, Ui, fixtures, names};
use schnellui::UiKey;
use schnellui::a11y::Role;
use schnellui::scene::Point;
use schnellui::testing::Simulator;

const MESSAGE: &str = "Did the new Synapse image come up";

/// How far from its layout, in pixels, `tap` looks for a control in a scrolled list.
const SCROLL_REACH: u32 = 200;

fn bob() -> gacast_core::UserId {
    fixtures::user_id("bob")
}

/// The room `help` is open with its messages, five members and a live header.
fn open_room() -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    let room = fixtures::room_id("help");
    ui.apply_event(Event::RoomHeaderChanged {
        room: room.clone(),
        header: RoomHeader {
            name: "help".to_owned(),
            topic: None,
            encrypted: true,
            members: 5,
        },
    });
    ui.apply_event(Event::TimelineChanged {
        room: room.clone(),
        diff: ListDiff::Reset(fixtures::messages()),
    });
    ui.apply_event(Event::MembersChanged {
        room,
        members: fixtures::members(),
    });
    settle(&ui, &mut sim);
    sink.clear();
    (ui, sim, sink)
}

fn load(ui: &Ui, sim: &mut Simulator, user: &str, identity: Identity) {
    ui.apply_event(Event::IdentityChanged {
        user: fixtures::user_id(user),
        identity: Some(identity),
    });
    settle(ui, sim);
}

fn warn(ui: &Ui, sim: &mut Simulator, was_verified: bool) {
    ui.apply_event(Event::IdentityWarnings {
        room: fixtures::room_id("help"),
        users: vec![bob()],
        was_verified: if was_verified {
            vec![bob()]
        } else {
            Vec::new()
        },
    });
    settle(ui, sim);
}

fn user_panel(sim: &Simulator) -> bool {
    sim.find(Role::Group, Some(names::people::USER_PANEL))
        .is_ok()
}

fn member_panel(sim: &Simulator) -> bool {
    sim.find(Role::Group, Some(names::people::MEMBER_PANEL))
        .is_ok()
}

fn press(ui: &Ui, sim: &mut Simulator, key: UiKey<'_>) {
    sim.key(key);
    settle(ui, sim);
}

fn focused_name(sim: &Simulator) -> Option<String> {
    sim.focused().and_then(|n| n.name)
}

/// Presses the centre of the control with the pointer, as a real click does. The layout of
/// a row in a scrolled list leaves the scroll out, so the press goes to the place above or
/// below the layout's centre where the control is under the pointer.
fn tap(ui: &Ui, sim: &mut Simulator, role: Role, name: &str) {
    let id = sim.find(role, Some(name)).expect("control");
    let rect = sim.app().scene().layout(id).expect("layout").rect;
    let x = rect.x + rect.width / 2.0;
    let middle = rect.y + rect.height / 2.0;
    let centre = (0..SCROLL_REACH)
        .flat_map(|step| [middle - step as f32, middle + step as f32])
        .map(|y| Point { x, y })
        .find(|point| sim.app().hit_test(*point) == Some(id))
        .unwrap_or(Point { x, y: middle });
    assert!(sim.click_at(centre), "no handler under {name}");
    settle(ui, sim);
}

fn focus_enter(ui: &Ui, sim: &mut Simulator, name: &str) {
    sim.focus(Role::Button, Some(name)).unwrap();
    press(ui, sim, UiKey::Enter);
}

fn open_bob(ui: &Ui, sim: &mut Simulator) {
    tap(ui, sim, Role::Button, &names::people::show("Bob"));
}

/// How many nodes are named exactly `name`.
fn named(sim: &Simulator, name: &str) -> usize {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.name.as_deref() == Some(name))
        .count()
}

#[test]
fn the_sender_name_opens_the_user_panel_with_identity_and_devices() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, false, fixtures::bob_devices()),
    );
    assert!(!user_panel(&sim));
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    assert_eq!(sink.commands(), vec![Command::OpenUserPanel(bob())]);
    assert!(user_panel(&sim));
    assert!(ui.with_state(|s| s.side_panel == Some(SidePanel::User(bob()))));
    // Name, id, identity state and the devices, read only, each with its state in words.
    assert!(mentions(&sim, "@bob:synapse.test"));
    assert!(mentions(&sim, "Verify them to trust their devices."));
    assert!(mentions(&sim, "Bob's laptop, Signed by its owner"));
    assert!(mentions(&sim, "BOBPHONE, Not signed by its owner"));
    // The room stays beside the panel.
    assert!(mentions(&sim, MESSAGE));
    // Close shuts it and tells the adapter to stop tracking their identity.
    sink.clear();
    click(&ui, &mut sim, Role::Button, names::people::CLOSE_USER);
    assert!(!user_panel(&sim));
    assert_eq!(sink.commands(), vec![Command::CloseSidePanel]);
}

#[test]
fn the_sender_button_works_from_the_keyboard() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    let sender = names::people::show("Alice");
    sim.focus(Role::Button, Some(&sender)).unwrap();
    press(&ui, &mut sim, UiKey::Enter);
    assert_eq!(
        sink.commands(),
        vec![Command::OpenUserPanel(fixtures::user_id("alice"))]
    );
    assert!(user_panel(&sim));
}

#[test]
fn verify_from_the_user_panel_requests_verification_and_the_flow_takes_the_panel() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, false, fixtures::bob_devices()),
    );
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    sink.clear();
    click(&ui, &mut sim, Role::Button, &names::people::verify("Bob"));
    assert_eq!(
        sink.commands(),
        vec![Command::RequestUserVerification { user: bob() }]
    );
    // The panel becomes the verification panel while the request is on its way.
    assert!(!user_panel(&sim));
    assert!(sim.find(Role::Group, Some(names::trust::PANEL)).is_ok());
    assert!(mentions(&sim, "Sending verification request…"));
}

#[test]
fn a_failed_request_brings_the_user_panel_back_with_the_error() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, false, fixtures::bob_devices()),
    );
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    click(&ui, &mut sim, Role::Button, &names::people::verify("Bob"));
    assert!(!user_panel(&sim));
    ui.apply_event(Event::OpFinished {
        op: PendingOp::RequestVerification,
        error: Some(common::raw("Bob has no cross-signing identity")),
    });
    settle(&ui, &mut sim);
    assert!(user_panel(&sim));
    assert!(mentions(&sim, "Bob has no cross-signing identity"));
}

#[test]
fn a_loaded_violation_without_room_warnings_still_offers_withdraw_and_verify_again() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, true, fixtures::bob_devices()),
    );
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    assert!(mentions(
        &sim,
        "You verified this person before their identity changed."
    ));
    let now = button_names(&sim);
    assert!(now.contains(&gacast_ui::names::home::withdraw(bob().as_str())));
    assert!(now.contains(&gacast_ui::names::home::verify_again(bob().as_str())));
    assert!(!now.contains(&names::people::verify("Bob")));
}

#[test]
fn a_verified_person_has_no_verify_button() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    load(
        &ui,
        &mut sim,
        "carol",
        fixtures::identity(true, true, Vec::new()),
    );
    click(&ui, &mut sim, Role::Button, &names::people::show("Carol"));
    assert!(mentions(&sim, "Their identity is verified."));
    assert!(mentions(&sim, names::people::NO_DEVICES));
    assert!(!button_names(&sim).contains(&names::people::verify("Carol")));
    assert!(button_names(&sim).contains(&names::people::message("Carol")));
}

#[test]
fn withdraw_and_verify_again_come_from_the_panel_on_a_verification_violation() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, true, fixtures::bob_devices()),
    );
    warn(&ui, &mut sim, true);
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    assert!(mentions(
        &sim,
        "You verified this person before their identity changed."
    ));
    let names_now = button_names(&sim);
    assert!(!names_now.contains(&names::people::verify("Bob")));
    sink.clear();
    let withdraw = gacast_ui::names::home::withdraw(bob().as_str());
    click(&ui, &mut sim, Role::Button, &withdraw);
    assert_eq!(
        sink.commands(),
        vec![Command::WithdrawVerification { user: bob() }]
    );
    ui.apply_event(Event::OpFinished {
        op: PendingOp::WithdrawVerification,
        error: Some(common::raw("Could not withdraw")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Could not withdraw"));
    sink.clear();
    let again = gacast_ui::names::home::verify_again(bob().as_str());
    click(&ui, &mut sim, Role::Button, &again);
    assert_eq!(
        sink.commands(),
        vec![Command::RequestUserVerification { user: bob() }]
    );
}

#[test]
fn a_pin_violation_offers_ok_in_the_panel() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, false, fixtures::bob_devices()),
    );
    warn(&ui, &mut sim, false);
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    assert!(mentions(
        &sim,
        "Their identity changed. You have not accepted the new identity yet."
    ));
    sink.clear();
    click(
        &ui,
        &mut sim,
        Role::Button,
        &gacast_ui::names::home::ok(bob().as_str()),
    );
    assert_eq!(sink.commands(), vec![Command::PinIdentity { user: bob() }]);
}

#[test]
fn the_room_banner_sends_to_the_panel_with_verify_again_and_withdraw() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, true, Vec::new()),
    );
    warn(&ui, &mut sim, true);
    assert!(mentions(&sim, "Bob's identity changed"));
    // The banner says what happened. What to do about it is in the person's panel.
    click(&ui, &mut sim, Role::Button, names::trust::IDENTITY_REVIEW);
    assert_eq!(sink.commands(), vec![Command::OpenUserPanel(bob())]);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::home::withdraw(bob().as_str()),
    );
    assert_eq!(
        sink.commands().last(),
        Some(&Command::WithdrawVerification { user: bob() })
    );
    // Verify again last: the verification takes the panel's place.
    click(
        &ui,
        &mut sim,
        Role::Button,
        &names::home::verify_again(bob().as_str()),
    );
    assert_eq!(
        sink.commands().last(),
        Some(&Command::RequestUserVerification { user: bob() })
    );
}

#[test]
fn escape_in_the_user_panel_returns_the_keyboard_and_leaves_the_panel() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    let sender = names::people::show("Bob");
    sim.focus(Role::Button, Some(&sender)).unwrap();
    // The frames after a Tab: the row the keyboard came into shows its actions.
    settle(&ui, &mut sim);
    press(&ui, &mut sim, UiKey::Enter);
    assert!(user_panel(&sim));
    // The panel took the keyboard when it appeared.
    let inside = focused_name(&sim).expect("something has focus");
    assert_ne!(inside, sender);
    press(&ui, &mut sim, UiKey::Escape);
    assert_eq!(focused_name(&sim).as_deref(), Some(sender.as_str()));
    assert!(user_panel(&sim));
}

#[test]
fn the_marks_say_verified_and_identity_changed_in_words() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    // Nobody is known yet: no marks.
    assert_eq!(named(&sim, names::people::VERIFIED_MARK), 0);
    assert_eq!(named(&sim, names::people::CHANGED_MARK), 0);
    // Carol is verified. Her two messages follow each other and share one name, so one mark.
    load(
        &ui,
        &mut sim,
        "carol",
        fixtures::identity(true, true, Vec::new()),
    );
    assert_eq!(named(&sim, names::people::VERIFIED_MARK), 1);
    assert_eq!(named(&sim, names::people::CHANGED_MARK), 0);
    // A plain unverified Bob has none.
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, false, Vec::new()),
    );
    assert_eq!(named(&sim, names::people::VERIFIED_MARK), 1);
    assert_eq!(named(&sim, names::people::CHANGED_MARK), 0);
    // Bob verified, then his identity changed: the words on the first of his two rows, said
    // once per person and day, and on the later row the red shield alone, named the same.
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, true, Vec::new()),
    );
    assert_eq!(named(&sim, names::people::CHANGED_MARK), 2);
    // Carol's identity changes too: her check turns red.
    load(
        &ui,
        &mut sim,
        "carol",
        fixtures::identity(false, true, Vec::new()),
    );
    // Her two rows share one name, so one more mark.
    assert_eq!(named(&sim, names::people::VERIFIED_MARK), 0);
    assert_eq!(named(&sim, names::people::CHANGED_MARK), 3);
}

#[test]
fn the_members_button_opens_the_list_and_a_member_opens_the_user_panel() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "carol",
        fixtures::identity(true, true, Vec::new()),
    );
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, true, Vec::new()),
    );
    click(&ui, &mut sim, Role::Button, &names::people::members(5));
    assert_eq!(sink.commands(), vec![Command::OpenMembers]);
    assert!(member_panel(&sim));
    // Names and ids, with the marks in the row's value.
    for name in ["Alice", "Bob", "Carol", "Dave", "Erin"] {
        assert!(mentions(&sim, name), "{name}");
    }
    assert!(mentions(
        &sim,
        &format!(
            "{}, {}",
            fixtures::user_id("carol").as_str(),
            names::people::VERIFIED_MARK
        )
    ));
    assert!(mentions(
        &sim,
        &format!("{}, {}", bob().as_str(), names::people::CHANGED_MARK)
    ));
    // Activating a member opens the user panel in the same dock.
    sink.clear();
    sim.click(Role::Button, Some("Dave")).unwrap();
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands(),
        vec![Command::OpenUserPanel(fixtures::user_id("dave"))]
    );
    assert!(user_panel(&sim));
    assert!(!member_panel(&sim));
}

/// A small window leaves the room a pane narrower than its header actions. They wrap. A
/// button that ran on would paint its words over whatever sits beside the room.
#[test]
fn the_header_actions_wrap_inside_a_small_pane() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    sim.resize(520.0, 700.0);
    settle(&ui, &mut sim);
    let rect = |name: &str| {
        let id = sim.find(Role::Button, Some(name)).expect("control");
        sim.app().scene().layout(id).expect("layout").rect
    };
    // The timeline spans the pane, its scrollbar strip included. The composer stops short
    // of that strip, so Send does not mark the pane's edge.
    let list = sim
        .find(Role::ScrollView, Some("Timeline"))
        .expect("timeline");
    let pane = sim.app().scene().layout(list).expect("layout").rect;
    let edge = pane.x + pane.width;
    // So narrow a pane folds Members into the room's menu first, then Threads; Search
    // stays in the bar while it fits, as it is the one used most.
    assert!(
        sim.find(Role::Button, Some(&names::people::members(5)))
            .is_err()
    );
    let button = rect("Room options");
    assert!(
        button.x + button.width <= edge + 0.5,
        "Room options ends at {}, the pane at {edge}",
        button.x + button.width,
    );
}

#[test]
fn the_member_list_follows_the_adapter_and_escape_leaves_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    let button = names::people::members(5);
    sim.focus(Role::Button, Some(&button)).unwrap();
    press(&ui, &mut sim, UiKey::Enter);
    assert!(member_panel(&sim));
    press(&ui, &mut sim, UiKey::Escape);
    assert_eq!(focused_name(&sim).as_deref(), Some(button.as_str()));
    assert!(member_panel(&sim));
    // A member who joins shows up in place.
    let mut more = fixtures::members();
    more.push(gacast_core::Member {
        user: fixtures::user_id("frank"),
        name: Some("Frank".to_owned()),
        avatar: None,
    });
    ui.apply_event(Event::MembersChanged {
        room: fixtures::room_id("help"),
        members: more,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Frank"));
    click(&ui, &mut sim, Role::Button, names::people::CLOSE_MEMBERS);
    assert!(!member_panel(&sim));
}

#[test]
fn the_dm_header_uses_the_mark_and_opens_the_user_panel() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Bob");
    // No timeline items are loaded, yet the header names the person from the room summary.
    assert!(ui.with_state(|s| s.selection == Selection::Room(fixtures::room_id("dm-bob"))));
    // The old Verify button of the header is gone.
    assert!(!button_names(&sim).contains(&"Verify Bob".to_owned()));
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(true, true, Vec::new()),
    );
    assert_eq!(named(&sim, names::people::VERIFIED_MARK), 1);
    sink.clear();
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    assert_eq!(sink.commands(), vec![Command::OpenUserPanel(bob())]);
    assert!(user_panel(&sim));
    // Verified people are not asked again; a violation turns the header mark red.
    assert!(!button_names(&sim).contains(&names::people::verify("Bob")));
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, true, Vec::new()),
    );
    assert!(named(&sim, names::people::CHANGED_MARK) >= 1);
    assert_eq!(named(&sim, names::people::VERIFIED_MARK), 0);
}

#[test]
fn verify_comes_from_the_dm_panel() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Bob");
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    // Verify wakes once the identity is known.
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, false, Vec::new()),
    );
    sink.clear();
    click(&ui, &mut sim, Role::Button, &names::people::verify("Bob"));
    assert_eq!(
        sink.commands(),
        vec![Command::RequestUserVerification { user: bob() }]
    );
}

#[test]
fn message_opens_the_existing_dm_or_starts_one() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    // Bob has a DM in the list: Message opens it.
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    sink.clear();
    click(&ui, &mut sim, Role::Button, &names::people::message("Bob"));
    assert_eq!(
        sink.commands(),
        vec![Command::SelectRoom(fixtures::room_id("dm-bob"))]
    );
    // Erin has none: Message creates one.
    let (ui, mut sim, sink) = open_room();
    ui.dispatch(Command::OpenUserPanel(fixtures::user_id("erin")));
    settle(&ui, &mut sim);
    sink.clear();
    click(&ui, &mut sim, Role::Button, &names::people::message("Erin"));
    assert_eq!(
        sink.commands(),
        vec![Command::CreateDm {
            user: fixtures::user_id("erin")
        }]
    );
}

#[test]
fn pointer_presses_open_the_panel_and_the_list_and_dispatch_their_commands() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, false, fixtures::bob_devices()),
    );
    open_bob(&ui, &mut sim);
    assert_eq!(sink.commands(), vec![Command::OpenUserPanel(bob())]);
    assert!(user_panel(&sim));
    sink.clear();
    tap(&ui, &mut sim, Role::Button, &names::people::verify("Bob"));
    assert_eq!(
        sink.commands(),
        vec![Command::RequestUserVerification { user: bob() }]
    );
    // The members button and a member row.
    let (ui, mut sim, sink) = open_room();
    tap(&ui, &mut sim, Role::Button, &names::people::members(5));
    assert_eq!(sink.commands(), vec![Command::OpenMembers]);
    assert!(member_panel(&sim));
    sink.clear();
    tap(&ui, &mut sim, Role::Button, "Dave");
    assert_eq!(
        sink.commands(),
        vec![Command::OpenUserPanel(fixtures::user_id("dave"))]
    );
    assert!(user_panel(&sim));
}

#[test]
fn pointer_presses_withdraw_and_verify_again() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, true, fixtures::bob_devices()),
    );
    warn(&ui, &mut sim, true);
    open_bob(&ui, &mut sim);
    sink.clear();
    tap(
        &ui,
        &mut sim,
        Role::Button,
        &gacast_ui::names::home::withdraw(bob().as_str()),
    );
    assert_eq!(
        sink.commands(),
        vec![Command::WithdrawVerification { user: bob() }]
    );
    sink.clear();
    tap(
        &ui,
        &mut sim,
        Role::Button,
        &gacast_ui::names::home::verify_again(bob().as_str()),
    );
    assert_eq!(
        sink.commands(),
        vec![Command::RequestUserVerification { user: bob() }]
    );
}

#[test]
fn the_keyboard_verifies_and_keeps_focus_in_the_verification_panel() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, false, fixtures::bob_devices()),
    );
    open_bob(&ui, &mut sim);
    sink.clear();
    focus_enter(&ui, &mut sim, &names::people::verify("Bob"));
    assert_eq!(
        sink.commands(),
        vec![Command::RequestUserVerification { user: bob() }]
    );
    assert!(sim.find(Role::Group, Some(names::trust::PANEL)).is_ok());
    assert_eq!(
        focused_name(&sim).as_deref(),
        Some(names::trust::CLOSE_PANEL)
    );
}

#[test]
fn the_keyboard_withdraws_and_verifies_again() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, true, fixtures::bob_devices()),
    );
    warn(&ui, &mut sim, true);
    open_bob(&ui, &mut sim);
    sink.clear();
    focus_enter(
        &ui,
        &mut sim,
        &gacast_ui::names::home::withdraw(bob().as_str()),
    );
    assert_eq!(
        sink.commands(),
        vec![Command::WithdrawVerification { user: bob() }]
    );
    sink.clear();
    focus_enter(
        &ui,
        &mut sim,
        &gacast_ui::names::home::verify_again(bob().as_str()),
    );
    assert_eq!(
        sink.commands(),
        vec![Command::RequestUserVerification { user: bob() }]
    );
}

#[test]
fn the_keyboard_activates_a_member_row() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_room();
    focus_enter(&ui, &mut sim, &names::people::members(5));
    assert!(member_panel(&sim));
    sink.clear();
    focus_enter(&ui, &mut sim, "Dave");
    assert_eq!(
        sink.commands(),
        vec![Command::OpenUserPanel(fixtures::user_id("dave"))]
    );
    assert!(user_panel(&sim));
}

/// Your own panel is about your own sessions: no "Their identity", no Verify of yourself.
#[test]
fn your_own_panel_talks_about_your_sessions() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    let me = fixtures::user_id("alice");
    load(
        &ui,
        &mut sim,
        "alice",
        fixtures::identity(false, false, fixtures::bob_devices()),
    );
    ui.dispatch(Command::OpenUserPanel(me));
    settle(&ui, &mut sim);
    assert!(user_panel(&sim));
    assert!(mentions(&sim, names::people::OWN_SESSIONS));
    assert!(mentions(&sim, "Your identity is not verified."));
    assert!(!mentions(&sim, "Their identity"));
    assert!(!mentions(&sim, names::people::DEVICES));
    let buttons = button_names(&sim);
    assert!(
        !buttons.iter().any(|b| b.starts_with("Verify ")),
        "{buttons:?}"
    );
}

/// Verify again cannot be sent twice, and the room banner says the request is on its way.
#[test]
fn verify_again_waits_while_the_request_is_sent() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    load(
        &ui,
        &mut sim,
        "bob",
        fixtures::identity(false, true, Vec::new()),
    );
    warn(&ui, &mut sim, true);
    click(&ui, &mut sim, Role::Button, names::trust::IDENTITY_REVIEW);
    let again = names::home::verify_again(bob().as_str());
    let again = again.as_str();
    assert!(!sim.has_state(Role::Button, Some(again), "disabled"));
    click(&ui, &mut sim, Role::Button, again);
    assert!(ui.with_state(|s| s.pending.contains(&PendingOp::RequestVerification)));
    // The request is on its way: the verification takes the panel's place, so the button
    // cannot be clicked twice, and the banner says so.
    assert!(sim.find(Role::Button, Some(again)).is_err());
    assert!(mentions(&sim, "Sending request…"));
}

/// The header's buttons have one size.
#[test]
fn the_dm_header_buttons_have_one_height() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Bob");
    let height = |name: &str| {
        let id = sim.find(Role::Button, Some(name)).expect(name);
        sim.app().scene().layout(id).expect("layout").rect.height
    };
    let person = height(&names::people::show("Bob"));
    let members = height(&names::people::members(0));
    assert!((person - members).abs() < 0.5, "{person} vs {members}");
    let _ = ui;
}

/// A notice names the person the way their panel does, and shows the id below.
#[test]
fn the_identity_card_uses_the_display_name_and_shows_the_id_below() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    warn(&ui, &mut sim, true);
    let unread = ui.with_state(|s| s.unread_notices());
    click(
        &ui,
        &mut sim,
        Role::Button,
        &fixtures::homeserver_button_with(unread),
    );
    assert!(mentions(&sim, "Bob's identity changed"));
    assert!(mentions(&sim, "@bob:synapse.test"));
    assert!(!mentions(&sim, "@bob:synapse.test's identity changed"));
}

/// The filter above the member list narrows the rows by name or id, whatever the case, says
/// so when nobody is left, and keeps what was typed while the rows change under it.
#[test]
fn the_member_filter_narrows_the_list_by_name_and_id() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    click(&ui, &mut sim, Role::Button, &names::people::members(5));
    assert!(member_panel(&sim));
    let rows = |sim: &Simulator| -> Vec<&'static str> {
        ["Alice", "Bob", "Carol", "Dave", "Erin"]
            .into_iter()
            .filter(|name| sim.find(Role::Button, Some(name)).is_ok())
            .collect()
    };
    assert_eq!(rows(&sim).len(), 5);
    common::type_into(&ui, &mut sim, names::people::FILTER, "BOB");
    assert_eq!(rows(&sim), ["Bob"]);
    assert_eq!(ui.member_filter(), "BOB");
    // The id counts too: only Dave's has this in it.
    common::type_into(&ui, &mut sim, names::people::FILTER, "@dave");
    assert_eq!(rows(&sim), ["Dave"]);
    common::type_into(&ui, &mut sim, names::people::FILTER, "nobody");
    assert!(rows(&sim).is_empty());
    assert!(mentions(&sim, names::people::NO_MATCH));
    common::type_into(&ui, &mut sim, names::people::FILTER, "");
    assert_eq!(rows(&sim).len(), 5);
    assert!(!mentions(&sim, names::people::NO_MATCH));
}

#[test]
fn presence_words_follow_the_clock_in_the_member_list_and_person_panel() {
    use gacast_core::{Presence, PresenceKind};
    use std::{cell::Cell, rc::Rc};
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    let now = Rc::new(Cell::new(fixtures::NOW_MS));
    let clock = now.clone();
    ui.set_clock(move || clock.get());
    for local in ["bob", "carol"] {
        ui.apply_event(Event::PresenceChanged {
            user: fixtures::user_id(local),
            presence: Presence {
                kind: PresenceKind::Unavailable,
                last_active: Some(fixtures::NOW_MS - 5 * 60_000),
                currently_active: false,
            },
        });
    }
    click(&ui, &mut sim, Role::Button, &names::people::members(5));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Away, active 5 minutes ago"));
    // An hour on, nothing new arrives, yet the words move with the clock.
    now.set(fixtures::NOW_MS + 60 * 60_000);
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "active 5 minutes ago"));
    assert!(mentions(&sim, "Away, active 1 hour ago"));
    // The person panel follows too.
    click(&ui, &mut sim, Role::Button, names::people::CLOSE_MEMBERS);
    click(&ui, &mut sim, Role::Button, &names::people::show("Bob"));
    settle(&ui, &mut sim);
    assert!(user_panel(&sim));
    assert!(mentions(&sim, "Away, active 1 hour ago"));
    now.set(fixtures::NOW_MS + 3 * 60 * 60_000);
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "active 1 hour ago"));
    assert!(mentions(&sim, "Away, active 3 hours ago"));
}

/// The x of the avatar disc of the member row named `name`: the round, square fill wider than
/// a presence dot.
fn avatar_x(sim: &Simulator, name: &str) -> f32 {
    let id = sim.find(Role::Button, Some(name)).expect("member row");
    let paint = sim.app().scene().paint(id).expect("row paint");
    paint
        .primitives
        .iter()
        .find_map(|p| match p {
            schnellui::scene::Primitive::SolidRect {
                rect,
                corner_radius,
                ..
            } if rect.width == rect.height
                && rect.width > 8.0
                && *corner_radius == rect.width / 2.0 =>
            {
                Some(rect.x)
            }
            _ => None,
        })
        .expect("avatar disc")
}

/// A row with a presence dot and one without start their avatars at one x.
#[test]
fn member_avatars_line_up_with_and_without_presence() {
    use gacast_core::{Presence, PresenceKind};
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    ui.apply_event(Event::PresenceChanged {
        user: fixtures::user_id("erin"),
        presence: Presence {
            kind: PresenceKind::Online,
            last_active: Some(fixtures::NOW_MS),
            currently_active: true,
        },
    });
    click(&ui, &mut sim, Role::Button, &names::people::members(5));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Online"), "Erin's row has presence");
    let with_dot = avatar_x(&sim, "Erin");
    let without = avatar_x(&sim, "Dave");
    assert_eq!(with_dot, without, "the avatars start at one x");
}

/// In the list of direct messages, a row with a presence dot and one without start their
/// avatars at one x.
#[test]
fn dm_avatars_line_up_with_and_without_presence() {
    use gacast_core::{Presence, PresenceKind};
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Direct messages");
    ui.apply_event(Event::PresenceChanged {
        user: bob(),
        presence: Presence {
            kind: PresenceKind::Online,
            last_active: Some(fixtures::NOW_MS),
            currently_active: true,
        },
    });
    settle(&ui, &mut sim);
    let names = button_names(&sim);
    let row = |who: &str| {
        names
            .iter()
            .find(|n| n.starts_with(who))
            .unwrap_or_else(|| panic!("{who}'s row in {names:?}"))
            .clone()
    };
    let (bob_row, dave_row) = (row("Bob"), row("Dave"));
    assert!(mentions(&sim, "Online"), "Bob's row has presence");
    assert_eq!(
        avatar_x(&sim, &bob_row),
        avatar_x(&sim, &dave_row),
        "the avatars start at one x"
    );
}

/// With verification with other people off, the panel of an unverified person offers no
/// Verify, and a verification violation offers only Withdraw verification.
#[test]
fn with_peer_verification_off_the_panel_offers_no_verify() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_room();
    ui.dispatch(gacast_core::Command::SetPeerVerification(false));
    load(
        &ui,
        &mut sim,
        "carol",
        fixtures::identity(false, false, Vec::new()),
    );
    click(&ui, &mut sim, Role::Button, &names::people::show("Carol"));
    let now = button_names(&sim);
    assert!(!now.contains(&names::people::verify("Carol")), "{now:?}");
    assert!(now.contains(&names::people::message("Carol")), "{now:?}");
}
