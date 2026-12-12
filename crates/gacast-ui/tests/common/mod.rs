//! Shared test helpers. The schnellui signal runtime is process-global, so
//! every test takes the lock and runs one at a time.

#![allow(dead_code)]

use std::sync::{Mutex, MutexGuard};

use gacast_core::Core;
use gacast_ui::{RecordingSink, Ui};
use schnellui::a11y::{A11yNodeDump, A11yTreeDump};
use schnellui::testing::Simulator;

static SERIAL: Mutex<()> = Mutex::new(());

/// The raw text of an external error, as a message: shown as it is, in every language.
#[allow(dead_code)]
pub fn raw(text: &str) -> gacast_core::Message {
    gacast_core::Message::with_error("err.external", text)
}

pub fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub const WIDTH: u32 = 1100;
pub const HEIGHT: u32 = 700;

/// A simulator running the UI over `core`, plus the sink that records clicks.
pub fn start(mut core: Core) -> (Ui, Simulator, RecordingSink) {
    // The accounts have no email or phone number, as the server already said, so opening
    // Settings asks the server nothing.
    if let (None, Some(account)) = (
        &core.state().threepids.list,
        core.state().active_account.clone(),
    ) {
        core.apply(gacast_core::Event::ThreePidsLoaded {
            account,
            list: Vec::new(),
        });
    }
    let sink = RecordingSink::new();
    let ui = Ui::new(core, sink.clone());
    // The tests find widgets by their English names.
    ui.set_language(gacast_ui::Language::En, None);
    ui.set_clipboard(gacast_ui::MemoryClipboard::new());
    let mut sim = Simulator::new(ui.mount(WIDTH, HEIGHT, 1.0));
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

/// Syncs regions and runs frames until rows are mounted.
pub fn settle(ui: &Ui, sim: &mut Simulator) {
    for _ in 0..4 {
        ui.sync(sim.app_mut());
        sim.frame();
        gacast_ui::scenario::history_starts(ui);
    }
}

/// Every node in tree order.
pub fn flatten(tree: &A11yTreeDump) -> Vec<&A11yNodeDump> {
    fn walk<'a>(node: &'a A11yNodeDump, out: &mut Vec<&'a A11yNodeDump>) {
        out.push(node);
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = &tree.root {
        walk(root, &mut out);
    }
    out
}

/// Names of every button in tree order.
pub fn button_names(sim: &Simulator) -> Vec<String> {
    flatten(&sim.tree())
        .into_iter()
        .filter(|n| n.role == "button")
        .filter_map(|n| n.name.clone())
        .collect()
}

/// Clicks like a user, then syncs regions and settles.
pub fn click(ui: &Ui, sim: &mut Simulator, role: schnellui::a11y::Role, name: &str) {
    sim.click(role, Some(name))
        .unwrap_or_else(|e| panic!("click {name:?}: {e}"));
    settle(ui, sim);
}

/// Opens Settings from the rail and clicks `tab`, like a user does.
pub fn open_tab(ui: &Ui, sim: &mut Simulator, tab: gacast_ui::SettingsTab) {
    click(
        ui,
        sim,
        schnellui::a11y::Role::Button,
        gacast_ui::names::sidebar::PROFILE,
    );
    click(ui, sim, schnellui::a11y::Role::Tab, tab.label());
}

/// Types into a field by replacing its value.
pub fn type_into(ui: &Ui, sim: &mut Simulator, name: &str, value: &str) {
    let id = sim
        .find(schnellui::a11y::Role::TextInput, Some(name))
        .or_else(|_| sim.find(schnellui::a11y::Role::PasswordInput, Some(name)))
        .unwrap_or_else(|e| panic!("field {name:?}: {e}"));
    sim.app_mut().set_text_value(id, value);
    settle(ui, sim);
}

/// True if any node's name or value contains `needle`.
pub fn mentions(sim: &Simulator, needle: &str) -> bool {
    flatten(&sim.tree()).into_iter().any(|n| {
        n.name.as_deref().is_some_and(|s| s.contains(needle))
            || n.value.as_deref().is_some_and(|s| s.contains(needle))
    })
}

pub const SERVER: &str = "https://synapse.test";

/// Types the server, clicks Continue and answers discovery with `methods`.
pub fn discover(ui: &Ui, sim: &mut Simulator, methods: Vec<gacast_core::LoginMethod>) {
    type_into(ui, sim, "Homeserver", SERVER);
    click(ui, sim, schnellui::a11y::Role::Button, "Continue");
    ui.apply_event(gacast_core::Event::ServerDiscovered {
        server: SERVER.to_owned(),
        methods,
    });
    settle(ui, sim);
}

/// Gets to the password form of a server that offers passwords and open registration.
pub fn to_password_form(ui: &Ui, sim: &mut Simulator) {
    discover(
        ui,
        sim,
        vec![
            gacast_core::LoginMethod::Password,
            gacast_core::LoginMethod::Register(gacast_core::Signup {
                flows: vec![vec![gacast_core::SignupStage::Dummy]],
                policies: vec![],
            }),
        ],
    );
}

/// What the sink received, without the request for room versions that opening the New room
/// dialog sends.
#[allow(dead_code)]
pub fn sent(sink: &gacast_ui::RecordingSink) -> Vec<gacast_core::Command> {
    sink.commands()
        .into_iter()
        .filter(|c| *c != gacast_core::Command::AskRoomOffers)
        // The open timeline asks for older pages on its own while its top is in view.
        .filter(|c| !matches!(c, gacast_core::Command::LoadOlder { .. }))
        .collect()
}
