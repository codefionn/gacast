//! Two app instances in a call, through commands, with synthetic audio: the whole chain from
//! `JoinCall` to a tone in the other side's sink, on Synapse and Conduit.
//!
//! No exclusions: every test runs on both servers. Both servers get the call server through
//! the `SetCallServer` command, which Synapse's own advertisement agrees with.
//! The test thread is the UI thread; the app's runtime does the rest.

mod common;

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use common::*;
use gacast_app::{AudioBackend, SecretStoreChoice};
use gacast_core::{
    AccountId, AppState, CallPhase, Command, DenoiseDevice, GpuDevice, GpuKind, RoomId, UserId,
    VoiceGate, VoiceGateMode,
};
use gacast_media::{
    AudioSink, AudioSource, GateMode, GateSettings, RecordingSink, SilenceSource, ToneSource,
};
use gacast_platform::MemorySecretStore;
use gacast_testbed::{ServerKind, Testbed};

/// A tone for a microphone (or silence) and a recording for the speakers.
struct Synthetic {
    hz: Option<f32>,
    /// The tone's peak as a fraction of full scale; `None` is `ToneSource`'s own.
    amplitude: Option<f32>,
    sink: RecordingSink,
}

impl AudioBackend for Synthetic {
    fn inputs(&self) -> Vec<String> {
        vec![]
    }

    fn outputs(&self) -> Vec<String> {
        vec![]
    }

    fn source(&self, _device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
        Ok(match (self.hz, self.amplitude) {
            (Some(hz), Some(a)) => Box::new(ToneSource::with_amplitude(hz, a)),
            (Some(hz), None) => Box::new(ToneSource::new(hz)),
            (None, _) => Box::new(SilenceSource),
        })
    }

    fn sink(&self, _device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
        Ok(Box::new(self.sink.clone()))
    }
}

struct Person {
    app: Session,
    heard: RecordingSink,
    user: String,
    _dir: tempfile::TempDir,
}

fn person(
    rt: &tokio::runtime::Runtime,
    tb: &Testbed,
    server: ServerKind,
    name: &str,
    hz: f32,
) -> Person {
    person_at(rt, tb, server, name, hz, None)
}

/// A person whose tone peaks at `amplitude` of full scale.
fn person_at(
    rt: &tokio::runtime::Runtime,
    tb: &Testbed,
    server: ServerKind,
    name: &str,
    hz: f32,
    amplitude: Option<f32>,
) -> Person {
    let pw = format!("pw-{name}-1");
    rt.block_on(tb.homeserver(server).unwrap().register_user(name, &pw))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let heard = RecordingSink::new();
    let audio = Arc::new(Synthetic {
        hz: Some(hz),
        amplitude,
        sink: heard.clone(),
    });
    let mut app = open_with_audio(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        Some(audio),
    );
    app.submit_login(tb.homeserver_url().as_str(), name, &pw, "Sign in");
    app.wait_for("signed in", |s| s.ready());
    Person {
        app,
        heard,
        user: format!("@{name}:{}", tb.server_name()),
        _dir: dir,
    }
}

impl Person {
    fn send(&self, cmd: Command) {
        self.app.handle.ui().dispatch(cmd);
    }

    fn state<R>(&self, f: impl FnOnce(&AppState) -> R) -> R {
        self.app.handle.ui().with_state(f)
    }
}

