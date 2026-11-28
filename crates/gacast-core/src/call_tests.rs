use crate::Message;
use crate::{
    Account, AccountId, ActiveCall, AudioSettings, CallAudio, CallFailure, CallMember,
    CallParticipant, CallPhase, Change, Command, Core, DenoiseDevice, Event, GpuDevice, GpuKind,
    ListDiff, Membership, PendingOp, Protection, RoomCall, RoomId, RoomSummary, UserId, VoiceGate,
    VoiceGateMode, Volume,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn uid(s: &str) -> UserId {
    UserId::new(s).unwrap()
}

fn room(id: &str) -> RoomSummary {
    RoomSummary {
        id: rid(id),
        name: id.into(),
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
    }
}

fn member(user: &str, device: &str) -> CallMember {
    CallMember {
        user: uid(user),
        device: device.into(),
        display_name: None,
    }
}

fn participant(user: &str, speaking: bool) -> CallParticipant {
    CallParticipant {
        user: uid(user),
        device: "D".into(),
        display_name: None,
        speaking,
        muted: false,
        encrypted: true,
        camera: false,
        screen: false,
    }
}

/// Signed in with two joined rooms.
fn core() -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        room("!one:x"),
        room("!two:x"),
    ])));
    c
}

fn joined(c: &mut Core, id: &str) {
    assert!(c.dispatch(Command::JoinCall { room: rid(id) }).is_some());
}

#[test]
fn joining_shows_connecting_and_pending_in_the_same_call() {
    let mut c = core();
    let cmd = Command::JoinCall {
        room: rid("!one:x"),
    };
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
    assert!(c.state.pending.contains(&PendingOp::JoinCall));
    assert_eq!(
        c.state.active_call,
        Some(ActiveCall {
            room: rid("!one:x"),
            state: CallPhase::Connecting,
            muted: false,
            deafened: false,
            camera_on: false,
            screen_sharing: false,
            participants: vec![],
        })
    );
}

#[test]
fn a_second_join_of_the_same_call_is_ignored() {
    let mut c = core();
    joined(&mut c, "!one:x");
    assert_eq!(
        c.dispatch(Command::JoinCall {
            room: rid("!one:x")
        }),
        None
    );
}

#[test]
fn unknown_rooms_and_invites_cannot_be_joined() {
    let mut c = core();
    assert_eq!(c.dispatch(Command::JoinCall { room: rid("!no:x") }), None);
    assert!(c.state.active_call.is_none());
    let mut invited = room("!inv:x");
    invited.membership = Membership::Invited {
        inviter: "b".into(),
    };
    c.apply(Event::RoomsChanged(ListDiff::PushBack(invited)));
    assert_eq!(
        c.dispatch(Command::JoinCall {
            room: rid("!inv:x")
        }),
        None
    );
}

#[test]
fn joining_while_signed_out_does_nothing() {
    let mut c = Core::new();
    assert_eq!(
        c.dispatch(Command::JoinCall {
            room: rid("!one:x")
        }),
        None
    );
}

#[test]
fn connected_clears_the_pending_op() {
    let mut c = core();
    joined(&mut c, "!one:x");
    let changes = c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Connected,
    });
    assert!(changes.contains(&Change::ActiveCall));
    assert!(changes.contains(&Change::Pending));
    assert!(c.state.pending.is_empty());
    assert_eq!(
        c.state.active_call.as_ref().unwrap().state,
        CallPhase::Connected
    );
}

#[test]
fn failed_clears_the_pending_op_and_keeps_the_reason() {
    let mut c = core();
    joined(&mut c, "!one:x");
    let changes = c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Failed("no call server".into(), CallFailure::Other),
    });
    assert!(changes.contains(&Change::Error));
    assert!(c.state.pending.is_empty());
    assert_eq!(
        c.state.error_of(PendingOp::JoinCall),
        Some(&Message::new("no call server"))
    );
    assert_eq!(
        c.state.active_call.as_ref().unwrap().state,
        CallPhase::Failed("no call server".into(), CallFailure::Other)
    );
    // A failed call can be tried again.
    joined(&mut c, "!one:x");
    assert_eq!(c.state.error_of(PendingOp::JoinCall), None);
}

