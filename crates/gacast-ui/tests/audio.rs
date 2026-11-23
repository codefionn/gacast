//! Audio clips in the timeline: Play asks core, Pause holds, a second Play replaces the first,
//! and progress reaches the row.

mod common;

use common::{button_names, click, mentions, serial, settle, start};
use gacast_core::{Command, Event, ListDiff, Message, TimelineItem};
use gacast_ui::names::audio as names;
use gacast_ui::{RecordingSink, Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn open_help(items: Vec<TimelineItem>) -> (Ui, Simulator, RecordingSink) {
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    click(&ui, &mut sim, Role::Button, "help");
    ui.apply_event(Event::TimelineChanged {
        room: fixtures::room_id("help"),
        diff: ListDiff::Reset(items),
    });
    settle(&ui, &mut sim);
    (ui, sim, sink)
}

fn count(sim: &Simulator, name: &str) -> usize {
    button_names(sim).iter().filter(|n| *n == name).count()
}

#[test]
fn play_starts_the_clip_and_progress_shows() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::audio_messages());
    assert_eq!(count(&sim, names::PLAY), 2);
    // The first Play is the audio clip's.
    click(&ui, &mut sim, Role::Button, names::PLAY);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::StartAudio {
            room: fixtures::room_id("help"),
            media: fixtures::clip_media(),
            from_ms: 0,
        })
    );
    assert!(mentions(&sim, names::LOADING));
    ui.apply_event(Event::AudioStarted {
        media: fixtures::clip_media(),
        duration_ms: 45_000,
    });
    ui.apply_event(Event::AudioProgress {
        media: fixtures::clip_media(),
        position_ms: 7_400,
    });
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "0:07 / 0:45"));
    assert_eq!(count(&sim, names::PAUSE), 1);
    click(&ui, &mut sim, Role::Button, names::PAUSE);
    assert_eq!(sink.commands().last(), Some(&Command::PauseAudio));
    assert_eq!(count(&sim, names::PAUSE), 0);
    // Play again resumes where it was.
    click(&ui, &mut sim, Role::Button, names::PLAY);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::StartAudio {
            room: fixtures::room_id("help"),
            media: fixtures::clip_media(),
            from_ms: 7_400,
        })
    );
}

#[test]
fn a_second_play_replaces_the_first() {
    let _guard = serial();
    let items = fixtures::audio_messages();
    let voice = items[1].id.clone();
    let (ui, mut sim, sink) = open_help(items);
    click(&ui, &mut sim, Role::Button, names::PLAY);
    ui.apply_event(Event::AudioStarted {
        media: fixtures::clip_media(),
        duration_ms: 45_000,
    });
    settle(&ui, &mut sim);
    ui.play_audio(&voice);
    settle(&ui, &mut sim);
    assert_eq!(
        sink.commands().last(),
        Some(&Command::StartAudio {
            room: fixtures::room_id("help"),
            media: fixtures::voice_media(),
            from_ms: 0,
        })
    );
    // The first clip shows Play again; the voice message loads.
    assert_eq!(count(&sim, names::PAUSE), 0);
    assert_eq!(count(&sim, names::PLAY), 1);
    assert!(mentions(&sim, names::LOADING));
}

#[test]
fn a_clip_that_does_not_decode_falls_back_to_the_file() {
    let _guard = serial();
    let (ui, mut sim, _sink) = open_help(fixtures::audio_messages());
    click(&ui, &mut sim, Role::Button, names::PLAY);
    ui.apply_event(Event::AudioLoaded {
        media: fixtures::clip_media(),
        result: Err(Message::new("err.audio_decode")),
    });
    settle(&ui, &mut sim);
    // One short line with the way on; the reason waits behind Details, as a video's does.
    assert!(mentions(&sim, "This audio can't play here"));
    assert!(!mentions(
        &sim,
        "The file is in a format gacast cannot play"
    ));
    click(&ui, &mut sim, Role::Button, "Details");
    assert!(mentions(&sim, "The file is in a format gacast cannot play"));
    assert_eq!(count(&sim, names::PLAY), 1);
    assert_eq!(
        count(&sim, &gacast_ui::names::message::save("standup-notes.ogg")),
        1
    );
}

#[test]
fn switching_rooms_stops_the_clip() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::audio_messages());
    click(&ui, &mut sim, Role::Button, names::PLAY);
    click(&ui, &mut sim, Role::Button, "general");
    assert!(sink.commands().contains(&Command::StopAudio));
}

#[test]
fn seeking_a_paused_clip_moves_its_time() {
    let _guard = serial();
    let items = fixtures::audio_messages();
    let id = items[0].id.clone();
    let (ui, mut sim, _sink) = open_help(items);
    click(&ui, &mut sim, Role::Button, names::PLAY);
    ui.apply_event(Event::AudioStarted {
        media: fixtures::clip_media(),
        duration_ms: 45_000,
    });
    ui.apply_event(Event::AudioProgress {
        media: fixtures::clip_media(),
        position_ms: 7_000,
    });
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::Button, names::PAUSE);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "0:07 / 0:45"));
    ui.seek_audio(&id, 0.5);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "0:22 / 0:45"));
}