/// Steps both apps until `pred` holds.
fn until(a: &mut Person, b: &mut Person, what: &str, pred: impl Fn(&Person, &Person) -> bool) {
    let start = Instant::now();
    loop {
        a.app.step();
        b.app.step();
        if pred(a, b) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "timeout waiting for {what}\nalice: {:#?}\nbob: {:#?}",
            a.state(|s| (s.active_call.clone(), s.calls.clone(), s.errors.clone())),
            b.state(|s| (s.active_call.clone(), s.calls.clone(), s.errors.clone())),
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Alice starts a DM with bob, bob accepts, and both name the call server.
fn dm_and_call_server(alice: &mut Person, bob: &mut Person, tb: &Testbed) -> RoomId {
    alice.send(Command::CreateDm {
        user: UserId::new(bob.user.clone()).unwrap(),
    });
    until(alice, bob, "bob's invite", |_, b| {
        b.state(|s| s.rooms.iter().any(|r| r.is_invited()))
    });
    let room = bob.state(|s| s.rooms.iter().find(|r| r.is_invited()).unwrap().id.clone());
    bob.send(Command::AcceptInvite { room: room.clone() });
    until(alice, bob, "both joined", |a, b| {
        let joined =
            |p: &Person| p.state(|s| s.rooms.iter().any(|r| r.id == room && !r.is_invited()));
        joined(a) && joined(b)
    });
    let url = tb.rtc().unwrap().jwt_url.to_string();
    alice.send(Command::SetCallServer(Some(url.clone())));
    bob.send(Command::SetCallServer(Some(url.clone())));
    until(alice, bob, "the call server is set", |a, b| {
        a.state(|s| s.call_server.is_some()) && b.state(|s| s.call_server.is_some())
    });
    room
}

fn connected(p: &Person, room: &RoomId, others: usize) -> bool {
    p.state(|s| {
        s.active_call.as_ref().is_some_and(|c| {
            c.room == *room && c.state == CallPhase::Connected && c.participants.len() == others + 1
        })
    })
}

/// Alice and bob join the call of their DM. Each sees the other, bob hears alice's tone and
/// alice hears bob's, muting gives silence, and leaving takes alice out of bob's list.
fn two_apps_hear_each_other_and_mute_gives_silence(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    let mut alice = person(&rt, &tb, server, "alice", 440.0);
    let mut bob = person(&rt, &tb, server, "bob", 880.0);
    let room = dm_and_call_server(&mut alice, &mut bob, &tb);

    alice.send(Command::JoinCall { room: room.clone() });
    // The pending op shows in the same frame.
    assert!(alice.state(|s| s.pending.contains(&gacast_core::PendingOp::JoinCall)));
    bob.send(Command::JoinCall { room: room.clone() });
    until(
        &mut alice,
        &mut bob,
        "both connected and seeing each other",
        |a, b| connected(a, &room, 1) && connected(b, &room, 1),
    );
    assert!(alice.state(|s| s.pending.is_empty()));
    // The call is listed for the room, with both members.
    until(
        &mut alice,
        &mut bob,
        "the room shows two members",
        |a, b| {
            let two = |p: &Person| {
                p.state(|s| {
                    s.calls
                        .iter()
                        .any(|c| c.room == room && c.members.len() == 2)
                })
            };
            two(a) && two(b)
        },
    );
    let seen = alice.state(|s| s.active_call.clone().unwrap().participants);
    assert!(
        seen.iter()
            .any(|p| p.user.as_str() == bob.user && p.encrypted),
        "{seen:?}"
    );
    assert!(seen.iter().any(|p| p.user.as_str() == alice.user));

    // Bob hears alice's 440 Hz and alice hears bob's 880 Hz, end-to-end encrypted.
    let (bob_heard, alice_heard) = (bob.heard.clone(), alice.heard.clone());
    until(&mut alice, &mut bob, "the tones arrive", |_, _| {
        bob_heard.hears(440.0) && alice_heard.hears(880.0)
    });

    // Alice mutes: her row says so, and bob's sink goes quiet.
    alice.send(Command::SetMuted(true));
    until(
        &mut alice,
        &mut bob,
        "alice is muted and bob hears silence",
        |a, b| {
            let muted = |p: &Person, who: &str| {
                p.state(|s| {
                    s.active_call
                        .as_ref()
                        .and_then(|c| c.participants.iter().find(|x| x.user.as_str() == who))
                        .is_some_and(|x| x.muted)
                })
            };
            muted(a, &a.user) && muted(b, &a.user) && bob_heard.silent_for(500)
        },
    );
    // And back.
    alice.send(Command::SetMuted(false));
    until(&mut alice, &mut bob, "bob hears alice again", |_, _| {
        bob_heard.hears(440.0)
    });

    // Alice leaves: core clears her call at once, and bob's lists drop her.
    alice.send(Command::LeaveCall);
    assert!(alice.state(|s| s.active_call.is_none()));
    until(&mut alice, &mut bob, "bob is alone in the call", |_, b| {
        connected(b, &room, 0)
            && b.state(|s| {
                s.calls
                    .iter()
                    .any(|c| c.room == room && c.members.len() == 1)
            })
    });
    until(
        &mut alice,
        &mut bob,
        "alice's view of the room has one member",
        |a, _| {
            a.state(|s| {
                s.calls
                    .iter()
                    .any(|c| c.room == room && c.members.len() == 1)
            })
        },
    );
    bob.send(Command::LeaveCall);
    until(&mut alice, &mut bob, "the call is over", |a, b| {
        a.state(|s| s.calls.is_empty()) && b.state(|s| s.calls.is_empty())
    });
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(two_apps_hear_each_other_and_mute_gives_silence);

/// Alice speaks quietly: her tone is at -40 dBFS RMS. With the gate's threshold under it bob
/// hears her, with the threshold over it bob hears silence, and lowering it lets her through
/// again. All while the call runs.
fn the_voice_gate_keeps_a_quiet_microphone_out_of_the_call(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    // A sine's RMS is its peak over the square root of 2: -40 dBFS RMS.
    let quiet = 10f32.powf(-40.0 / 20.0) * std::f32::consts::SQRT_2;
    let mut alice = person_at(&rt, &tb, server, "alice", 440.0, Some(quiet));
    let mut bob = person(&rt, &tb, server, "bob", 880.0);
    let room = dm_and_call_server(&mut alice, &mut bob, &tb);
    // Only the gate decides what alice sends: the noise model and the echo canceller would
    // change the level the gate sees.
    alice.send(Command::SetNoiseSuppression(false));
    alice.send(Command::SetEchoCancellation(false));
    let gate = |threshold_db| VoiceGate {
        mode: VoiceGateMode::Manual,
        threshold_db,
        release_ms: 250,
    };
    alice.send(Command::SetVoiceGate(gate(-50)));

    alice.send(Command::JoinCall { room: room.clone() });
    bob.send(Command::JoinCall { room: room.clone() });
    until(&mut alice, &mut bob, "both connected", |a, b| {
        connected(a, &room, 1) && connected(b, &room, 1)
    });
    assert_eq!(
        alice.app.handle.mic_gate(),
        Some(GateSettings {
            mode: GateMode::Manual,
            threshold_db: -50.0,
            release_ms: 250,
        })
    );
    let bob_heard = bob.heard.clone();
    until(
        &mut alice,
        &mut bob,
        "bob hears alice under the gate",
        |_, _| bob_heard.hears(440.0),
    );

    alice.send(Command::SetVoiceGate(gate(-30)));
    until(&mut alice, &mut bob, "the gate shuts alice out", |a, _| {
        a.app.handle.mic_gate().map(|g| g.threshold_db) == Some(-30.0) && bob_heard.silent_for(1000)
    });

    alice.send(Command::SetVoiceGate(gate(-50)));
    until(&mut alice, &mut bob, "bob hears alice again", |_, _| {
        bob_heard.hears(440.0)
    });

    alice.send(Command::LeaveCall);
    bob.send(Command::LeaveCall);
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(the_voice_gate_keeps_a_quiet_microphone_out_of_the_call);

/// A switch flipped while a join connects finds no live call to tell. The join applies the
/// settings again when it installs the call, so the call's chain matches what Profile shows.
/// The join is held after it connected, so the flips land in that window for certain.
fn switches_flipped_while_joining_reach_the_live_call(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    let mut alice = person(&rt, &tb, server, "alice", 440.0);
    let mut bob = person(&rt, &tb, server, "bob", 880.0);
    let room = dm_and_call_server(&mut alice, &mut bob, &tb);

    let held = Arc::new(AtomicBool::new(false));
    let go = Arc::new(AtomicBool::new(false));
    {
        let (held, go) = (held.clone(), go.clone());
        alice.app.handle.on_join_connected(move || {
            held.store(true, Ordering::SeqCst);
            let start = Instant::now();
            while !go.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(60) {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
    }
    alice.send(Command::JoinCall { room: room.clone() });
    assert!(alice.state(|s| s.pending.contains(&gacast_core::PendingOp::JoinCall)));
    until(
        &mut alice,
        &mut bob,
        "the join is connected and held",
        |_, _| held.load(Ordering::SeqCst),
    );
    assert_eq!(alice.app.handle.mic_switches().0, None, "no live call yet");
    alice.send(Command::SetNoiseSuppression(false));
    alice.send(Command::SetGainControl(false));
    until(
        &mut alice,
        &mut bob,
        "the switches reached the settings",
        |a, _| a.app.handle.mic_switches().1 == (false, true, false),
    );
    go.store(true, Ordering::SeqCst);
    until(&mut alice, &mut bob, "alice is connected", |a, _| {
        connected(a, &room, 0)
    });
    until(&mut alice, &mut bob, "the live chain matches", |a, _| {
        a.app.handle.mic_switches().0 == Some((false, true, false))
    });
    alice.send(Command::LeaveCall);
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(switches_flipped_while_joining_reach_the_live_call);

/// Two named microphones, each a tone, and two named speakers, each a recording. `None`
/// opens the first of each, as a machine's default would.
struct Named {
    mics: Vec<(&'static str, f32)>,
    speakers: Vec<(&'static str, RecordingSink)>,
}

impl AudioBackend for Named {
    fn inputs(&self) -> Vec<String> {
        self.mics.iter().map(|(n, _)| (*n).to_owned()).collect()
    }

    fn outputs(&self) -> Vec<String> {
        self.speakers.iter().map(|(n, _)| (*n).to_owned()).collect()
    }

    fn source(&self, device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
        let (_, hz) = self
            .mics
            .iter()
            .find(|(n, _)| device.is_none_or(|d| d == *n))
            .ok_or("no such microphone")?;
        Ok(Box::new(ToneSource::new(*hz)))
    }

    fn sink(&self, device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
        let (_, sink) = self
            .speakers
            .iter()
            .find(|(n, _)| device.is_none_or(|d| d == *n))
            .ok_or("no such speakers")?;
        Ok(Box::new(sink.clone()))
    }
}

/// A microphone or speakers picked during a call take over in that call: bob hears the new
/// microphone's tone and alice hears bob on the new speakers. The levels apply at once too.
fn devices_picked_during_a_call_take_over_at_once(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let (desk, headset) = (RecordingSink::new(), RecordingSink::new());
    let dir = tempfile::tempdir().unwrap();
    let app = open_with_audio(
        dir.path(),
        SecretStoreChoice::Fixed(Arc::new(MemorySecretStore::default())),
        None,
        Some(Arc::new(Named {
            mics: vec![("Low", 440.0), ("High", 660.0)],
            speakers: vec![("Desk", desk.clone()), ("Headset", headset.clone())],
        })),
    );
    let mut alice = Person {
        app,
        heard: desk.clone(),
        user: format!("@alice:{}", tb.server_name()),
        _dir: dir,
    };
    alice.app.submit_login(
        tb.homeserver_url().as_str(),
        "alice",
        "pw-alice-1",
        "Sign in",
    );
    alice.app.wait_for("signed in", |s| s.ready());
    // Choices are checked against the listed devices, so wait for the list.
    alice.app.wait_for("the device list", |s| {
        s.handle.ui().with_state(|st| st.audio.inputs.len() == 2)
    });
    let mut bob = person(&rt, &tb, server, "bob", 880.0);
    let room = dm_and_call_server(&mut alice, &mut bob, &tb);

    // The noise model learns a steady tone as noise and takes out a new one after a while,
    // which is right for a voice and wrong for this test.
    alice.send(Command::SetNoiseSuppression(false));
    alice.send(Command::JoinCall { room: room.clone() });
    bob.send(Command::JoinCall { room: room.clone() });
    until(
        &mut alice,
        &mut bob,
        "both connected and seeing each other",
        |a, b| connected(a, &room, 1) && connected(b, &room, 1),
    );
    let bob_heard = bob.heard.clone();
    until(
        &mut alice,
        &mut bob,
        "the default devices carry the tones",
        |_, _| bob_heard.hears(440.0) && desk.hears(880.0),
    );

    // The other microphone, in the running call.
    alice.send(Command::SelectAudioInput("High".into()));
    until(
        &mut alice,
        &mut bob,
        "bob hears the new microphone",
        |_, _| bob_heard.hears(660.0),
    );

    // Back to the first microphone, in the running call.
    alice.send(Command::SelectAudioInput("Low".into()));
    until(
        &mut alice,
        &mut bob,
        "bob hears the other microphone",
        |_, _| bob_heard.hears(440.0),
    );

    // The headset takes over from the desk speakers.
    alice.send(Command::SelectAudioOutput("Headset".into()));
    until(
        &mut alice,
        &mut bob,
        "alice hears bob on the headset",
        |_, _| headset.hears(880.0),
    );
    let before = desk.total_samples();
    for _ in 0..25 {
        alice.app.step();
        bob.app.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(desk.total_samples(), before, "the desk speakers are closed");

    // Half the speaker level: alice hears bob at half the amplitude. Half the microphone
    // level: bob hears alice at half hers.
    let near = |ratio: f32| (0.4..0.6).contains(&ratio);
    let played = headset.rms_last(500);
    alice.send(Command::SetOutputLevel(50));
    until(&mut alice, &mut bob, "the headset plays at half", |_, _| {
        near(headset.rms_last(300) / played)
    });
    let sent = bob_heard.rms_last(500);
    alice.send(Command::SetInputLevel(50));
    until(&mut alice, &mut bob, "bob hears alice at half", |_, _| {
        near(bob_heard.rms_last(300) / sent)
    });

    alice.send(Command::LeaveCall);
    bob.send(Command::LeaveCall);
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(devices_picked_during_a_call_take_over_at_once);

/// Exiting the app, which drops its handle, leaves the call and sends the leave event.
fn dropping_the_app_leaves_the_call(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::rtc_server(server)))
        .unwrap();
    let mut alice = person(&rt, &tb, server, "alice", 440.0);
    let mut bob = person(&rt, &tb, server, "bob", 880.0);
    let room = dm_and_call_server(&mut alice, &mut bob, &tb);
    alice.send(Command::JoinCall { room: room.clone() });
    bob.send(Command::JoinCall { room: room.clone() });
    until(&mut alice, &mut bob, "both connected", |a, b| {
        connected(a, &room, 1) && connected(b, &room, 1)
    });

    let started = Instant::now();
    let Person { app, heard, .. } = alice;
    drop(app);
    drop(heard);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "exit took {:?}",
        started.elapsed()
    );
    let mut idle = bob;
    let start = Instant::now();
    loop {
        idle.app.step();
        let alone = idle.state(|s| {
            s.calls
                .iter()
                .any(|c| c.room == room && c.members.len() == 1)
                && s.active_call
                    .as_ref()
                    .is_some_and(|c| c.participants.len() == 1)
        });
        if alone {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "alice never left bob's view"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(idle);
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(dropping_the_app_leaves_the_call);

/// Devices a test can change between restarts, and a way to hold one device listing so a slow
/// load of call settings can be staged.
struct Devices {
    inputs: Mutex<Vec<String>>,
    outputs: Mutex<Vec<String>>,
    /// Armed: the next `inputs()` call stops until `release` is set.
    hold: AtomicBool,
    entered: AtomicBool,
    release: AtomicBool,
}

impl Devices {
    fn new(inputs: &[&str], outputs: &[&str]) -> Arc<Self> {
        let list = |l: &[&str]| Mutex::new(l.iter().map(|s| (*s).to_owned()).collect());
        Arc::new(Self {
            inputs: list(inputs),
            outputs: list(outputs),
            hold: AtomicBool::new(false),
            entered: AtomicBool::new(false),
            release: AtomicBool::new(false),
        })
    }
}

impl AudioBackend for Devices {
    fn inputs(&self) -> Vec<String> {
        if self.hold.swap(false, Ordering::SeqCst) {
            self.entered.store(true, Ordering::SeqCst);
            while !self.release.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        self.inputs.lock().unwrap().clone()
    }

    fn outputs(&self) -> Vec<String> {
        self.outputs.lock().unwrap().clone()
    }

    fn source(&self, _device: Option<&str>) -> Result<Box<dyn AudioSource>, String> {
        Ok(Box::new(SilenceSource))
    }

    fn sink(&self, _device: Option<&str>) -> Result<Box<dyn AudioSink>, String> {
        Ok(Box::new(RecordingSink::new()))
    }
}

fn audio_of(app: &Session) -> (Option<String>, Option<String>) {
    app.handle
        .ui()
        .with_state(|s| (s.audio.input.clone(), s.audio.output.clone()))
}

/// The call server, the chosen microphone and speakers and their levels are kept per account.
/// After a restart they come back, and a stored device that no longer exists falls back to the default while the
/// other one stays.
fn the_call_server_and_audio_are_kept_per_account(server: ServerKind) {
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
    let devices = Devices::new(&["Mic A", "Mic B"], &["Spk A", "Spk B"]);
    let backend = || -> Option<Arc<dyn AudioBackend>> { Some(devices.clone()) };
    {
        let mut app = open_with_audio(dir.path(), choice(), None, backend());
        app.submit_login(
            tb.homeserver_url().as_str(),
            "alice",
            "pw-alice-1",
            "Sign in",
        );
        app.wait_for("signed in", |s| s.ready());
        // Choices are checked against the listed devices, so wait for the list.
        app.wait_for("the device list", |s| {
            s.handle.ui().with_state(|st| !st.audio.inputs.is_empty())
        });
        let ui = app.handle.ui();
        ui.dispatch(Command::SetCallServer(Some(
            "https://sfu.example.test".into(),
        )));
        ui.dispatch(Command::SelectAudioInput("Mic B".into()));
        ui.dispatch(Command::SelectAudioOutput("Spk B".into()));
        ui.dispatch(Command::SetInputLevel(80));
        ui.dispatch(Command::SetOutputLevel(130));
        assert_eq!(
            ui.with_state(|s| s.call_server.clone()),
            Some("https://sfu.example.test".into())
        );
        // The write happens on a background thread: wait for it by restarting until it shows.
        std::thread::sleep(Duration::from_secs(2));
    }
    {
        let mut app = open_with_audio(dir.path(), choice(), None, backend());
        app.wait_for("the stored call server and devices", |s| {
            s.handle
                .ui()
                .with_state(|st| st.call_server.as_deref() == Some("https://sfu.example.test"))
                && audio_of(s) == (Some("Mic B".into()), Some("Spk B".into()))
        });
        assert_eq!(
            app.handle
                .ui()
                .with_state(|s| (s.audio.input_level, s.audio.output_level)),
            (80, 130),
            "the levels come back"
        );
    }
    // The microphone is unplugged: the stored choice falls back to the default (none), the
    // speakers stay.
    devices.inputs.lock().unwrap().retain(|d| d != "Mic B");
    let mut app = open_with_audio(dir.path(), choice(), None, backend());
    app.wait_for("the stored call server", |s| {
        s.handle
            .ui()
            .with_state(|st| st.call_server.as_deref() == Some("https://sfu.example.test"))
    });
    app.wait_for("the speakers, without the lost microphone", |s| {
        audio_of(s).1.is_some()
    });
    assert_eq!(audio_of(&app), (None, Some("Spk B".into())));
    assert_eq!(
        app.handle.ui().with_state(|s| s.audio.inputs.clone()),
        vec!["Mic A".to_owned()]
    );
    // Cleared again, and gone after the next start.
    app.handle.ui().dispatch(Command::SetCallServer(None));
    assert_eq!(app.handle.ui().with_state(|s| s.call_server.clone()), None);
    std::thread::sleep(Duration::from_secs(2));
    drop(app);
    let mut app = open_with_audio(dir.path(), choice(), None, backend());
    app.wait_for("signed in again", |s| s.ready());
    for _ in 0..50 {
        app.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(app.handle.ui().with_state(|s| s.call_server.clone()), None);
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(the_call_server_and_audio_are_kept_per_account);

fn switches_of(app: &Session) -> (bool, bool, bool) {
    app.handle.ui().with_state(|s| {
        (
            s.audio.noise_suppression,
            s.audio.echo_cancellation,
            s.audio.gain_control,
        )
    })
}

/// The three microphone switches are on for a new account, and what the user sets stays after a
/// restart. Each account keeps its own: alice and bob get different switches.
///
/// Nothing here sleeps for a write to finish. The commands run one after the other, so a
/// switch to another account comes after the saves before it, and that account's settings load
/// reads them back from the database. Waiting for those settings to appear is the event.
fn the_microphone_switches_are_kept_per_account(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let hs = tb.homeserver(server).unwrap();
    rt.block_on(hs.register_user("alice", "pw-alice-1"))
        .unwrap();
    rt.block_on(hs.register_user("bob", "pw-bob-1")).unwrap();
    let alice = AccountId::new(format!("@alice:{}", tb.server_name())).unwrap();
    let bob = AccountId::new(format!("@bob:{}", tb.server_name())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemorySecretStore::default());
    let choice = || SecretStoreChoice::Fixed(store.clone());
    let devices = Devices::new(&["Mic A"], &["Spk A"]);
    let backend = || -> Option<Arc<dyn AudioBackend>> { Some(devices.clone()) };
    let alices = (false, true, false);
    let bobs = (true, false, true);
    let alices_gate = VoiceGate {
        mode: VoiceGateMode::Manual,
        threshold_db: -45,
        release_ms: 300,
    };
    let gate_of = |app: &Session| app.handle.ui().with_state(|s| s.audio.voice_gate);
    // Alice runs the model on the CPU. Bob picks a card no machine has: his choice stays saved
    // and the UI says why it does not run.
    let missing = DenoiseDevice::Gpu(GpuDevice {
        name: "Gone Card".into(),
        kind: GpuKind::Dedicated,
    });
    let device_of = |app: &Session| {
        app.handle
            .ui()
            .with_state(|s| s.audio.denoise_device.clone())
    };
    let active = |app: &Session| app.handle.ui().with_state(|s| s.active_account.clone());
    {
        let mut app = open_with_audio(dir.path(), choice(), None, backend());
        app.submit_login(
            tb.homeserver_url().as_str(),
            "alice",
            "pw-alice-1",
            "Sign in",
        );
        app.wait_for("signed in", |s| s.ready());
        app.wait_for("the device list", |s| {
            s.handle.ui().with_state(|st| !st.audio.inputs.is_empty())
        });
        assert_eq!(switches_of(&app), (true, true, true));
        let ui = app.handle.ui().clone();
        ui.dispatch(Command::SetNoiseSuppression(false));
        ui.dispatch(Command::SetGainControl(false));
        assert_eq!(switches_of(&app), alices);
        assert_eq!(device_of(&app), DenoiseDevice::Automatic);
        ui.dispatch(Command::SetDenoiseDevice(DenoiseDevice::Cpu));
        assert_eq!(device_of(&app), DenoiseDevice::Cpu);
        assert_eq!(gate_of(&app), VoiceGate::default());
        ui.dispatch(Command::SetVoiceGate(alices_gate));
        assert_eq!(gate_of(&app), alices_gate);

        // Bob signs in and starts with everything on, whatever alice set.
        ui.dispatch(Command::Login {
            homeserver: tb.homeserver_url().to_string(),
            username: "bob".into(),
            password: "pw-bob-1".into(),
        });
        app.wait_for("bob's defaults", |s| {
            active(s) == Some(bob.clone())
                && s.ready()
                && s.handle.ui().with_state(|st| !st.audio.inputs.is_empty())
                && switches_of(s) == (true, true, true)
                && device_of(s) == DenoiseDevice::Automatic
                && gate_of(s) == VoiceGate::default()
        });
        ui.dispatch(Command::SetEchoCancellation(false));
        assert_eq!(switches_of(&app), bobs);
        ui.dispatch(Command::SetDenoiseDevice(missing.clone()));
        assert_eq!(device_of(&app), missing);

        // Back to alice: her switches come from the database, not from bob's state.
        ui.dispatch(Command::SwitchAccount(alice.clone()));
        app.wait_for("alice's own switches", |s| {
            active(s) == Some(alice.clone())
                && switches_of(s) == alices
                && device_of(s) == DenoiseDevice::Cpu
                && gate_of(s) == alices_gate
        });
        ui.dispatch(Command::SwitchAccount(bob.clone()));
        app.wait_for("bob's own switches", |s| {
            active(s) == Some(bob.clone())
                && switches_of(s) == bobs
                && device_of(s) == missing
                && gate_of(s) == VoiceGate::default()
        });
    }
    {
        // A restart keeps both.
        let mut app = open_with_audio(dir.path(), choice(), None, backend());
        app.wait_for("both accounts restored", |s| {
            s.ready() && s.handle.ui().with_state(|st| st.accounts.len() == 2)
        });
        let ui = app.handle.ui().clone();
        ui.dispatch(Command::SwitchAccount(alice.clone()));
        app.wait_for("alice's stored switches", |s| {
            active(s) == Some(alice.clone())
                && switches_of(s) == alices
                && device_of(s) == DenoiseDevice::Cpu
                && gate_of(s) == alices_gate
        });
        // The backend line arrives once the model was probed, on any machine.
        app.wait_for("the denoise backend", |s| {
            s.handle
                .ui()
                .with_state(|st| st.audio.denoise_backend.is_some())
        });
        let name = app
            .handle
            .ui()
            .with_state(|s| s.audio.denoise_backend.clone().unwrap());
        assert!(
            name.is("denoise.backend.cpu") || name.is("denoise.backend.gpu"),
            "{}",
            name.describe()
        );
        ui.dispatch(Command::SwitchAccount(bob.clone()));
        app.wait_for("bob's stored switches", |s| {
            active(s) == Some(bob.clone()) && switches_of(s) == bobs && device_of(s) == missing
        });
        // The missing card stays his choice, and the UI says why the CPU runs.
        app.wait_for("the reason for the CPU", |s| {
            s.handle.ui().with_state(|st| {
                st.audio.denoise_fallback.as_ref().is_some_and(|w| {
                    w.is("denoise.not_found") && w.text_arg("name") == Some("Gone Card")
                })
            })
        });
        assert_eq!(device_of(&app), missing);
        // Alice turns hers back on, which leaves the store as a plain true. Bob's stay.
        ui.dispatch(Command::SwitchAccount(alice.clone()));
        // Her stored switches must be in the state first: a flip to what the state already
        // shows is no command.
        app.wait_for("alice again", |s| {
            active(s) == Some(alice.clone()) && switches_of(s) == alices
        });
        ui.dispatch(Command::SetNoiseSuppression(true));
        ui.dispatch(Command::SetGainControl(true));
        ui.dispatch(Command::SwitchAccount(bob.clone()));
        app.wait_for("bob once more", |s| {
            active(s) == Some(bob.clone()) && switches_of(s) == bobs
        });
        ui.dispatch(Command::SwitchAccount(alice.clone()));
        app.wait_for("alice with all on", |s| {
            active(s) == Some(alice.clone()) && switches_of(s) == (true, true, true)
        });
    }
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(the_microphone_switches_are_kept_per_account);

/// Switching accounts while the first account's settings are still loading: the account that is
/// active at the end wins, and each account keeps its own server and devices.
fn a_slow_settings_load_of_the_account_left_behind_is_dropped(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = rt
        .block_on(Testbed::start(Testbed::server(server)))
        .unwrap();
    let hs = tb.homeserver(server).unwrap();
    rt.block_on(hs.register_user("alice", "pw-alice-1"))
        .unwrap();
    rt.block_on(hs.register_user("bob", "pw-bob-1")).unwrap();
    let alice = AccountId::new(format!("@alice:{}", tb.server_name())).unwrap();
    let bob = AccountId::new(format!("@bob:{}", tb.server_name())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(MemorySecretStore::default());
    let devices = Devices::new(&["Mic A", "Mic B"], &["Spk A", "Spk B"]);
    let mut app = open_with_audio(
        dir.path(),
        SecretStoreChoice::Fixed(store),
        None,
        Some(devices.clone()),
    );
    let active = |app: &Session| app.handle.ui().with_state(|s| s.active_account.clone());
    let setting = |app: &Session| {
        app.handle.ui().with_state(|s| {
            (
                s.call_server.clone(),
                s.audio.input.clone(),
                s.audio.output.clone(),
            )
        })
    };
    let mine = |server: &str, mic: &str, spk: &str| {
        (
            Some(server.to_owned()),
            Some(mic.to_owned()),
            Some(spk.to_owned()),
        )
    };

    // Alice, with her own choices.
    app.submit_login(
        tb.homeserver_url().as_str(),
        "alice",
        "pw-alice-1",
        "Sign in",
    );
    app.wait_for("alice signed in", |s| s.ready());
    app.wait_for("alice's device list", |s| {
        s.handle.ui().with_state(|st| !st.audio.inputs.is_empty())
    });
    let ui = app.handle.ui().clone();
    ui.dispatch(Command::SetCallServer(Some(
        "https://alice.example.test".into(),
    )));
    ui.dispatch(Command::SelectAudioInput("Mic A".into()));
    ui.dispatch(Command::SelectAudioOutput("Spk A".into()));
    std::thread::sleep(Duration::from_secs(2));

    // Bob is added as a second account and becomes the active one, with other choices.
    ui.dispatch(Command::Login {
        homeserver: tb.homeserver_url().to_string(),
        username: "bob".into(),
        password: "pw-bob-1".into(),
    });
    app.wait_for("bob active", |s| {
        active(s) == Some(bob.clone()) && s.ready()
    });
    app.wait_for("bob's empty settings", |s| {
        setting(s).0.is_none() && s.handle.ui().with_state(|st| !st.audio.inputs.is_empty())
    });
    ui.dispatch(Command::SetCallServer(Some(
        "https://bob.example.test".into(),
    )));
    ui.dispatch(Command::SelectAudioInput("Mic B".into()));
    ui.dispatch(Command::SelectAudioOutput("Spk B".into()));
    std::thread::sleep(Duration::from_secs(2));

    // Back to alice, whose load is held up while the device list is read, then on to bob.
    devices.hold.store(true, Ordering::SeqCst);
    ui.dispatch(Command::SwitchAccount(alice.clone()));
    app.wait_for("alice's load is under way", |_| {
        devices.entered.load(Ordering::SeqCst)
    });
    ui.dispatch(Command::SwitchAccount(bob.clone()));
    app.wait_for("bob's settings", |s| {
        active(s) == Some(bob.clone())
            && setting(s) == mine("https://bob.example.test", "Mic B", "Spk B")
    });
    // Alice's load finishes late. It must not replace bob's settings.
    devices.release.store(true, Ordering::SeqCst);
    for _ in 0..100 {
        app.step();
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(
            setting(&app),
            mine("https://bob.example.test", "Mic B", "Spk B"),
            "alice's late result replaced bob's settings"
        );
    }

    // Each account kept its own.
    ui.dispatch(Command::SwitchAccount(alice.clone()));
    app.wait_for("alice's own settings", |s| {
        setting(s) == mine("https://alice.example.test", "Mic A", "Spk A")
    });
    drop(app);
    rt.block_on(tb.shutdown()).unwrap();
}
gacast_testbed::server_matrix!(a_slow_settings_load_of_the_account_left_behind_is_dropped);
