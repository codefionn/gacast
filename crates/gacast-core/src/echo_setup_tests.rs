use crate::{
    Account, AccountId, AudioSettings, Change, Command, Core, EchoProfile, EchoRound, EchoSetupRun,
    EchoSetupStep, EchoTuning, Event, ListDiff, Membership, Message, Protection, RoomId,
    RoomSummary, Speaker, SpeakerEcho,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn core() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![RoomSummary {
        id: rid("!one:x"),
        name: "one".into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: true,
        membership: Membership::Joined,
        dm_peer: None,
        can_join_call: true,
        marked_unread: false,
        alias: None,
        can_notify_room: false,
        can_pin: false,
        can_redact: false,
        is_call: false,
        preview: None,
        avatar: None,
    }])));
    c.apply(Event::AudioDevices(AudioSettings {
        inputs: vec!["Mic".into(), "Headset".into(), "pipewire".into()],
        outputs: vec!["Speakers".into(), "Headset".into(), "default".into()],
        ..AudioSettings::default()
    }));
    c.apply(Event::DefaultAudioDevices {
        input: Some("Mic".into()),
        output: Some("Speakers".into()),
        aliases: vec!["default".into(), "pipewire".into()],
    });
    c
}

fn profile(input: &str, output: &str) -> EchoProfile {
    EchoProfile {
        input: input.into(),
        output: output.into(),
        noise_dbfs: -62,
        speakers: vec![
            SpeakerEcho {
                speaker: Speaker::Left,
                heard: true,
                delay_ms: 40,
                level_db: -12,
                tail_ms: 30,
                distortion_db: -38,
            },
            SpeakerEcho {
                speaker: Speaker::Right,
                heard: true,
                delay_ms: 52,
                level_db: -18,
                tail_ms: 28,
                distortion_db: -40,
            },
        ],
        tuning: EchoTuning {
            delay_ms: Some(40),
            length_ms: 64,
            echo_gain_percent: 100,
            suppression: 0,
        },
        rounds: vec![EchoRound {
            removed_db: 31,
            good: true,
            change: None,
            expected_db: None,
            below_noise: false,
        }],
    }
}

#[test]
fn a_default_device_is_named_as_the_system_default() {
    let mut c = core();
    assert_eq!(
        c.state.echo_devices(),
        Some(("Mic".into(), "Speakers".into()))
    );
    c.dispatch(Command::SelectAudioOutput("Headset".into()));
    assert_eq!(
        c.state.echo_devices(),
        Some(("Mic".into(), "Headset".into()))
    );
}

#[test]
fn a_device_that_stands_for_the_default_is_named_as_the_default() {
    let mut c = core();
    c.dispatch(Command::SelectAudioInput("pipewire".into()));
    c.dispatch(Command::SelectAudioOutput("default".into()));
    assert_eq!(
        c.state.echo_devices(),
        Some(("Mic".into(), "Speakers".into()))
    );
    // The setup opens what the user chose and names the devices behind it.
    assert_eq!(
        c.dispatch(Command::StartEchoSetup),
        Some(Command::RunEchoSetup {
            input: "Mic".into(),
            output: "Speakers".into(),
            open_input: Some("pipewire".into()),
            open_output: Some("default".into()),
        })
    );
}

#[test]
fn an_alias_is_its_own_name_until_the_default_is_known() {
    let mut c = core();
    c.dispatch(Command::SelectAudioOutput("default".into()));
    c.apply(Event::DefaultAudioDevices {
        input: Some("Mic".into()),
        output: None,
        aliases: vec!["default".into()],
    });
    assert_eq!(
        c.state.echo_devices(),
        Some(("Mic".into(), "default".into()))
    );
}

