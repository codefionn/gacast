//! Helpers for the messaging e2e tests in `tests/messages.rs`. Most are copies of the ones in
//! `tests/e2e.rs`, which are private to that test binary. The new ones find and click a node by
//! its a11y id, so a test can pick one message's actions out of many.

#![allow(dead_code)] // not every test binary that includes this uses every helper

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use gacast_app::{AppConfig, AppHandle, PlatformVideo, SecretStoreChoice};
use gacast_platform::{Browser, BrowserError, MemorySecretStore, SyntheticCamera, SyntheticScreen};
use gacast_testbed::{ServerKind, Testbed};
use schnellui::{
    FocusedInputEvent, FocusedInputResult, RawInputState, RawKeyEvent, RawModifiers,
    a11y::{
        A11yNodeDump, A11yTreeDump, Role,
        accesskit_reexport::{Action, ActionRequest, NodeId, TreeId},
    },
    raw_keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey},
    testing::Simulator,
};

pub const TIMEOUT: Duration = Duration::from_secs(90);

const GREY: [u8; 4] = [128, 128, 128, 255];

static SERIAL: Mutex<()> = Mutex::new(());

/// The schnellui signal runtime is process-global: one app at a time.
pub fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// A browser that only remembers what it was asked to open.
#[derive(Default)]
pub struct RecordingBrowser {
    opened: Mutex<Vec<url::Url>>,
}

impl RecordingBrowser {
    pub fn opened(&self) -> Vec<url::Url> {
        self.opened.lock().unwrap().clone()
    }
}

impl Browser for RecordingBrowser {
    fn open(&self, url: &url::Url) -> Result<(), BrowserError> {
        self.opened.lock().unwrap().push(url.clone());
        Ok(())
    }
}

pub struct Session {
    pub sim: Simulator,
    pub handle: AppHandle,
}

/// Opens the app on `dir` with a memory secret store, a grey synthetic camera and screen, no
/// audio devices, and `browser` in place of the system browser.
pub fn open(dir: &Path, browser: Arc<dyn Browser>) -> Session {
    let mut config = AppConfig::new(dir);
    config.video = Arc::new(PlatformVideo::new(
        SyntheticCamera::new(GREY),
        SyntheticScreen::new(GREY),
    ));
    config.secret_store = memory_store();
    config.browser = browser;
    config.audio = Arc::new(gacast_app::testing::NoAudio::default());
    let (app, handle) = gacast_app::build(config);
    let mut s = Session {
        sim: Simulator::new(app),
        handle,
    };
    s.step();
    s
}

pub fn memory_store() -> SecretStoreChoice {
    SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default()))
}

pub fn dump_text(dump: &A11yTreeDump) -> String {
    format!("{dump:#?}")
}

pub fn walk(dump: &A11yTreeDump, mut f: impl FnMut(&A11yNodeDump)) {
    let mut stack: Vec<_> = dump.root.iter().collect();
    while let Some(n) = stack.pop() {
        f(n);
        stack.extend(n.children.iter());
    }
}

/// The English catalog text of `id`.
pub fn en(id: &str) -> String {
    gacast_ui::i18n::messages(gacast_ui::Language::En)
        .remove(id)
        .unwrap_or_else(|| panic!("no English text {id}"))
}

/// The English text of `id` with each `{key}` replaced.
pub fn en_with(id: &str, args: &[(&str, &str)]) -> String {
    let mut text = en(id);
    for (key, value) in args {
        text = text.replace(&format!("{{{key}}}"), value);
    }
    text
}

pub fn has_text(dump: &A11yTreeDump, text: &str) -> bool {
    count_text(dump, text) > 0
}

pub fn count_text(dump: &A11yTreeDump, text: &str) -> usize {
    let mut count = 0;
    walk(dump, |n| {
        count += usize::from(n.name.as_deref() == Some(text) || n.value.as_deref() == Some(text));
    });
    count
}

pub fn has_node(dump: &A11yTreeDump, role: Role, name: impl Fn(&str) -> bool) -> bool {
    let mut found = false;
    walk(dump, |n| {
        if n.role == role.label() && n.name.as_deref().is_some_and(&name) {
            found = true;
        }
    });
    found
}

