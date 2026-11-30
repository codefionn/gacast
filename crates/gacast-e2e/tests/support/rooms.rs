//! Helpers for the room and space management tests in `rooms.rs`. They are copied from
//! `e2e.rs`, trimmed to what these tests use, plus a few for setting rooms up from a bare SDK
//! client and for steps that need more than two people.

#![allow(dead_code)]

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use gacast_app::{AppConfig, AppHandle, PlatformVideo, SecretStoreChoice};
use gacast_platform::{MemorySecretStore, SyntheticCamera, SyntheticScreen};
use gacast_testbed::{ServerKind, Testbed};
use matrix_sdk::ruma::{
    OwnedRoomId, OwnedServerName, RoomId, RoomVersionId, UserId,
    api::client::room::{
        Visibility,
        create_room::v3::{CreationContent, Request as CreateRoom, RoomPreset},
        upgrade_room::v3::Request as UpgradeRoom,
    },
    events::{
        InitialStateEvent,
        room::join_rules::{JoinRule, RoomJoinRulesEventContent},
        space::child::SpaceChildEventContent,
    },
    room::RoomType,
    serde::Raw,
};
use schnellui::{
    a11y::{A11yNodeDump, A11yTreeDump, Role},
    accesskit_action::Action,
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

pub struct Session {
    pub sim: Simulator,
    pub handle: AppHandle,
}

/// The app on `dir`, with a grey synthetic camera and screen and no audio devices, so no test
/// touches this machine's own.
pub fn open(dir: &Path) -> Session {
    let mut config = AppConfig::new(dir);
    config.video = Arc::new(PlatformVideo::new(
        SyntheticCamera::new(GREY),
        SyntheticScreen::new(GREY),
    ));
    config.secret_store = SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default()));
    config.audio = Arc::new(gacast_app::testing::NoAudio::default());
    let (app, handle) = gacast_app::build(config);
    let mut s = Session {
        sim: Simulator::new(app),
        handle,
    };
    s.step();
    s
}