#[test]
fn each_setup_keeps_its_profile_and_a_new_default_brings_its_own() {
    let mut c = core();
    c.apply(Event::EchoProfilesLoaded(vec![
        profile("Mic", "Speakers"),
        profile("Headset", "Headset"),
    ]));
    assert_eq!(c.state.echo_profile(), Some(&profile("Mic", "Speakers")));
    let others: Vec<_> = c.state.other_echo_profiles().cloned().collect();
    assert_eq!(others, vec![profile("Headset", "Headset")]);

    // The headset is plugged in and the system makes it the default.
    let changes = c.apply(Event::DefaultAudioDevices {
        input: Some("Headset".into()),
        output: Some("Headset".into()),
        aliases: vec!["default".into(), "pipewire".into()],
    });
    assert_eq!(changes, vec![Change::EchoSetup]);
    assert_eq!(c.state.echo_profile(), Some(&profile("Headset", "Headset")));
    let others: Vec<_> = c.state.other_echo_profiles().cloned().collect();
    assert_eq!(others, vec![profile("Mic", "Speakers")]);

    // A default with no profile of its own runs without one, and keeps both.
    c.apply(Event::DefaultAudioDevices {
        input: Some("Headset".into()),
        output: Some("Speakers".into()),
        aliases: vec!["default".into(), "pipewire".into()],
    });
    assert_eq!(c.state.echo_profile(), None);
    assert_eq!(c.state.other_echo_profiles().count(), 2);

    // A setup there makes a third profile beside the other two.
    c.dispatch(Command::StartEchoSetup);
    c.apply(Event::EchoSetupDone(profile("Headset", "Speakers")));
    assert_eq!(c.state.echo.profiles.len(), 3);
    assert_eq!(
        c.state.echo_profile(),
        Some(&profile("Headset", "Speakers"))
    );
}

#[test]
fn starting_names_the_devices_for_the_app() {
    let mut c = core();
    assert_eq!(
        c.dispatch(Command::StartEchoSetup),
        Some(Command::RunEchoSetup {
            input: "Mic".into(),
            output: "Speakers".into(),
            open_input: None,
            open_output: None,
        })
    );
    assert!(c.state.echo_setup_running());
    // Once is enough.
    assert_eq!(c.dispatch(Command::StartEchoSetup), None);
    // The app's command is not one the UI can send.
    assert_eq!(
        c.dispatch(Command::RunEchoSetup {
            input: "x".into(),
            output: "y".into(),
            open_input: None,
            open_output: None,
        }),
        None
    );
}

#[test]
fn the_setup_needs_known_devices() {
    let mut c = core();
    c.apply(Event::DefaultAudioDevices {
        input: None,
        output: Some("Speakers".into()),
        aliases: Vec::new(),
    });
    assert_eq!(c.dispatch(Command::StartEchoSetup), None);
    assert!(!c.state.echo_setup_running());
}

#[test]
fn the_setup_takes_the_microphone_from_the_test_and_blocks_it() {
    let mut c = core();
    assert!(c.dispatch(Command::TestMicrophone(true)).is_some());
    c.dispatch(Command::StartEchoSetup);
    assert!(!c.state.mic_test);
    assert!(c.take_forwards().contains(&Command::TestMicrophone(false)));
    assert_eq!(c.dispatch(Command::TestMicrophone(true)), None);
}

#[test]
fn a_call_stops_the_setup_and_a_call_blocks_it() {
    let mut c = core();
    c.dispatch(Command::StartEchoSetup);
    c.take_forwards();
    assert!(
        c.dispatch(Command::JoinCall {
            room: rid("!one:x")
        })
        .is_some()
    );
    assert_eq!(c.state.echo.run, EchoSetupRun::Idle);
    assert!(c.take_forwards().contains(&Command::CancelEchoSetup));
    assert_eq!(c.dispatch(Command::StartEchoSetup), None);
}

