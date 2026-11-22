//! The microphone and speaker levels of Settings, Audio and calls: a slider in each card, from
//! 50 to 150 %, that sends the new level as it moves.

mod common;

use common::{mentions, open_tab, serial, settle, start};
use gacast_core::{AudioSettings, Command, Event};
use gacast_ui::names::calls;
use gacast_ui::{Ui, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn step(ui: &Ui, sim: &mut Simulator, name: &str, right: bool) {
    sim.focus(Role::Slider, Some(name))
        .unwrap_or_else(|e| panic!("no slider {name:?}: {e:?}"));
    let (shift, ctrl) = (false, false);
    sim.key(if right {
        schnellui::UiKey::Right { shift, ctrl }
    } else {
        schnellui::UiKey::Left { shift, ctrl }
    });
    settle(ui, sim);
}

#[test]
fn the_level_sliders_start_at_100_and_move_in_steps_of_5() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_audio());
    open_tab(&ui, &mut sim, gacast_ui::SettingsTab::Audio);
    assert!(sim.find(Role::Slider, Some(calls::MIC_LEVEL)).is_ok());
    assert!(sim.find(Role::Slider, Some(calls::SPEAKERS_LEVEL)).is_ok());
    assert!(mentions(&sim, "100%"));
    sink.clear();

    step(&ui, &mut sim, calls::MIC_LEVEL, true);
    assert_eq!(sink.commands(), vec![Command::SetInputLevel(105)]);
    assert!(mentions(&sim, "105%"));

    sink.clear();
    step(&ui, &mut sim, calls::SPEAKERS_LEVEL, false);
    assert_eq!(sink.commands(), vec![Command::SetOutputLevel(95)]);
    assert!(mentions(&sim, "95%"));

    // Levels loaded for the account show on the sliders.
    let audio = ui.with_state(|s| s.audio.clone());
    ui.apply_event(Event::AudioDevices(AudioSettings {
        input_level: 50,
        output_level: 150,
        ..audio
    }));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "50%"));
    assert!(mentions(&sim, "150%"));
    // The scale under each track names 50% and 150% at all times, so the values show by
    // 100% being gone.
    assert!(!mentions(&sim, "100%"));
}