#[test]
fn send_waits_for_the_microphone_to_open() {
    use gacast_ui::names::recording;
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::audio_messages());
    ui.start_recording();
    settle(&ui, &mut sim);
    assert!(sim.has_state(Role::Button, Some(recording::SEND), "disabled"));
    ui.apply_event(Event::RecordingStarted);
    settle(&ui, &mut sim);
    assert!(!sim.has_state(Role::Button, Some(recording::SEND), "disabled"));
    click(&ui, &mut sim, Role::Button, recording::SEND);
    assert_eq!(sink.commands().last(), Some(&Command::SendRecording));
}

#[test]
fn progress_moves_a_focused_seek_bar_in_place() {
    let _guard = serial();
    let (ui, mut sim, sink) = open_help(fixtures::audio_messages());
    click(&ui, &mut sim, Role::Button, names::PLAY);
    ui.apply_event(Event::AudioStarted {
        media: fixtures::clip_media(),
        duration_ms: 45_000,
    });
    settle(&ui, &mut sim);
    // The first seek bar is the playing clip's.
    assert!(sim.focus(Role::Slider, Some(names::SEEK)).unwrap());
    let before = sink.commands().len();
    for (ms, share, time) in [
        (9_000, 0.2, "0:09 / 0:45"),
        (22_500, 0.5, "0:22 / 0:45"),
        (36_000, 0.8, "0:36 / 0:45"),
    ] {
        ui.apply_event(Event::AudioProgress {
            media: fixtures::clip_media(),
            position_ms: ms,
        });
        settle(&ui, &mut sim);
        let node = sim.focused().expect("the seek bar keeps the keyboard");
        assert_eq!(node.name.as_deref(), Some(names::SEEK));
        assert_eq!(
            node.value.as_deref(),
            Some(schnellui::widgets::format_slider_value(share).as_str())
        );
        assert!(mentions(&sim, time));
    }
    assert!(
        !sink.commands()[before..]
            .iter()
            .any(|c| matches!(c, Command::SeekAudio { .. })),
        "moving the bar in place sends no seek"
    );
    // A change of phase still builds the row: Pause shows Play.
    assert_eq!(count(&sim, names::PAUSE), 1);
}

/// The bars of the voice message's waveform, left to right: each node and its fill.
fn wave_bars(sim: &Simulator) -> Vec<(schnellui::scene::WidgetId, f32, schnellui::scene::Color)> {
    let scene = sim.app().scene();
    let mut bars: Vec<_> = scene
        .preorder()
        .filter_map(|id| {
            // A bar is a panel of one fill, as wide as a bar.
            let paint = scene.paint(id)?;
            if paint.primitives.len() != 1 {
                return None;
            }
            paint.primitives.iter().find_map(|p| match p {
                schnellui::scene::Primitive::SolidRect { rect, color, .. }
                    if rect.width == gacast_ui::theme::size::AUDIO_BAR_W =>
                {
                    Some((id, rect.x, *color))
                }
                _ => None,
            })
        })
        .collect();
    bars.sort_by(|a, b| a.1.total_cmp(&b.1));
    bars
}

/// Progress of a playing voice message colors its bars in place: the played share in the
/// accent, the rest in the muted ink thinned over the card, with the same bar nodes before and
/// after.
#[test]
fn progress_colors_the_waveform_bars_in_place() {
    let _guard = serial();
    let items = fixtures::audio_messages();
    let voice = items
        .iter()
        .find(|i| match &i.body {
            gacast_core::TimelineBody::Audio(a) => !a.waveform.is_empty(),
            _ => false,
        })
        .expect("a voice message")
        .id
        .clone();
    let (ui, mut sim, _sink) = open_help(items);
    ui.play_audio(&voice);
    settle(&ui, &mut sim);
    ui.apply_event(Event::AudioStarted {
        media: fixtures::voice_media(),
        duration_ms: 12_000,
    });
    settle(&ui, &mut sim);
    let theme = sim.app().active_theme();
    let bars_n = gacast_ui::theme::size::AUDIO_BARS;
    let mut nodes = None;
    for (ms, share) in [(3_000u64, 0.25f32), (6_000, 0.5), (9_000, 0.75)] {
        ui.apply_event(Event::AudioProgress {
            media: fixtures::voice_media(),
            position_ms: ms,
        });
        settle(&ui, &mut sim);
        let bars = wave_bars(&sim);
        assert_eq!(bars.len(), bars_n, "one waveform with all its bars");
        let played = bars.iter().filter(|b| b.2 == theme.accent).count();
        let rest = gacast_ui::theme::wave_rest(&theme, theme.surface_muted);
        let unplayed = bars.iter().filter(|b| b.2 == rest).count();
        let want = (0..bars_n)
            .filter(|i| (*i as f32 + 0.5) / bars_n as f32 <= share)
            .count();
        assert_eq!((played, unplayed), (want, bars_n - want), "at {share}");
        // The played bars are the first ones.
        assert!(bars[..want].iter().all(|b| b.2 == theme.accent));
        let ids: Vec<_> = bars.iter().map(|b| b.0).collect();
        match &nodes {
            None => nodes = Some(ids),
            Some(before) => assert_eq!(*before, ids, "the row was not built again"),
        }
    }
}