#[test]
fn reconnecting_keeps_the_call_and_does_not_touch_pending() {
    let mut c = core();
    joined(&mut c, "!one:x");
    c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Connected,
    });
    let changes = c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Reconnecting,
    });
    assert_eq!(changes, vec![Change::ActiveCall]);
}

#[test]
fn state_of_another_room_is_ignored() {
    let mut c = core();
    joined(&mut c, "!one:x");
    let changes = c.apply(Event::CallState {
        room: rid("!two:x"),
        state: CallPhase::Failed("late".into(), CallFailure::Other),
    });
    assert!(changes.is_empty());
    assert!(c.state.pending.contains(&PendingOp::JoinCall));
}

#[test]
fn joining_another_room_replaces_the_call() {
    let mut c = core();
    joined(&mut c, "!one:x");
    c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Connected,
    });
    joined(&mut c, "!two:x");
    assert_eq!(c.state.active_call.as_ref().unwrap().room, rid("!two:x"));
    assert_eq!(
        c.state.active_call.as_ref().unwrap().state,
        CallPhase::Connecting
    );
    assert!(c.state.pending.contains(&PendingOp::JoinCall));
    // The first call's late events no longer count.
    let changes = c.apply(Event::CallParticipants {
        room: rid("!one:x"),
        participants: vec![participant("@b:x", false)],
    });
    assert!(changes.is_empty());
}

#[test]
fn leaving_clears_the_call_and_the_pending_op() {
    let mut c = core();
    joined(&mut c, "!one:x");
    assert_eq!(c.dispatch(Command::LeaveCall), Some(Command::LeaveCall));
    assert!(c.state.active_call.is_none());
    assert!(c.state.pending.is_empty());
    // Nothing to leave.
    assert_eq!(c.dispatch(Command::LeaveCall), None);
}

#[test]
fn mute_and_deafen_need_a_call_and_a_change() {
    let mut c = core();
    assert_eq!(c.dispatch(Command::SetMuted(true)), None);
    assert_eq!(c.dispatch(Command::SetDeafened(true)), None);
    joined(&mut c, "!one:x");
    assert_eq!(
        c.dispatch(Command::SetMuted(true)),
        Some(Command::SetMuted(true))
    );
    assert!(c.state.active_call.as_ref().unwrap().muted);
    assert_eq!(c.dispatch(Command::SetMuted(true)), None);
    assert_eq!(
        c.dispatch(Command::SetDeafened(true)),
        Some(Command::SetDeafened(true))
    );
    assert!(c.state.active_call.as_ref().unwrap().deafened);
    assert_eq!(
        c.dispatch(Command::SetMuted(false)),
        Some(Command::SetMuted(false))
    );
    assert!(!c.state.active_call.as_ref().unwrap().muted);
}

#[test]
fn participants_replace_the_list_and_report_changes_once() {
    let mut c = core();
    joined(&mut c, "!one:x");
    let list = vec![participant("@b:x", true), participant("@a:x", false)];
    let ev = Event::CallParticipants {
        room: rid("!one:x"),
        participants: list.clone(),
    };
    assert_eq!(c.apply(ev.clone()), vec![Change::ActiveCall]);
    assert_eq!(c.state.active_call.as_ref().unwrap().participants, list);
    assert!(c.apply(ev).is_empty());
}

#[test]
fn room_calls_come_and_go_with_their_members() {
    let mut c = core();
    let ev = |members| Event::RoomCallsChanged {
        room: rid("!one:x"),
        members,
    };
    assert_eq!(c.apply(ev(vec![member("@b:x", "D1")])), vec![Change::Calls]);
    assert_eq!(
        c.state.calls,
        vec![RoomCall {
            room: rid("!one:x"),
            members: vec![member("@b:x", "D1")],
        }]
    );
    assert!(c.apply(ev(vec![member("@b:x", "D1")])).is_empty());
    assert_eq!(
        c.apply(ev(vec![member("@b:x", "D1"), member("@a:x", "D2")])),
        vec![Change::Calls]
    );
    assert_eq!(c.state.calls[0].members.len(), 2);
    // No members: the call is over.
    assert_eq!(c.apply(ev(vec![])), vec![Change::Calls]);
    assert!(c.state.calls.is_empty());
    assert!(c.apply(ev(vec![])).is_empty());
}

