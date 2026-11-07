//! The Extensions section, the room picker, the grant confirmation and the
//! panel of an extension, through the simulator.

mod common;

use common::{click, flatten, mentions, open_tab, serial, settle, start, type_into};
use gacast_core::{Capability, Command, Core, Event, ExtStatus, Message, PendingOp, Selection};
use gacast_ui::names::extensions as ext;
use gacast_ui::{Ui, fixtures, names};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

/// A signed-in core with `Ping` installed but off, and no grants yet.
fn core_with_ping_off() -> Core {
    let mut core = fixtures::signed_in_with_spaces();
    let mut ping = fixtures::ping_extension();
    ping.enabled = false;
    ping.status = ExtStatus::Disabled;
    for grant in &mut ping.capabilities {
        grant.granted = false;
        grant.rooms.clear();
    }
    core.apply(Event::ExtensionsChanged(vec![ping]));
    core
}

fn open_profile(ui: &Ui, sim: &mut Simulator) {
    open_tab(ui, sim, gacast_ui::SettingsTab::Extensions);
}

fn dialog_open(sim: &Simulator, title: &str) -> bool {
    sim.find(Role::Dialog, Some(title)).is_ok()
}

const PING: &str = "org.gacast.ping";

fn ticked(sim: &Simulator, room: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "button" && n.name.as_deref() == Some(room))
        .unwrap_or_else(|| panic!("no row for {room}"))
        .state
        .iter()
        .any(|s| s == "selected")
}

#[test]
fn the_switch_enables_and_disables() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(core_with_ping_off());
    open_profile(&ui, &mut sim);
    sink.clear();

    click(&ui, &mut sim, Role::Switch, &ext::enable("Ping"));
    assert_eq!(
        sink.commands(),
        vec![Command::EnableExtension { id: PING.into() }]
    );
    assert!(ui.with_state(|s| s.extensions[0].enabled));

    // The worker reports the VM is up.
    ui.apply_event(Event::ExtensionStatus {
        id: PING.into(),
        status: ExtStatus::Running,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Running"));

    sink.clear();
    click(&ui, &mut sim, Role::Switch, &ext::enable("Ping"));
    assert_eq!(
        sink.commands(),
        vec![Command::DisableExtension { id: PING.into() }]
    );
    assert!(mentions(&sim, "Off"));
}

#[test]
fn a_room_grant_needs_a_confirmation() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(core_with_ping_off());
    open_profile(&ui, &mut sim);
    sink.clear();

    click(
        &ui,
        &mut sim,
        Role::Button,
        &ext::rooms("Ping", Capability::MessagesSend),
    );
    assert!(dialog_open(&sim, ext::PICKER_TITLE));
    // One box per joined room, none ticked.
    assert!(!ticked(&sim, "Bob"));

    // Choosing a room asks. Nothing is granted and nothing is sent yet.
    click(&ui, &mut sim, Role::Button, "Bob");
    assert!(dialog_open(&sim, ext::CONFIRM_TITLE));
    assert!(mentions(&sim, "Let Ping send messages in Bob?"));
    assert!(sink.commands().is_empty());
    assert!(!ui.with_state(|s| {
        s.extensions[0].has(Capability::MessagesSend, Some(&fixtures::room_id("dm-bob")))
    }));

    // No: the box goes back to unticked.
    click(&ui, &mut sim, Role::Button, ext::DENY);
    assert!(!dialog_open(&sim, ext::CONFIRM_TITLE));
    assert!(sink.commands().is_empty());
    assert!(!ticked(&sim, "Bob"));

    // Yes: the grant goes out and the box stays ticked.
    click(&ui, &mut sim, Role::Button, "Bob");
    click(&ui, &mut sim, Role::Button, ext::ALLOW);
    assert_eq!(
        sink.commands(),
        vec![Command::GrantCapability {
            id: PING.into(),
            capability: Capability::MessagesSend,
            room: Some(fixtures::room_id("dm-bob")),
        }]
    );
    assert!(!dialog_open(&sim, ext::CONFIRM_TITLE));
    assert!(ticked(&sim, "Bob"));
    assert!(!ticked(&sim, "Carol"));

    click(&ui, &mut sim, Role::Button, ext::PICKER_DONE);
    assert!(!dialog_open(&sim, ext::PICKER_TITLE));
    assert!(mentions(&sim, "Allowed in: Bob"));
}