/// Whether any node, of any role, has a name that `name` accepts.
pub fn has_name(dump: &A11yTreeDump, name: impl Fn(&str) -> bool) -> bool {
    let mut found = false;
    walk(dump, |n| found |= n.name.as_deref().is_some_and(&name));
    found
}

/// Whether a node's name or value is one that `pred` accepts.
pub fn has_label(dump: &A11yTreeDump, pred: impl Fn(&str) -> bool) -> bool {
    let mut found = false;
    walk(dump, |n| {
        found |= n.name.iter().chain(n.value.iter()).any(|t| pred(t));
    });
    found
}

pub fn mentions(dump: &A11yTreeDump, needle: &str) -> bool {
    count_mentions(dump, needle) > 0
}

/// How many nodes have `needle` in their name or value.
pub fn count_mentions(dump: &A11yTreeDump, needle: &str) -> usize {
    let mut count = 0;
    walk(dump, |n| {
        count += usize::from(
            n.name
                .iter()
                .chain(n.value.iter())
                .any(|t| t.contains(needle)),
        );
    });
    count
}

/// The id of the one node under the deepest node that holds both a node mentioning `text` and
/// exactly one button called `button`: the button of the row that shows `text`.
pub fn button_near(dump: &A11yTreeDump, text: &str, button: &str) -> Option<u64> {
    fn visit(n: &A11yNodeDump, text: &str, button: &str) -> (bool, Vec<u64>, Option<u64>) {
        let mut has = n
            .name
            .iter()
            .chain(n.value.iter())
            .any(|t| t.contains(text));
        let mut buttons = Vec::new();
        if n.role == Role::Button.label() && n.name.as_deref() == Some(button) {
            buttons.push(n.id);
        }
        for child in &n.children {
            let (child_has, child_buttons, found) = visit(child, text, button);
            if found.is_some() {
                return (true, Vec::new(), found);
            }
            has |= child_has;
            buttons.extend(child_buttons);
        }
        let found = (has && buttons.len() == 1).then(|| buttons[0]);
        (has, buttons, found)
    }
    dump.root
        .iter()
        .find_map(|root| visit(root, text, button).2)
}

/// The id of the first node, of any role, whose name `name` accepts, under the first node
/// called `within` when given.
pub fn node_id(
    dump: &A11yTreeDump,
    within: Option<&str>,
    name: impl Fn(&str) -> bool,
) -> Option<u64> {
    fn find<'a>(
        n: &'a A11yNodeDump,
        pred: &dyn Fn(&A11yNodeDump) -> bool,
    ) -> Option<&'a A11yNodeDump> {
        if pred(n) {
            return Some(n);
        }
        n.children.iter().find_map(|c| find(c, pred))
    }
    let roots: Vec<&A11yNodeDump> = match within {
        Some(container) => dump
            .root
            .iter()
            .filter_map(|r| find(r, &|n| n.name.as_deref() == Some(container)))
            .collect(),
        None => dump.root.iter().collect(),
    };
    roots.into_iter().find_map(|r| {
        find(r, &|n| {
            !n.actions.is_empty() && n.name.as_deref().is_some_and(&name)
        })
        .map(|n| n.id)
    })
}