#[test]
fn progress_then_a_profile_for_the_devices_in_use() {
    let mut c = core();
    c.dispatch(Command::StartEchoSetup);
    let changes = c.apply(Event::EchoSetupProgress(EchoSetupStep::Speaker(
        Speaker::Left,
    )));
    assert_eq!(changes, vec![Change::EchoSetup]);
    assert!(matches!(
        c.state.echo.run,
        EchoSetupRun::Running {
            step: Some(EchoSetupStep::Speaker(Speaker::Left)),
            ..
        }
    ));
    c.apply(Event::EchoSetupDone(profile("Mic", "Speakers")));
    assert_eq!(c.state.echo.run, EchoSetupRun::Idle);
    assert_eq!(c.state.echo_profile(), Some(&profile("Mic", "Speakers")));
    assert_eq!(c.state.echo_profile().unwrap().removed_db(), Some(31));
    // Other speakers have no profile.
    c.dispatch(Command::SelectAudioOutput("Headset".into()));
    assert_eq!(c.state.echo_profile(), None);
}

#[test]
fn a_new_run_replaces_the_profile_of_the_same_devices() {
    let mut c = core();
    c.apply(Event::EchoProfilesLoaded(vec![
        profile("Mic", "Speakers"),
        profile("Headset", "Headset"),
    ]));
    c.dispatch(Command::StartEchoSetup);
    let mut better = profile("Mic", "Speakers");
    better.tuning.suppression = 1;
    c.apply(Event::EchoSetupDone(better.clone()));
    assert_eq!(c.state.echo.profiles.len(), 2);
    assert_eq!(c.state.echo_profile(), Some(&better));
}

#[test]
fn a_result_for_other_devices_or_after_a_cancel_is_dropped() {
    let mut c = core();
    c.dispatch(Command::StartEchoSetup);
    c.apply(Event::EchoSetupDone(profile("Other", "Speakers")));
    assert!(c.state.echo.profiles.is_empty());
    assert_eq!(
        c.dispatch(Command::CancelEchoSetup),
        Some(Command::CancelEchoSetup)
    );
    c.apply(Event::EchoSetupDone(profile("Mic", "Speakers")));
    assert!(c.state.echo.profiles.is_empty());
    assert_eq!(c.dispatch(Command::CancelEchoSetup), None);
}

#[test]
fn a_failure_is_kept_for_its_devices() {
    let mut c = core();
    c.dispatch(Command::StartEchoSetup);
    c.apply(Event::EchoSetupFailed(Message::new(
        "echo.failed.microphone",
    )));
    assert_eq!(
        c.state.echo.run,
        EchoSetupRun::Failed {
            input: "Mic".into(),
            output: "Speakers".into(),
            why: Message::new("echo.failed.microphone"),
        }
    );
    // A new run starts over.
    assert!(c.dispatch(Command::StartEchoSetup).is_some());
}

#[test]
fn removing_a_profile_goes_back_to_the_default() {
    let mut c = core();
    c.apply(Event::EchoProfilesLoaded(vec![profile("Mic", "Speakers")]));
    let cmd = Command::RemoveEchoProfile {
        input: "Mic".into(),
        output: "Speakers".into(),
    };
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd.clone()));
    assert_eq!(c.state.echo_profile(), None);
    assert_eq!(c.dispatch(cmd), None);
}

#[test]
fn signing_out_forgets_the_profiles_and_stops_the_setup() {
    let mut c = core();
    c.apply(Event::EchoProfilesLoaded(vec![profile("Mic", "Speakers")]));
    c.dispatch(Command::StartEchoSetup);
    c.take_forwards();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@b:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    assert!(c.state.echo.profiles.is_empty());
    assert_eq!(c.state.echo.run, EchoSetupRun::Idle);
    assert!(c.take_forwards().contains(&Command::CancelEchoSetup));
}

#[test]
fn an_echo_under_the_room_noise_removes_no_number() {
    let mut p = profile("Mic", "Speakers");
    p.rounds[0].below_noise = true;
    assert!(p.heard());
    assert_eq!(p.removed_db(), None);
}