#[test]
fn audio_devices_are_selectable_only_when_listed() {
    let mut c = core();
    c.apply(Event::AudioDevices(AudioSettings {
        inputs: vec!["Mic".into(), "Headset".into()],
        outputs: vec!["Speakers".into()],
        ..AudioSettings::default()
    }));
    assert_eq!(c.dispatch(Command::SelectAudioInput("Nope".into())), None);
    assert_eq!(
        c.dispatch(Command::SelectAudioInput("Headset".into())),
        Some(Command::SelectAudioInput("Headset".into()))
    );
    assert_eq!(c.state.audio.input.as_deref(), Some("Headset"));
    assert_eq!(
        c.dispatch(Command::SelectAudioInput("Headset".into())),
        None
    );
    assert_eq!(
        c.dispatch(Command::SelectAudioOutput("Speakers".into())),
        Some(Command::SelectAudioOutput("Speakers".into()))
    );
    assert_eq!(c.state.audio.output.as_deref(), Some("Speakers"));
}

#[test]
fn the_three_audio_switches_are_on_by_default_and_change_only_when_flipped() {
    let mut c = core();
    let a = &c.state.audio;
    assert!(a.noise_suppression && a.echo_cancellation && a.gain_control);
    assert_eq!(a.denoise_backend, None);
    assert_eq!(c.dispatch(Command::SetNoiseSuppression(true)), None);
    assert_eq!(c.dispatch(Command::SetEchoCancellation(true)), None);
    assert_eq!(c.dispatch(Command::SetGainControl(true)), None);
    assert_eq!(
        c.dispatch(Command::SetNoiseSuppression(false)),
        Some(Command::SetNoiseSuppression(false))
    );
    assert_eq!(
        c.dispatch(Command::SetEchoCancellation(false)),
        Some(Command::SetEchoCancellation(false))
    );
    assert_eq!(
        c.dispatch(Command::SetGainControl(false)),
        Some(Command::SetGainControl(false))
    );
    let a = &c.state.audio;
    assert!(!a.noise_suppression && !a.echo_cancellation && !a.gain_control);
    assert_eq!(c.dispatch(Command::SetNoiseSuppression(false)), None);
    assert_eq!(
        c.dispatch(Command::SetNoiseSuppression(true)),
        Some(Command::SetNoiseSuppression(true))
    );
    assert!(c.state.audio.noise_suppression);
}

#[test]
fn the_voice_gate_is_off_by_default_and_clamps_what_it_is_given() {
    let mut c = core();
    assert_eq!(c.state.audio.voice_gate, VoiceGate::default());
    assert_eq!(c.state.audio.voice_gate.mode, VoiceGateMode::Off);
    assert_eq!(
        c.dispatch(Command::SetVoiceGate(VoiceGate::default())),
        None
    );
    let manual = VoiceGate {
        mode: VoiceGateMode::Manual,
        threshold_db: -35,
        release_ms: 400,
    };
    assert_eq!(
        c.dispatch(Command::SetVoiceGate(manual)),
        Some(Command::SetVoiceGate(manual))
    );
    assert_eq!(c.state.audio.voice_gate, manual);
    // Out of range numbers are pulled into range, and the command carries what was kept.
    let wild = VoiceGate {
        mode: VoiceGateMode::Manual,
        threshold_db: -90,
        release_ms: 5000,
    };
    let kept = VoiceGate {
        mode: VoiceGateMode::Manual,
        threshold_db: VoiceGate::MIN_THRESHOLD_DB,
        release_ms: VoiceGate::MAX_RELEASE_MS,
    };
    assert_eq!(
        c.dispatch(Command::SetVoiceGate(wild)),
        Some(Command::SetVoiceGate(kept))
    );
    assert_eq!(c.state.audio.voice_gate, kept);
    assert_eq!(c.dispatch(Command::SetVoiceGate(wild)), None);
}

#[test]
fn the_levels_start_at_100_and_stay_between_50_and_150() {
    let mut c = core();
    assert_eq!(c.state.audio.input_level, 100);
    assert_eq!(c.state.audio.output_level, 100);
    assert_eq!(c.dispatch(Command::SetInputLevel(100)), None);
    assert_eq!(
        c.dispatch(Command::SetInputLevel(120)),
        Some(Command::SetInputLevel(120))
    );
    assert_eq!(c.state.audio.input_level, 120);
    // Out of range is pulled into range, and the command carries what was kept.
    assert_eq!(
        c.dispatch(Command::SetOutputLevel(10)),
        Some(Command::SetOutputLevel(AudioSettings::MIN_LEVEL))
    );
    assert_eq!(c.state.audio.output_level, 50);
    assert_eq!(c.dispatch(Command::SetOutputLevel(0)), None);
    assert_eq!(
        c.dispatch(Command::SetInputLevel(400)),
        Some(Command::SetInputLevel(AudioSettings::MAX_LEVEL))
    );
    assert_eq!(c.state.audio.input_level, 150);
}