#[test]
fn a_capability_without_rooms_is_granted_and_revoked_from_its_row() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_spaces();
    let mut counter = fixtures::counter_extension();
    for grant in &mut counter.capabilities {
        grant.granted = false;
    }
    core.apply(Event::ExtensionsChanged(vec![counter]));
    let (ui, mut sim, sink) = start(core);
    open_profile(&ui, &mut sim);
    sink.clear();

    click(
        &ui,
        &mut sim,
        Role::Button,
        &ext::grant("Counter", Capability::Panel),
    );
    assert!(mentions(&sim, "Let Counter show a panel?"));
    assert!(sink.commands().is_empty());
    click(&ui, &mut sim, Role::Button, ext::ALLOW);
    assert_eq!(
        sink.commands(),
        vec![Command::GrantCapability {
            id: fixtures::COUNTER_ID.into(),
            capability: Capability::Panel,
            room: None,
        }]
    );

    // Taking it back needs no question.
    sink.clear();
    click(
        &ui,
        &mut sim,
        Role::Button,
        &ext::revoke("Counter", Capability::Panel),
    );
    assert_eq!(
        sink.commands(),
        vec![Command::RevokeCapability {
            id: fixtures::COUNTER_ID.into(),
            capability: Capability::Panel,
            room: None,
        }]
    );
    assert!(!dialog_open(&sim, ext::CONFIRM_TITLE));
}

/// Presses the middle of the room's name, the way a pointer would.
fn press_room_name(ui: &Ui, sim: &mut Simulator, room: &str) {
    let app = sim.app();
    let id = app
        .find_widget(Role::Button, Some(room))
        .unwrap_or_else(|| panic!("no row for {room}"));
    let rect = app.scene().layout(id).expect("row has a layout").rect;
    let centre = schnellui::scene::Point {
        x: rect.x + rect.width / 2.0,
        y: rect.y + rect.height / 2.0,
    };
    let hit = app.hit_test(centre).expect("the press lands on something");
    assert_eq!(hit, id, "the middle of the row reaches the row for {room}");
    assert!(sim.click_at(centre));
    settle(ui, sim);
}

#[test]
fn each_room_in_the_picker_has_exactly_one_control() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_extensions());
    open_profile(&ui, &mut sim);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &ext::rooms("Ping", Capability::MessagesRead),
    );
    let tree = sim.tree();
    let nodes = flatten(&tree);
    assert!(
        nodes.iter().all(|n| n.role != "checkbox"),
        "the picker has no separate box next to the name"
    );
    // The room's name is the row itself: pressing the name is pressing the control.
    let rows = sim.names(Role::Button);
    assert!(rows.iter().any(|n| n == "Bob"));
    for room in ["Bob", "general"] {
        // The text painted in the row is the row's own, so no other node carries the name
        // inside the dialog.
        let dialog = nodes
            .iter()
            .find(|n| n.role == "dialog" && n.name.as_deref() == Some(ext::PICKER_TITLE))
            .expect("the picker is open");
        let named = flatten_node(dialog, room);
        assert_eq!(named, ["button"], "nodes named {room:?} in the picker");
    }
}

fn flatten_node<'a>(node: &'a schnellui::a11y::A11yNodeDump, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    if node.name.as_deref() == Some(name) {
        out.push(node.role.as_str());
    }
    for child in &node.children {
        out.extend(flatten_node(child, name));
    }
    out
}

#[test]
fn pressing_a_room_name_asks_for_the_grant() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(core_with_ping_off());
    open_profile(&ui, &mut sim);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &ext::rooms("Ping", Capability::MessagesSend),
    );
    sink.clear();
    press_room_name(&ui, &mut sim, "Bob");
    assert!(dialog_open(&sim, ext::CONFIRM_TITLE));
    assert!(mentions(&sim, "Let Ping send messages in Bob?"));
    assert!(sink.commands().is_empty());
}

#[test]
fn pressing_a_granted_room_name_revokes_it() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_extensions());
    open_profile(&ui, &mut sim);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &ext::rooms("Ping", Capability::MessagesRead),
    );
    assert!(ticked(&sim, "Bob"));
    sink.clear();
    press_room_name(&ui, &mut sim, "Bob");
    assert_eq!(
        sink.commands(),
        vec![Command::RevokeCapability {
            id: PING.into(),
            capability: Capability::MessagesRead,
            room: Some(fixtures::room_id("dm-bob")),
        }]
    );
}

#[test]
fn unticking_a_room_revokes_at_once() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_extensions());
    open_profile(&ui, &mut sim);
    click(
        &ui,
        &mut sim,
        Role::Button,
        &ext::rooms("Ping", Capability::MessagesRead),
    );
    assert!(ticked(&sim, "Bob"));
    sink.clear();

    click(&ui, &mut sim, Role::Button, "Bob");
    assert_eq!(
        sink.commands(),
        vec![Command::RevokeCapability {
            id: PING.into(),
            capability: Capability::MessagesRead,
            room: Some(fixtures::room_id("dm-bob")),
        }]
    );
    assert!(!dialog_open(&sim, ext::CONFIRM_TITLE));
    assert!(!ticked(&sim, "Bob"));
}

#[test]
fn restart_shows_for_a_stopped_extension_and_sends_the_command() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_extensions());
    open_profile(&ui, &mut sim);
    assert!(mentions(&sim, "Stopped: took longer than 100 ms"));
    assert!(sim.find(Role::Button, Some(&ext::restart("Ping"))).is_err());
    sink.clear();

    click(&ui, &mut sim, Role::Button, &ext::restart("Spin"));
    assert_eq!(
        sink.commands(),
        vec![Command::RestartExtension {
            id: "org.gacast.spin".into()
        }]
    );
}

