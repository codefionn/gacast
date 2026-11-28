//! The composer's voice recording: start, progress, the maximum length, failure, cancel,
//! send, room switch.

use crate::playback_tests::open_room;
use crate::{Change, Command, Event, Message, PendingOp, RecordPhase, RoomId, elapsed_label};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn start() -> Command {
    Command::StartRecording {
        room: rid("!r:x"),
        thread: None,
    }
}

#[test]
fn a_recording_starts_reports_its_length_and_sends() {
    let mut c = open_room();
    assert_eq!(c.dispatch(start()), Some(start()));
    // One at a time.
    assert_eq!(c.dispatch(start()), None);
    assert_eq!(
        c.state().recording.as_ref().unwrap().phase,
        RecordPhase::Starting
    );
    // Nothing to send until the microphone is open.
    assert_eq!(c.dispatch(Command::SendRecording), None);
    assert_eq!(c.apply(Event::RecordingStarted), vec![Change::Recording]);
    assert_eq!(
        c.apply(Event::RecordingProgress { elapsed_ms: 1200 }),
        vec![Change::Recording]
    );
    assert_eq!(c.state().recording.as_ref().unwrap().elapsed_ms, 1200);
    assert_eq!(
        c.dispatch(Command::SendRecording),
        Some(Command::SendRecording)
    );
    assert!(c.state().recording.is_none());
    assert!(c.state().pending.contains(&PendingOp::SendVoice));
    let voice = Command::SendVoice {
        room: rid("!r:x"),
        ogg: vec![1, 2],
        duration_ms: 1200,
        waveform: vec![0, 1024],
        thread: None,
    };
    assert_eq!(c.dispatch(voice.clone()), Some(voice));
    c.apply(Event::OpFinished {
        op: PendingOp::SendVoice,
        error: None,
    });
    assert!(!c.state().pending.contains(&PendingOp::SendVoice));
}

#[test]
fn the_maximum_length_stops_the_recording_and_keeps_it_for_send() {
    let mut c = open_room();
    c.dispatch(start());
    c.apply(Event::RecordingFull {
        elapsed_ms: crate::MAX_RECORDING_MS,
    });
    let r = c.state().recording.clone().unwrap();
    assert_eq!(r.phase, RecordPhase::Full);
    // A late progress report does not restart it.
    assert!(
        c.apply(Event::RecordingProgress { elapsed_ms: 5 })
            .is_empty()
    );
    assert_eq!(elapsed_label(r.elapsed_ms), "15:00");
    assert_eq!(
        c.dispatch(Command::SendRecording),
        Some(Command::SendRecording)
    );
}

#[test]
fn a_missing_microphone_shows_its_error_until_cancel() {
    let mut c = open_room();
    c.dispatch(start());
    let error = Message::new("err.no_microphone");
    c.apply(Event::RecordingFailed {
        error: error.clone(),
    });
    assert_eq!(
        c.state().recording.as_ref().unwrap().phase,
        RecordPhase::Failed(error)
    );
    assert_eq!(c.dispatch(Command::SendRecording), None);
    assert_eq!(
        c.dispatch(Command::CancelRecording),
        Some(Command::CancelRecording)
    );
    assert!(c.state().recording.is_none());
    assert_eq!(c.dispatch(Command::CancelRecording), None);
}

#[test]
fn another_room_discards_the_recording() {
    let mut c = open_room();
    c.dispatch(start());
    c.apply(Event::RecordingStarted);
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert!(c.state().recording.is_none());
    assert!(c.take_forwards().contains(&Command::CancelRecording));
    // A room that is not open records nothing.
    assert_eq!(c.dispatch(start()), None);
}

fn send_fails(c: &mut crate::Core) {
    c.dispatch(start());
    c.apply(Event::RecordingStarted);
    c.dispatch(Command::SendRecording);
    c.apply(Event::OpFinished {
        op: PendingOp::SendVoice,
        error: Some(Message::new("err.voice_encode")),
    });
    assert!(c.state().errors.contains_key(&PendingOp::SendVoice));
}

#[test]
fn a_new_recording_clears_the_last_send_error() {
    let mut c = open_room();
    send_fails(&mut c);
    assert_eq!(c.dispatch(start()), Some(start()));
    assert!(!c.state().errors.contains_key(&PendingOp::SendVoice));
}

#[test]
fn a_send_error_stays_in_its_room() {
    let mut c = open_room();
    send_fails(&mut c);
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert!(!c.state().errors.contains_key(&PendingOp::SendVoice));

    // A send that fails after the user left its room shows nowhere.
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c.dispatch(start());
    c.apply(Event::RecordingStarted);
    c.dispatch(Command::SendRecording);
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert!(!c.state().pending.contains(&PendingOp::SendVoice));
    c.apply(Event::OpFinished {
        op: PendingOp::SendVoice,
        error: Some(Message::new("err.send")),
    });
    assert!(!c.state().errors.contains_key(&PendingOp::SendVoice));
}

#[test]
fn a_recording_in_a_thread_remembers_its_root() {
    let mut c = open_room();
    let root = Some(crate::EventId::new("$root").unwrap());
    let start = Command::StartRecording {
        room: rid("!r:x"),
        thread: root.clone(),
    };
    assert_eq!(c.dispatch(start.clone()), Some(start));
    assert_eq!(c.state().recording.as_ref().unwrap().thread, root);
    let voice = Command::SendVoice {
        room: rid("!r:x"),
        ogg: vec![1],
        duration_ms: 1000,
        waveform: vec![0],
        thread: root,
    };
    assert_eq!(c.dispatch(voice.clone()), Some(voice));
}