pub fn dump_text(dump: &A11yTreeDump) -> String {
    format!("{dump:#?}")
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

    /// Waits for the button `name`, then clicks it.
    pub fn wait_and_click(&mut self, name: &str) {
        self.wait_for_button(name);
        self.click(name);
    }

    /// Opens the settings of the open room from its header's Room options menu.
    pub fn open_room_settings(&mut self) {
        self.wait_and_click(gacast_ui::names::members::ROOM_MENU);
        self.click_role(Role::MenuItem, gacast_ui::names::room_settings::OPEN);
    }

    /// Gives the field `name` the keyboard and presses Enter, as a person saves a room's
    /// name or topic.
    pub fn submit(&mut self, name: &str) {
        self.sim
            .focus(Role::TextInput, Some(name))
            .unwrap_or_else(|e| panic!("focus {name:?}: {e}\n{}", dump_text(&self.sim.tree())));
        self.sim.key(schnellui::UiKey::Enter);
        self.settle();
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

    /// Opens the context menu of the row button `row`, as a secondary click does.
    pub fn open_menu(&mut self, row: &str) {
        let opened = self
            .sim
            .action(Action::ShowContextMenu, Role::Button, Some(row), None)
            .unwrap_or_else(|e| panic!("menu of {row:?}: {e}\n{}", dump_text(&self.sim.tree())));
        // A widget without a menu takes the action and opens nothing.
        assert!(
            opened,
            "no menu opened on {row:?}\n{}",
            dump_text(&self.sim.tree())
        );
        self.settle();
    }

    /// Types the server, the user and the password, and clicks Sign in.
    pub fn sign_in(&mut self, homeserver: &str, user: &str, password: &str) {
        self.type_into("Homeserver", homeserver);
        self.click("Continue");
        self.wait_for("the sign-in methods", |d| {
            has_node(d, Role::Button, |n| n == "Change server")
        });
        self.type_into("Username", user);
        self.type_into("Password", password);
        self.click("Sign in");
    }

    /// Opens the homeserver's room list and the room `room` in it.
    pub fn open_room(&mut self, room: &str) {
        self.click_starting_with("Rooms on ");
        self.wait_and_click(room);
        self.wait_for(&format!("the composer of {room}"), |d| {
            has_node(d, Role::MultilineTextInput, |n| n == "Message")
        });
    }

    /// Opens the member list of the open room.
    pub fn open_members(&mut self) {
        self.click_starting_with("Members");
        self.wait_for("the member list", |d| {
            has_node(d, Role::Button, |n| n == "Close member list")
        });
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
}

/// Steps every session until `pred` holds on each one's dump (indexed like `sessions`).
pub fn wait_all(
    sessions: &mut [&mut Session],
    what: &str,
    mut pred: impl FnMut(usize, &A11yTreeDump) -> bool,
) {
    let start = Instant::now();
    loop {
        let mut all = true;
        let mut dumps = Vec::new();
        for (i, s) in sessions.iter_mut().enumerate() {
            s.step();
            let d = s.sim.tree();
            all &= pred(i, &d);
            dumps.push(d);
        }
        if all {
            return;
        }
        assert!(
            start.elapsed() < TIMEOUT,
            "timeout waiting for {what}; dumps:\n{}",
            dumps
                .iter()
                .map(dump_text)
                .collect::<Vec<_>>()
                .join("\n----\n")
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn walk(dump: &A11yTreeDump, mut f: impl FnMut(&A11yNodeDump)) {
    let mut stack: Vec<_> = dump.root.iter().collect();
    while let Some(n) = stack.pop() {
        f(n);
        stack.extend(n.children.iter());
    }
}

/// Every node in tree order.
pub fn in_order(dump: &A11yTreeDump) -> Vec<&A11yNodeDump> {
    fn go<'a>(n: &'a A11yNodeDump, out: &mut Vec<&'a A11yNodeDump>) {
        out.push(n);
        for c in &n.children {
            go(c, out);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = &dump.root {
        go(root, &mut out);
    }
    out
}

/// The English catalog text of `id`.
pub fn en(id: &str) -> String {
    gacast_ui::i18n::messages(gacast_ui::Language::En)
        .remove(id)
        .unwrap_or_else(|| panic!("no English text {id}"))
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

/// The value of the first node of `role` called `name`.
pub fn value_of(dump: &A11yTreeDump, role: Role, name: &str) -> Option<String> {
    in_order(dump)
        .into_iter()
        .find(|n| n.role == role.label() && n.name.as_deref() == Some(name))
        .and_then(|n| n.value.clone())
}

/// True if any node's name or value contains `needle`.
pub fn mentions(dump: &A11yTreeDump, needle: &str) -> bool {
    let mut found = false;
    walk(dump, |n| {
        found |= n
            .name
            .iter()
            .chain(n.value.iter())
            .any(|t| t.contains(needle));
    });
    found
}

// ---- setup through bare SDK clients ----

/// Registers `user` with the password `pw-<user>-1` and gives them `name` as display name,
/// from a bare SDK client that the test keeps for setting rooms up.
pub async fn person(
    tb: &Testbed,
    server: ServerKind,
    user: &str,
    name: &str,
) -> matrix_sdk::Client {
    let pw = password(user);
    tb.homeserver(server)
        .unwrap()
        .register_user(user, &pw)
        .await
        .unwrap();
    let client = matrix_sdk::Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .unwrap();
    client
        .matrix_auth()
        .login_username(user, &pw)
        .send()
        .await
        .unwrap();
    client.account().set_display_name(Some(name)).await.unwrap();
    client.sync_once(Default::default()).await.unwrap();
    client
}

pub fn password(user: &str) -> String {
    format!("pw-{user}-1")
}

/// Opens the app in `dir` and signs `user` in. Waits until the home screen shows.
pub fn signed_in(tb: &Testbed, dir: &Path, user: &str) -> Session {
    let mut s = open(dir);
    s.sign_in(tb.homeserver_url().as_str(), user, &password(user));
    s.wait_for(&format!("{user} signed in"), |d| {
        has_node(d, Role::Button, |n| n == "Add")
    });
    s
}

/// A room made by `client`: public (published to the directory with `publish`) and joinable
/// by anyone, or with the join rule `knock`.
pub async fn make_room(
    client: &matrix_sdk::Client,
    name: &str,
    knock: bool,
    publish: bool,
) -> OwnedRoomId {
    let mut req = CreateRoom::new();
    req.name = Some(name.into());
    req.preset = Some(RoomPreset::PublicChat);
    if publish {
        req.visibility = Visibility::Public;
    }
    if knock {
        req.initial_state.push(
            InitialStateEvent::with_empty_state_key(RoomJoinRulesEventContent::new(
                JoinRule::Knock,
            ))
            .to_raw_any(),
        );
    }
    client.create_room(req).await.unwrap().room_id().to_owned()
}

/// A public space made by `client`.
pub async fn make_space(client: &matrix_sdk::Client, name: &str) -> OwnedRoomId {
    let mut req = CreateRoom::new();
    req.name = Some(name.into());
    req.preset = Some(RoomPreset::PublicChat);
    let mut content = CreationContent::new();
    content.room_type = Some(RoomType::Space);
    req.creation_content = Some(Raw::new(&content).unwrap());
    client.create_room(req).await.unwrap().room_id().to_owned()
}

/// `client` adds `child` to `space` with an `m.space.child` event.
pub async fn add_child(client: &matrix_sdk::Client, space: &RoomId, child: &RoomId, server: &str) {
    let via: OwnedServerName = server.try_into().unwrap();
    room(client, space)
        .await
        .send_state_event_for_key(child, SpaceChildEventContent::new(vec![via]))
        .await
        .unwrap();
}

/// `client`'s handle of `id`, after a sync when it does not know the room yet.
pub async fn room(client: &matrix_sdk::Client, id: &RoomId) -> matrix_sdk::Room {
    if let Some(r) = client.get_room(id) {
        return r;
    }
    client.sync_once(Default::default()).await.unwrap();
    client.get_room(id).expect("the client knows the room")
}

pub async fn join(client: &matrix_sdk::Client, id: &RoomId) {
    client.join_room_by_id(id).await.unwrap();
}

pub async fn invite(client: &matrix_sdk::Client, id: &RoomId, user: &str) {
    room(client, id)
        .await
        .invite_user_by_id(&UserId::parse(user).unwrap())
        .await
        .unwrap();
}

/// Upgrades `id` through `POST /rooms/{id}/upgrade`; returns the new room.
pub async fn upgrade(client: &matrix_sdk::Client, id: &RoomId) -> OwnedRoomId {
    client
        .send(UpgradeRoom::new(id.to_owned(), RoomVersionId::V10))
        .await
        .unwrap()
        .replacement_room
}

/// The full id of `user` on the testbed.
pub fn uid(tb: &Testbed, user: &str) -> String {
    format!("@{user}:{}", tb.server_name())
}
