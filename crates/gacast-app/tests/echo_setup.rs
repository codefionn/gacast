//! The echo setup through the app, on a synthetic room: it runs on the default devices by
//! name, makes a profile, keeps it for the account across a restart, and forgets it on
//! request. When the system's default changes to other devices the profile stays theirs,
//! and it applies again when the default comes back. On Synapse and Conduit, with no
//! exclusions.

mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use common::*;
use gacast_app::{AudioBackend, DefaultsChanged, SecretStoreChoice};
use gacast_core::{Command, EchoSetupRun, Speaker};
use gacast_media::{AudioSink, AudioSource, EchoRoom, RoomPath};
use gacast_platform::MemorySecretStore;
use gacast_testbed::{ServerKind, Testbed};

const MIC: &str = "Room microphone";
const SPEAKERS: &str = "Room speakers";

/// The input and the output the system uses by default.
type Pair = (String, String);

/// The system's default devices as the test sets them, and whom to tell of a change.
#[derive(Clone)]
struct Defaults(Arc<Mutex<(Pair, Option<DefaultsChanged>)>>);

impl Defaults {
    fn new() -> Self {
        Self(Arc::new(Mutex::new((
            (MIC.to_owned(), SPEAKERS.to_owned()),
            None,
        ))))
    }

    fn get(&self) -> Pair {
        self.0.lock().unwrap().0.clone()
    }

    /// The system makes `input` and `output` its default.
    fn switch(&self, input: &str, output: &str) {
        let mut d = self.0.lock().unwrap();
        d.0 = (input.to_owned(), output.to_owned());
        if let Some(changed) = d.1.as_mut() {
            changed(Some(input.to_owned()), Some(output.to_owned()));
        }
    }
}

/// A room with two speakers: the left close to the microphone, the right further away.
struct Room(EchoRoom, Defaults);

impl AudioBackend for Room {
    fn inputs(&self) -> Vec<String> {
        vec![MIC.to_owned()]
    }

    fn outputs(&self) -> Vec<String> {
        vec![SPEAKERS.to_owned()]
    }

    fn source(&self, _device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
        Ok(self.0.microphone())
    }

    fn sink(&self, _device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
        Ok(self.0.speakers())
    }

    fn default_input(&self) -> Option<String> {
        Some(self.1.get().0)
    }

    fn default_output(&self) -> Option<String> {
        Some(self.1.get().1)
    }

    fn watch_defaults(&self, mut changed: DefaultsChanged) -> Option<Box<dyn Send>> {
        let (input, output) = self.1.get();
        changed(Some(input), Some(output));
        self.1.0.lock().unwrap().1 = Some(changed);
        Some(Box::new(()))
    }
}

fn room(defaults: &Defaults) -> Option<Arc<dyn AudioBackend>> {
    let path = |delay_ms, gain| RoomPath {
        delay_ms,
        gain,
        reflection_ms: 10.0,
    };
    Some(Arc::new(Room(
        EchoRoom::new(path(35.0, 0.3), path(60.0, 0.15), true).with_noise(2.0),
        defaults.clone(),
    )))
}

fn devices(app: &Session) -> Option<(String, String)> {
    app.handle.ui().with_state(|s| s.echo_devices())
}

fn profiles(app: &Session) -> Vec<gacast_core::EchoProfile> {
    app.handle.ui().with_state(|s| s.echo.profiles.clone())
}