/// Steps both sessions until `pred` holds on each one's dump.
pub fn wait_both(
    a: &mut Session,
    b: &mut Session,
    what: &str,
    mut pred_a: impl FnMut(&A11yTreeDump) -> bool,
    mut pred_b: impl FnMut(&A11yTreeDump) -> bool,
) {
    let start = Instant::now();
    loop {
        a.step();
        b.step();
        let (da, db) = (a.sim.tree(), b.sim.tree());
        if pred_a(&da) && pred_b(&db) {
            return;
        }
        assert!(
            start.elapsed() < TIMEOUT,
            "timeout waiting for {what}; alice:\n{}\nbob:\n{}",
            dump_text(&da),
            dump_text(&db)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Session {
    /// What the window host does each frame: pump adapter events, then draw.
    pub fn step(&mut self) {
        self.handle.sync(self.sim.app_mut());
        self.sim.frame();
    }

    pub fn settle(&mut self) {
        for _ in 0..4 {
            self.step();
        }
    }

    /// Steps until `pred` holds on the a11y dump; fails with the last dump.
    pub fn wait_for(&mut self, what: &str, mut pred: impl FnMut(&A11yTreeDump) -> bool) {
        let start = Instant::now();
        loop {
            self.step();
            let dump = self.sim.tree();
            if pred(&dump) {
                return;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "timeout waiting for {what}; last a11y dump:\n{}",
                dump_text(&dump)
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Steps until `pred` holds on core's state.
    pub fn wait_state(&mut self, what: &str, pred: impl Fn(&gacast_core::AppState) -> bool) {
        let start = Instant::now();
        loop {
            self.step();
            if self.handle.ui().with_state(&pred) {
                return;
            }
            assert!(
                start.elapsed() < TIMEOUT,
                "timeout waiting for {what}; last a11y dump:\n{}",
                dump_text(&self.sim.tree())
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn wait_for_button(&mut self, name: &str) {
        self.wait_for(&format!("button {name:?}"), |d| {
            has_node(d, Role::Button, |n| n == name)
        });
    }

    pub fn click(&mut self, name: &str) {
        self.click_role(Role::Button, name);
    }

    pub fn click_role(&mut self, role: Role, name: &str) {
        self.sim
            .click(role, Some(name))
            .unwrap_or_else(|e| panic!("click {name:?}: {e}\n{}", dump_text(&self.sim.tree())));
        self.settle();
    }

    /// Clicks the node with the a11y id `id`, as a screen reader would.
    pub fn click_id(&mut self, id: u64) {
        let handled = self.sim.app_mut().dispatch_action(&ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: NodeId(id),
            data: None,
        });
        assert!(handled, "the click on node {id} was not taken");
        self.settle();
    }

    /// Waits for a clickable node whose name `name` accepts, under `within` when given, and
    /// clicks it.
    pub fn click_where(&mut self, what: &str, within: Option<&str>, name: impl Fn(&str) -> bool) {
        self.wait_for(what, |d| node_id(d, within, &name).is_some());
        let id = node_id(&self.sim.tree(), within, &name).expect("the node is there");
        self.click_id(id);
    }

    /// Opens the actions of the message that shows `text`.
    pub fn open_actions_of(&mut self, text: &str) {
        let actions = en("message.actions");
        self.wait_for(&format!("the actions of {text:?}"), |d| {
            button_near(d, text, &actions).is_some()
        });
        let id = button_near(&self.sim.tree(), text, &actions).expect("the button is there");
        self.click_id(id);
    }

    /// Clicks the button whose name starts with `prefix`.
    pub fn click_starting_with(&mut self, prefix: &str) {
        self.wait_for(&format!("a button starting {prefix:?}"), |d| {
            has_node(d, Role::Button, |n| n.starts_with(prefix))
        });
        let name = self
            .sim
            .names(Role::Button)
            .into_iter()
            .find(|n| n.starts_with(prefix))
            .expect("the button is there");
        self.click(&name);
    }

    pub fn type_into(&mut self, name: &str, value: &str) {
        let id = self
            .sim
            .find(Role::TextInput, Some(name))
            .or_else(|_| self.sim.find(Role::PasswordInput, Some(name)))
            .unwrap_or_else(|e| panic!("field {name:?}: {e}\n{}", dump_text(&self.sim.tree())));
        self.sim.app_mut().set_text_value(id, value);
        self.settle();
    }

    /// Focuses the field `name` and types `value` key by key, as a person would.
    pub fn type_keys_into(&mut self, name: &str, value: &str) {
        self.sim
            .focus(Role::TextInput, Some(name))
            .unwrap_or_else(|e| panic!("field {name:?}: {e}\n{}", dump_text(&self.sim.tree())));
        self.sim.type_text(value);
        self.settle();
    }

    /// Step 1 of sign-in: the server, then the methods.
    pub fn pick_server(&mut self, homeserver: &str) {
        self.type_into("Homeserver", homeserver);
        self.click("Continue");
        self.wait_for("the sign-in methods", |d| {
            has_node(d, Role::Button, |n| n == "Change server")
        });
    }

    pub fn submit_login(&mut self, homeserver: &str, user: &str, password: &str, button: &str) {
        self.pick_server(homeserver);
        self.type_into("Username", user);
        self.type_into("Password", password);
        self.click(button);
    }

    /// Puts the focus in the room's composer.
    pub fn focus_composer(&mut self) {
        self.sim
            .focus(Role::MultilineTextInput, Some("Message"))
            .unwrap_or_else(|e| panic!("composer: {e}\n{}", dump_text(&self.sim.tree())));
    }

    /// Types into the composer and presses Enter, as a window would.
    pub fn send_from_composer(&mut self, text: &str) {
        self.focus_composer();
        self.sim.type_text(text);
        self.enter_in_composer();
    }

    /// Replaces the composer's text with `text`, as a paste over a selection would, and
    /// presses Enter.
    pub fn replace_and_send(&mut self, text: &str) {
        let id = self
            .sim
            .find(Role::MultilineTextInput, Some("Message"))
            .unwrap_or_else(|e| panic!("composer: {e}\n{}", dump_text(&self.sim.tree())));
        self.sim.app_mut().set_text_value(id, text);
        self.settle();
        self.focus_composer();
        self.enter_in_composer();
    }

    /// Presses Enter in the focused composer and checks that it took it.
    pub fn enter_in_composer(&mut self) {
        let result = self.press_enter();
        assert!(result.is_handled(), "Enter was not taken by the composer");
        self.settle();
    }

    /// Presses Enter in the focused widget.
    pub fn press_enter(&mut self) -> FocusedInputResult {
        let enter = RawKeyEvent {
            logical_key: Key::Named(NamedKey::Enter),
            physical_key: PhysicalKey::Code(KeyCode::Enter),
            key_without_modifiers: Key::Named(NamedKey::Enter),
            location: KeyLocation::Standard,
            modifiers: RawModifiers::default(),
            state: RawInputState::Pressed,
            repeat: false,
            text: None,
            text_with_all_modifiers: None,
        };
        self.sim
            .app_mut()
            .dispatch_focused_input(FocusedInputEvent::Key(enter))
    }

    pub fn user_id(&self) -> String {
        self.handle.ui().with_state(|s| {
            s.active_account
                .as_ref()
                .expect("signed in")
                .as_str()
                .to_owned()
        })
    }

    /// Goes to the DM list and opens the room whose row name contains `peer`.
    pub fn open_dm_with(&mut self, peer: &str) {
        self.click("Direct messages");
        self.wait_for(&format!("a DM row for {peer}"), |d| {
            has_node(d, Role::Button, |n| {
                n != "Direct messages" && n.contains(peer)
            })
        });
        let row = self
            .sim
            .names(Role::Button)
            .into_iter()
            .find(|n| n != "Direct messages" && n.contains(peer))
            .expect("the DM row is there");
        self.click(&row);
        self.wait_for_composer();
    }

    pub fn wait_for_composer(&mut self) {
        self.wait_for("the composer", |d| {
            has_node(d, Role::MultilineTextInput, |n| n == "Message")
        });
    }

    /// Sends `count` short messages, then waits until the last one is on the server.
    pub fn send_fillers(&mut self, count: usize) {
        for n in 1..=count {
            self.send_from_composer(&format!("filler {n}"));
        }
        let last = format!("filler {count}");
        self.wait_state("every filler sent", |s| {
            s.timeline.as_ref().is_some_and(|(_, items)| {
                items
                    .iter()
                    .any(|i| i.is_remote() && i.body.text() == Some(last.as_str()))
            })
        });
    }

    /// Creates a room called `name` from the rooms list and waits for its composer. With
    /// `encrypted` false, turns the encryption switch off in the advanced options.
    pub fn create_room(&mut self, name: &str, encrypted: bool) {
        self.click_starting_with("Rooms on ");
        self.wait_for_button("New room");
        self.click("New room");
        self.type_into("Room name", name);
        if !encrypted {
            self.click(&en("create.room.advanced"));
            self.click_role(Role::Switch, &en("create.room.encryption"));
        }
        self.click("Create");
        self.wait_for(&format!("the {name}'s composer"), |d| {
            has_node(d, Role::MultilineTextInput, |n| n == "Message")
                && has_node(d, Role::Button, |n| n == name)
        });
    }
}

/// Registers alice and bob, signs both in, and has alice start a DM that bob accepts and opens.
/// Both are left in the DM. `browsers` are what each one's app opens links with.
pub fn alice_and_bob_in_a_dm(
    rt: &tokio::runtime::Runtime,
    tb: &Testbed,
    server: ServerKind,
    dirs: &(tempfile::TempDir, tempfile::TempDir),
    browsers: (Arc<dyn Browser>, Arc<dyn Browser>),
) -> (Session, Session) {
    for (user, pw) in [("alice", "pw-alice-1"), ("bob", "pw-bob-1")] {
        rt.block_on(tb.homeserver(server).unwrap().register_user(user, pw))
            .unwrap();
    }
    let (mut alice, mut bob) = (
        open(dirs.0.path(), browsers.0),
        open(dirs.1.path(), browsers.1),
    );
    let url = tb.homeserver_url();
    alice.submit_login(url.as_str(), "alice", "pw-alice-1", "Sign in");
    bob.submit_login(url.as_str(), "bob", "pw-bob-1", "Sign in");
    wait_both(
        &mut alice,
        &mut bob,
        "both signed in",
        |d| has_node(d, Role::Button, |n| n == "Add"),
        |d| has_node(d, Role::Button, |n| n == "Add"),
    );
    let bob_id = bob.user_id();
    alice.click("Direct messages");
    alice.click("New message");
    alice.type_into("User ID", &bob_id);
    alice.click("Start");
    alice.wait_for_composer();
    bob.click("Direct messages");
    bob.wait_for("alice's invite", |d| mentions(d, "Invited by"));
    bob.click("Accept");
    bob.wait_for("the DM in bob's list", |d| {
        has_node(d, Role::Button, |n| {
            n != "Direct messages" && n.contains("alice")
        }) && !mentions(d, "Invited by")
    });
    let row = bob
        .sim
        .names(Role::Button)
        .into_iter()
        .find(|n| n != "Direct messages" && n.contains("alice"))
        .expect("a DM row for alice");
    bob.click(&row);
    bob.wait_for_composer();
    (alice, bob)
}

/// The DM setup with browsers that open nothing.
pub fn alice_and_bob(
    rt: &tokio::runtime::Runtime,
    tb: &Testbed,
    server: ServerKind,
    dirs: &(tempfile::TempDir, tempfile::TempDir),
) -> (Session, Session) {
    let browsers: (Arc<dyn Browser>, Arc<dyn Browser>) = (
        Arc::new(RecordingBrowser::default()),
        Arc::new(RecordingBrowser::default()),
    );
    alice_and_bob_in_a_dm(rt, tb, server, dirs, browsers)
}

/// Alice invites bob to her open room through the invite dialog's user directory, and bob
/// accepts from his rooms list. Bob is left on his rooms list.
pub fn alice_invites_bob_to_the_open_room(alice: &mut Session, bob: &mut Session, room: &str) {
    alice.wait_for_button(&en("invite.button"));
    alice.click(&en("invite.button"));
    let before: Vec<String> = alice.sim.names(Role::Button);
    alice.type_into(&en("invite.field"), "bob");
    let fresh = |d: &A11yTreeDump, before: &[String]| {
        let mut hit = None;
        walk(d, |n| {
            if n.role == Role::Button.label()
                && let Some(name) = n.name.as_deref()
                && name.to_lowercase().contains("bob")
                && !before.iter().any(|b| b == name)
            {
                hit = Some(name.to_owned());
            }
        });
        hit
    };
    alice.wait_for("bob in the directory", |d| fresh(d, &before).is_some());
    let row = fresh(&alice.sim.tree(), &before).expect("bob's row");
    alice.click(&row);
    alice.wait_for("bob's profile preview", |d| {
        has_node(d, Role::Group, |n| n == en("invite.preview"))
    });
    alice.click(&en("invite.send"));
    alice.wait_for("the invite dialog closed", |d| {
        !has_node(d, Role::Button, |n| n == en("invite.send"))
    });

    bob.click_starting_with("Rooms on ");
    bob.wait_for(&format!("alice's invite to {room}"), |d| {
        mentions(d, "Invited by") && mentions(d, room)
    });
    bob.click("Accept");
    bob.wait_for(&format!("{room} in bob's list"), |d| {
        has_node(d, Role::Button, |n| n == room) && !mentions(d, "Invited by")
    });
}