#[test]
fn the_denoise_backend_is_kept_when_the_devices_are_loaded_again() {
    let mut c = core();
    assert_eq!(
        c.apply(Event::DenoiseBackend("the CPU".into())),
        vec![Change::Audio]
    );
    assert_eq!(
        c.state.audio.denoise_backend.as_ref(),
        Some(&Message::new("the CPU"))
    );
    assert!(c.apply(Event::DenoiseBackend("the CPU".into())).is_empty());
    assert_eq!(
        c.apply(Event::DenoiseBackend("the Test (integrated GPU)".into())),
        vec![Change::Audio]
    );
    c.apply(Event::AudioDevices(AudioSettings {
        inputs: vec!["Mic".into()],
        ..AudioSettings::default()
    }));
    assert_eq!(
        c.state.audio.denoise_backend.as_ref(),
        Some(&Message::new("the Test (integrated GPU)"))
    );
}

#[test]
fn the_call_server_is_trimmed_and_cleared_by_blank() {
    let mut c = core();
    assert_eq!(
        c.dispatch(Command::SetCallServer(Some("  https://sfu.test  ".into()))),
        Some(Command::SetCallServer(Some("https://sfu.test".into())))
    );
    assert_eq!(c.state.call_server.as_deref(), Some("https://sfu.test"));
    assert_eq!(
        c.dispatch(Command::SetCallServer(Some("https://sfu.test".into()))),
        None
    );
    assert_eq!(
        c.dispatch(Command::SetCallServer(Some("   ".into()))),
        Some(Command::SetCallServer(None))
    );
    assert_eq!(c.state.call_server, None);
    assert_eq!(
        c.apply(Event::CallServerChanged(Some("https://b.test".into()))),
        vec![Change::CallServer]
    );
    assert!(
        c.apply(Event::CallServerChanged(Some("https://b.test".into())))
            .is_empty()
    );
}

#[test]
fn signing_out_drops_the_call_and_asks_the_app_to_leave() {
    let mut c = core();
    joined(&mut c, "!one:x");
    c.apply(Event::RoomCallsChanged {
        room: rid("!one:x"),
        members: vec![member("@b:x", "D")],
    });
    c.apply(Event::CallServerChanged(Some("https://sfu.test".into())));
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert!(c.state.active_call.is_none());
    assert!(c.state.calls.is_empty());
    assert_eq!(c.state.call_server, None);
    assert!(c.state.pending.is_empty());
    assert_eq!(c.take_forwards(), vec![Command::LeaveCall]);
}

#[test]
fn a_session_that_ends_drops_the_call_too() {
    let mut c = core();
    joined(&mut c, "!one:x");
    c.apply(Event::SessionEnded {
        account: AccountId::new("@a:x").unwrap(),
        message: "gone".into(),
    });
    assert!(c.state.active_call.is_none());
    assert_eq!(c.take_forwards(), vec![Command::LeaveCall]);
}

#[test]
fn the_advertised_call_server_is_kept_and_forgotten_with_the_account() {
    let mut c = core();
    assert_eq!(c.state.call_advertised, None);
    // A failed question (network, 5xx) says nothing.
    assert!(c.apply(Event::CallServerAdvertised(None)).is_empty());
    assert_eq!(c.state.call_advertised, None);
    assert_eq!(
        c.apply(Event::CallServerAdvertised(Some(false))),
        vec![Change::CallServer]
    );
    assert_eq!(c.state.call_advertised, Some(false));
    assert!(c.apply(Event::CallServerAdvertised(Some(false))).is_empty());
    // A later failed question keeps the earlier answer.
    assert!(c.apply(Event::CallServerAdvertised(None)).is_empty());
    assert_eq!(c.state.call_advertised, Some(false));
    c.apply(Event::CallServerAdvertised(Some(true)));
    assert_eq!(c.state.call_advertised, Some(true));
    c.apply(Event::SignedOut(AccountId::new("@a:x").unwrap()));
    assert_eq!(c.state.call_advertised, None);
}