fn the_echo_setup_makes_and_keeps_a_profile(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemorySecretStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    let defaults = Defaults::new();
    let made = {
        let mut app = open_with_audio(dir.path(), choice(), None, room(&defaults));
        app.submit_login(
            tb.homeserver_url().as_str(),
            "alice",
            "pw-alice-1",
            "Sign in",
        );
        app.wait_for("signed in", |s| s.ready());
        app.wait_for("the default devices", |s| {
            s.handle.ui().with_state(|st| st.echo_devices().is_some())
        });
        {
            let ui = app.handle.ui();
            // The user chose "default": the setup names the devices it is now.
            assert_eq!(ui.with_state(|s| s.audio.input.clone()), None);
            ui.dispatch(Command::StartEchoSetup);
            assert!(ui.with_state(|s| s.echo_setup_running()));
        }
        app.wait_for("the echo profile", |s| {
            s.handle.ui().with_state(|st| st.echo_profile().is_some())
        });
        let ui = app.handle.ui();
        let profile = ui.with_state(|s| s.echo_profile().cloned()).unwrap();
        assert_eq!(ui.with_state(|s| s.echo.run.clone()), EchoSetupRun::Idle);
        assert_eq!(
            (profile.input.as_str(), profile.output.as_str()),
            (MIC, SPEAKERS)
        );
        let speakers: Vec<_> = profile.speakers.iter().map(|s| s.speaker).collect();
        assert_eq!(speakers, vec![Speaker::Left, Speaker::Right]);
        let (left, right) = (profile.speakers[0], profile.speakers[1]);
        assert!(left.heard && right.heard, "{profile:#?}");
        assert!(left.delay_ms.abs_diff(35) <= 2, "{profile:#?}");
        assert!(right.delay_ms.abs_diff(60) <= 2, "{profile:#?}");
        assert!(left.level_db > right.level_db, "{profile:#?}");
        let last = profile.rounds.last().expect("a check round");
        assert!(last.good, "{profile:#?}");
        assert!(profile.rounds.len() <= 3);
        // AEC3 finds where the echo starts in each call; the filter spans both speakers.
        assert_eq!(profile.tuning.delay_ms, None);
        assert!(profile.tuning.length_ms >= 60 - 35, "{profile:#?}");

        // A headset becomes the system's default: the profile stays with the devices it
        // was made for, and comes back with them.
        defaults.switch("Headset microphone", "Headset");
        app.wait_for("the headset as the default", |s| {
            devices(s) == Some(("Headset microphone".into(), "Headset".into()))
        });
        let ui = app.handle.ui();
        assert_eq!(ui.with_state(|s| s.echo_profile().cloned()), None);
        assert_eq!(
            ui.with_state(|s| s.other_echo_profiles().cloned().collect::<Vec<_>>()),
            vec![profile.clone()]
        );
        defaults.switch(MIC, SPEAKERS);
        app.wait_for("the room's devices as the default again", |s| {
            s.handle.ui().with_state(|st| st.echo_profile().is_some())
        });
        // Give the background write a moment before the restart.
        std::thread::sleep(Duration::from_secs(1));
        profile
    };
    {
        let mut app = open_with_audio(dir.path(), choice(), None, room(&defaults));
        app.wait_for("the stored echo profile", |s| !profiles(s).is_empty());
        assert_eq!(profiles(&app), vec![made.clone()]);
        app.wait_for("the default devices", |s| {
            s.handle.ui().with_state(|st| st.echo_profile().is_some())
        });
        // A cancelled run leaves the profile as it was.
        let ui = app.handle.ui();
        ui.dispatch(Command::StartEchoSetup);
        ui.dispatch(Command::CancelEchoSetup);
        assert_eq!(ui.with_state(|s| s.echo.run.clone()), EchoSetupRun::Idle);
        ui.dispatch(Command::RemoveEchoProfile {
            input: MIC.into(),
            output: SPEAKERS.into(),
        });
        assert!(profiles(&app).is_empty());
        std::thread::sleep(Duration::from_secs(1));
    }
    let mut app = open_with_audio(dir.path(), choice(), None, room(&defaults));
    app.wait_for("signed in again", |s| s.ready());
    app.wait_for("the default devices", |s| {
        s.handle.ui().with_state(|st| st.echo_devices().is_some())
    });
    for _ in 0..50 {
        app.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(profiles(&app).is_empty(), "the profile stays forgotten");
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(the_echo_setup_makes_and_keeps_a_profile);