#[test]
fn adding_shows_the_error_and_keeps_the_path() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_extensions());
    open_profile(&ui, &mut sim);
    sink.clear();

    type_into(&ui, &mut sim, ext::PATH, "/home/alice/ext/ping");
    click(&ui, &mut sim, Role::Button, ext::ADD);
    assert_eq!(
        sink.commands(),
        vec![Command::AddExtension {
            path: "/home/alice/ext/ping".into()
        }]
    );
    assert!(mentions(&sim, "Adding the extension…"));

    ui.apply_event(Event::OpFinished {
        op: PendingOp::AddExtension,
        error: Some("org.gacast.ping is already installed.".into()),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "org.gacast.ping is already installed."));
    assert!(!mentions(&sim, "Adding the extension…"));
    let field = flatten(&sim.tree())
        .into_iter()
        // The caption over the field has the field's name. The field is the text input.
        .find(|n| n.role == "text_input" && n.name.as_deref() == Some(ext::PATH))
        .and_then(|n| n.value.clone());
    assert_eq!(field.as_deref(), Some("/home/alice/ext/ping"));

    // A later add that works empties the field and clears the error.
    click(&ui, &mut sim, Role::Button, ext::ADD);
    ui.apply_event(Event::OpFinished {
        op: PendingOp::AddExtension,
        error: None,
    });
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "is already installed"));
    let field = flatten(&sim.tree())
        .into_iter()
        // The caption over the field has the field's name. The field is the text input.
        .find(|n| n.role == "text_input" && n.name.as_deref() == Some(ext::PATH))
        .and_then(|n| n.value.clone());
    assert!(field.as_ref().is_none_or(|v| v.is_empty()), "{field:?}");
}

#[test]
fn the_last_error_shows_on_the_extension() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_extensions());
    open_profile(&ui, &mut sim);
    ui.apply_event(Event::ExtensionError {
        id: PING.into(),
        error: Some("attempt to index a nil value (global 'messages')".into()),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Last error: attempt to index a nil value"));
}

#[test]
fn a_panel_opens_in_the_main_pane_and_its_button_clicks_through() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_counter());
    open_profile(&ui, &mut sim);
    sink.clear();

    click(&ui, &mut sim, Role::Button, &ext::open_panel("Counter"));
    assert!(mentions(&sim, "Count: 2"));
    assert!(!mentions(&sim, names::profile::SIGN_OUT));
    assert!(sink.commands().is_empty(), "opening a panel is local");

    click(&ui, &mut sim, Role::Button, "Add one");
    assert_eq!(
        sink.commands(),
        vec![Command::PanelButton {
            id: fixtures::COUNTER_ID.into(),
            button: "add".into()
        }]
    );

    // The extension answers with a new panel, and the pane follows.
    ui.apply_event(Event::PanelChanged {
        id: fixtures::COUNTER_ID.into(),
        panel: Some(fixtures::counter_panel(3)),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Count: 3"));
    assert!(!mentions(&sim, "Count: 2"));

    // The breadcrumb names the panel, and its Extensions crumb returns to the tab it came from.
    assert!(mentions(&sim, "Counter"));
    click(&ui, &mut sim, Role::Button, ext::TITLE);
    assert!(mentions(&sim, ext::INSTALLED));
    assert!(!mentions(&sim, names::profile::SIGN_OUT));
    assert!(!mentions(&sim, "Count: 3"));
}

#[test]
fn an_open_panel_says_so_when_the_extension_stops_and_leaving_closes_it() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_counter());
    open_profile(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, &ext::open_panel("Counter"));
    ui.apply_event(Event::ExtensionStatus {
        id: fixtures::COUNTER_ID.into(),
        status: ExtStatus::Stopped(Message::new("ext.reason.slice")),
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, ext::NO_PANEL));
    assert!(!mentions(&sim, "Count: 2"));

    // Going elsewhere and coming back lands on the remembered tab, not the panel.
    click(&ui, &mut sim, Role::Button, names::sidebar::EXPLORE);
    click(&ui, &mut sim, Role::Button, names::sidebar::PROFILE);
    assert!(ui.with_state(|s| s.selection == Selection::Profile));
    assert!(mentions(&sim, ext::INSTALLED));
    assert!(!ui.extension_panel_is_open());
}

#[test]
fn panel_text_is_plain_text() {
    let _guard = serial();
    let mut core = fixtures::signed_in_with_counter();
    let mut panel = fixtures::counter_panel(1);
    panel.items[0] = gacast_core::PanelItem::Text("**bold** <b>tag</b> [link](http://x)".into());
    core.apply(Event::PanelChanged {
        id: fixtures::COUNTER_ID.into(),
        panel: Some(panel),
    });
    let (ui, mut sim, _sink) = start(core);
    open_profile(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, &ext::open_panel("Counter"));
    assert!(mentions(&sim, "**bold** <b>tag</b> [link](http://x)"));
}