#[test]
fn a_refused_join_marks_the_room_as_denied() {
    let mut c = core();
    joined(&mut c, "!one:x");
    c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Failed(
            "You are not allowed to do that".into(),
            CallFailure::Forbidden,
        ),
    });
    assert!(c.state.call_denied.contains(&rid("!one:x")));
    // Another failure does not mark the room.
    joined(&mut c, "!two:x");
    c.apply(Event::CallState {
        room: rid("!two:x"),
        state: CallPhase::Failed("no network".into(), CallFailure::Other),
    });
    assert!(!c.state.call_denied.contains(&rid("!two:x")));
}

#[test]
fn only_the_structured_kind_marks_a_room_as_denied() {
    let mut c = core();
    joined(&mut c, "!one:x");
    // Free text that happens to name M_FORBIDDEN (a jwt service body) is not the kind.
    c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Failed("proxy said M_FORBIDDEN".into(), CallFailure::Other),
    });
    assert!(!c.state.call_denied.contains(&rid("!one:x")));
    joined(&mut c, "!two:x");
    c.apply(Event::CallState {
        room: rid("!two:x"),
        state: CallPhase::Failed("refused".into(), CallFailure::Forbidden),
    });
    assert!(c.state.call_denied.contains(&rid("!two:x")));
}

#[test]
fn a_denied_room_is_joinable_again_after_its_summary_changes() {
    let mut c = core();
    joined(&mut c, "!one:x");
    c.apply(Event::CallState {
        room: rid("!one:x"),
        state: CallPhase::Failed(
            "You are not allowed to do that".into(),
            CallFailure::Forbidden,
        ),
    });
    assert!(c.state.call_denied.contains(&rid("!one:x")));
    let summary = room("!one:x");
    let ch = c.apply(Event::RoomsChanged(ListDiff::Set {
        index: 0,
        value: summary,
    }));
    assert!(!c.state.call_denied.contains(&rid("!one:x")));
    assert!(ch.contains(&Change::Calls));
}

#[test]
fn the_summary_carries_the_power_to_join_and_a_new_summary_keeps_it() {
    let mut c = core();
    let mut r = room("!one:x");
    r.can_join_call = false;
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![r.clone()])));
    assert!(!c.state.rooms[0].can_join_call);
    r.unread = 3;
    c.apply(Event::RoomsChanged(ListDiff::Set { index: 0, value: r }));
    assert!(!c.state.rooms[0].can_join_call);
}

fn arc() -> GpuDevice {
    GpuDevice {
        name: "Intel Arc B580".into(),
        kind: GpuKind::Integrated,
    }
}

#[test]
fn the_denoise_device_is_automatic_by_default_and_changes_only_when_chosen() {
    let mut c = core();
    assert_eq!(c.state.audio.denoise_device, DenoiseDevice::Automatic);
    assert_eq!(
        c.dispatch(Command::SetDenoiseDevice(DenoiseDevice::Automatic)),
        None
    );
    for choice in [
        DenoiseDevice::Cpu,
        DenoiseDevice::Gpu(arc()),
        DenoiseDevice::Automatic,
    ] {
        assert_eq!(
            c.dispatch(Command::SetDenoiseDevice(choice.clone())),
            Some(Command::SetDenoiseDevice(choice.clone()))
        );
        assert_eq!(c.state.audio.denoise_device, choice);
        assert_eq!(c.dispatch(Command::SetDenoiseDevice(choice)), None);
    }
}

#[test]
fn a_gpu_that_is_not_listed_can_still_be_chosen_and_stays_chosen() {
    let mut c = core();
    c.apply(Event::DenoiseDevices(vec![]));
    let pick = DenoiseDevice::Gpu(arc());
    assert!(
        c.dispatch(Command::SetDenoiseDevice(pick.clone()))
            .is_some()
    );
    c.apply(Event::DenoiseFallback(Some(
        "Intel Arc B580 was not found".into(),
    )));
    assert_eq!(c.state.audio.denoise_device, pick);
    assert_eq!(
        c.state.audio.denoise_fallback.as_ref(),
        Some(&Message::new("Intel Arc B580 was not found"))
    );
}

#[test]
fn the_device_list_and_the_fallback_reason_are_kept_when_the_settings_load_again() {
    let mut c = core();
    assert_eq!(
        c.apply(Event::DenoiseDevices(vec![arc()])),
        vec![Change::Audio]
    );
    assert!(c.apply(Event::DenoiseDevices(vec![arc()])).is_empty());
    c.apply(Event::DenoiseFallback(Some("too slow".into())));
    assert!(
        c.apply(Event::DenoiseFallback(Some("too slow".into())))
            .is_empty()
    );
    // The saved choice comes with the load, everything the app found stays.
    c.apply(Event::AudioDevices(AudioSettings {
        denoise_device: DenoiseDevice::Gpu(arc()),
        ..AudioSettings::default()
    }));
    let a = &c.state.audio;
    assert_eq!(a.denoise_device, DenoiseDevice::Gpu(arc()));
    assert_eq!(a.denoise_devices, vec![arc()]);
    assert_eq!(a.denoise_fallback.as_ref(), Some(&Message::new("too slow")));
    assert_eq!(c.apply(Event::DenoiseFallback(None)), vec![Change::Audio]);
    assert_eq!(c.state.audio.denoise_fallback, None);
}

fn volume_of(c: &Core, user: &str, audio: CallAudio) -> Volume {
    c.state.call_volume(&uid(user), audio)
}

fn set_volume(user: &str, audio: CallAudio, volume: Volume) -> Command {
    Command::SetCallVolume {
        user: uid(user),
        audio,
        volume,
    }
}

fn in_call_with_b(c: &mut Core) {
    joined(c, "!one:x");
    c.apply(Event::CallParticipants {
        room: rid("!one:x"),
        participants: vec![participant("@b:x", false)],
    });
}

#[test]
fn a_volume_needs_a_call_with_that_person_and_a_change() {
    let mut c = core();
    let louder = Volume::default().louder();
    assert_eq!(
        c.dispatch(set_volume("@b:x", CallAudio::Person, louder)),
        None
    );
    joined(&mut c, "!one:x");
    // Nobody called @b:x is in the call yet.
    assert_eq!(
        c.dispatch(set_volume("@b:x", CallAudio::Person, louder)),
        None
    );
    c.apply(Event::CallParticipants {
        room: rid("!one:x"),
        participants: vec![participant("@b:x", false)],
    });
    let cmd = set_volume("@b:x", CallAudio::Person, louder);
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd.clone()));
    assert_eq!(volume_of(&c, "@b:x", CallAudio::Person).percent, 110);
    // The microphone and the screen's sound are volumes of their own.
    assert_eq!(
        volume_of(&c, "@b:x", CallAudio::Microphone),
        Volume::default()
    );
    assert_eq!(volume_of(&c, "@b:x", CallAudio::Screen), Volume::default());
    assert_eq!(c.dispatch(cmd), None);
    // Back at the default, nothing is kept, and the app removes what it saved.
    let back = set_volume("@b:x", CallAudio::Person, Volume::default());
    assert_eq!(c.dispatch(back.clone()), Some(back));
    assert!(c.state.call_volumes.is_empty());
}

#[test]
fn a_volume_stays_in_its_range_and_muting_keeps_the_level() {
    let mut c = core();
    in_call_with_b(&mut c);
    let loud = Volume {
        percent: 900,
        muted: false,
    };
    assert_eq!(
        c.dispatch(set_volume("@b:x", CallAudio::Screen, loud)),
        Some(set_volume(
            "@b:x",
            CallAudio::Screen,
            Volume {
                percent: Volume::MAX_PERCENT,
                muted: false
            }
        ))
    );
    let now = volume_of(&c, "@b:x", CallAudio::Screen);
    assert_eq!(now.louder(), now);
    c.dispatch(set_volume("@b:x", CallAudio::Screen, now.with_muted(true)));
    let muted = volume_of(&c, "@b:x", CallAudio::Screen);
    assert!(muted.muted);
    assert_eq!(muted.gain(), 0.0);
    assert_eq!(muted.with_muted(false).gain(), 2.0);
    let half = Volume {
        percent: 50,
        muted: false,
    };
    assert_eq!(muted.with_muted(false).under(half).percent, 100);
    assert!(half.under(muted).muted);
    let mut quiet = Volume::default();
    for _ in 0..20 {
        quiet = quiet.quieter();
    }
    assert_eq!(quiet.percent, Volume::MIN_PERCENT);
}

#[test]
fn a_volume_outlives_the_call_but_not_the_account() {
    let mut c = core();
    in_call_with_b(&mut c);
    let muted = Volume::default().with_muted(true);
    c.dispatch(set_volume("@b:x", CallAudio::Person, muted));
    c.dispatch(Command::LeaveCall);
    joined(&mut c, "!two:x");
    assert_eq!(volume_of(&c, "@b:x", CallAudio::Person), muted);
    // Another account starts from its own saved volumes.
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@other:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    assert!(c.state.call_volumes.is_empty());
}

#[test]
fn stored_volumes_replace_the_held_ones_and_defaults_are_dropped() {
    let mut c = core();
    let changes = c.apply(Event::CallVolumesLoaded(vec![
        (
            uid("@b:x"),
            CallAudio::Person,
            Volume {
                percent: 40,
                muted: false,
            },
        ),
        (uid("@b:x"), CallAudio::Screen, Volume::default()),
        (
            uid("@c:x"),
            CallAudio::Screen,
            Volume {
                percent: 5000,
                muted: true,
            },
        ),
    ]));
    assert_eq!(changes, vec![Change::CallVolumes]);
    assert_eq!(volume_of(&c, "@b:x", CallAudio::Person).percent, 40);
    assert_eq!(c.state.call_volumes.len(), 2);
    assert_eq!(
        volume_of(&c, "@c:x", CallAudio::Screen),
        Volume {
            percent: Volume::MAX_PERCENT,
            muted: true
        }
    );
}

#[test]
fn the_people_of_a_call_are_each_once_with_friends_first_and_without_the_user() {
    let mut c = core();
    // A direct message with Dora makes her somebody the user knows.
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        room("!one:x"),
        RoomSummary {
            is_dm: true,
            dm_peer: Some(uid("@dora:x")),
            ..room("!dm:x")
        },
    ])));
    c.apply(Event::RoomCallsChanged {
        room: rid("!one:x"),
        members: vec![
            member("@a:x", "MINE"),
            member("@bob:x", "B1"),
            member("@bob:x", "B2"),
            member("@carol:x", "C"),
            member("@dora:x", "D"),
        ],
    });
    let people: Vec<&str> = crate::call_people(c.state(), &rid("!one:x"))
        .iter()
        .map(|m| m.user.as_str())
        .collect();
    assert_eq!(people, ["@dora:x", "@bob:x", "@carol:x"]);
    assert!(crate::call_people(c.state(), &rid("!two:x")).is_empty());
}

#[test]
fn call_server_addresses_are_classified_by_scheme_and_host() {
    use crate::{CallServerSecurity as S, call_server_security as sec};
    // A websocket SFU address.
    assert_eq!(sec("wss://sfu.example.com", true), S::Encrypted);
    assert_eq!(sec("wss://127.0.0.1:7880", true), S::Encrypted);
    assert_eq!(sec("ws://sfu.example.com", true), S::Plaintext);
    assert_eq!(sec("ws://127.0.0.1:7880", true), S::LocalPlaintext);
    assert_eq!(sec("ws://[::1]:7880", true), S::LocalPlaintext);
    assert_eq!(sec("ws://localhost:7880", true), S::LocalPlaintext);
    assert_eq!(sec("ws://myhost.localhost", true), S::LocalPlaintext);
    // A jwt service address.
    assert_eq!(sec("https://jwt.example.com", false), S::Encrypted);
    assert_eq!(sec("http://127.0.0.1:8080", false), S::LocalPlaintext);
    assert_eq!(sec("http://jwt.example.com", false), S::Plaintext);
    // Wrong scheme for the kind of address, credentials, junk.
    assert_eq!(sec("https://sfu.example.com", true), S::Invalid);
    assert_eq!(sec("ws://sfu.example.com", false), S::Invalid);
    assert_eq!(sec("ws://user:pw@127.0.0.1:7880", true), S::Invalid);
    assert_eq!(sec("ftp://127.0.0.1", true), S::Invalid);
    assert_eq!(sec("not a url", true), S::Invalid);
    // A private but non-loopback address is plaintext-remote, not local.
    assert_eq!(sec("ws://192.168.1.10:7880", true), S::Plaintext);
    assert_eq!(sec("http://10.0.0.5:8080", false), S::Plaintext);
}
