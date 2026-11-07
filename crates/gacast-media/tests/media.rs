//! gacast-media: synthetic backends, the detectors and device listing. No hardware needed.

use gacast_media::{
    AudioSink, AudioSource, FRAME_SAMPLES, LevelMeter, RecordingSink, SilenceSource,
    SpeakingDetector, ToneSource, goertzel_ratio, input_device_names, output_device_names, rms,
};

fn feed(src: &mut impl AudioSource, sink: &mut impl AudioSink, ms: usize) {
    let mut frame = [0i16; FRAME_SAMPLES];
    for _ in 0..ms / 10 {
        src.read(&mut frame);
        sink.write(&frame);
    }
}

#[test]
fn a_tone_through_the_recording_sink_is_heard_at_its_frequency_only() {
    let mut sink = RecordingSink::new();
    feed(&mut ToneSource::new(440.0), &mut sink, 600);
    assert!(sink.hears(440.0));
    assert!(!sink.hears(1000.0));
    assert!(!sink.hears(880.0));
    assert_eq!(sink.total_samples(), 48_000 * 6 / 10);
}

#[test]
fn silence_is_not_a_tone_and_is_silent() {
    let mut sink = RecordingSink::new();
    feed(&mut SilenceSource, &mut sink, 600);
    assert!(!sink.hears(440.0));
    assert!(sink.silent_for(500));
    // An empty recording is neither a tone nor silent for a window it does not fill.
    let empty = RecordingSink::new();
    assert!(!empty.hears(440.0));
    assert!(!empty.silent_for(100));
}

#[test]
fn the_sink_judges_the_latest_audio() {
    let mut sink = RecordingSink::new();
    feed(&mut ToneSource::new(440.0), &mut sink, 600);
    feed(&mut SilenceSource, &mut sink, 600);
    assert!(!sink.hears(440.0));
    assert!(sink.silent_for(500));
    // Clones share the recording.
    let handle = sink.clone();
    feed(&mut ToneSource::new(440.0), &mut sink, 600);
    assert!(handle.hears(440.0));
    handle.clear();
    assert_eq!(sink.total_samples(), 0);
}

#[test]
fn rms_and_the_level_meter_follow_the_amplitude() {
    assert_eq!(rms(&[]), 0.0);
    assert_eq!(rms(&[0; 480]), 0.0);
    let mut tone = ToneSource::new(440.0);
    let mut frame = [0i16; FRAME_SAMPLES];
    tone.read(&mut frame);
    // Amplitude 0.25 of full scale: RMS is 0.25 / sqrt(2).
    let level = rms(&frame);
    assert!((level - 0.1768).abs() < 0.01, "{level}");

    let mut meter = LevelMeter::new();
    assert_eq!(meter.push(&frame), level);
    let peak = meter.peak();
    meter.push(&[0; FRAME_SAMPLES]);
    assert_eq!(meter.level(), 0.0);
    assert!(
        meter.peak() < peak && meter.peak() > 0.0,
        "the peak falls slowly"
    );
}

#[test]
fn goertzel_is_independent_of_volume() {
    let mut tone = ToneSource::new(440.0);
    let mut samples = vec![0i16; 4800];
    tone.read(&mut samples);
    let loud = goertzel_ratio(&samples, 440.0, 48_000);
    let quiet: Vec<i16> = samples.iter().map(|s| s / 50).collect();
    let quiet = goertzel_ratio(&quiet, 440.0, 48_000);
    assert!(loud > 0.9 && quiet > 0.8, "{loud} {quiet}");
    assert!(goertzel_ratio(&samples, 2000.0, 48_000) < 0.05);
}

#[test]
fn speaking_starts_on_a_loud_frame_and_stops_200_ms_after_the_last_one() {
    let mut det = SpeakingDetector::new();
    let silent = [0i16; FRAME_SAMPLES];
    let mut loud = [0i16; FRAME_SAMPLES];
    ToneSource::new(300.0).read(&mut loud);

    assert_eq!(det.push(&silent), None);
    assert_eq!(det.push(&loud), Some(true));
    assert_eq!(det.push(&loud), None);
    // 19 silent frames still count as speaking, the 20th ends it.
    for _ in 0..19 {
        assert_eq!(det.push(&silent), None);
        assert!(det.is_speaking());
    }
    assert_eq!(det.push(&silent), Some(false));
    assert!(!det.is_speaking());
}

#[test]
fn listing_devices_does_not_panic_and_names_are_not_empty() {
    // This machine may have devices or none (CI); both are fine.
    for name in input_device_names()
        .into_iter()
        .chain(output_device_names())
    {
        assert!(!name.is_empty());
    }
    let _ = gacast_media::default_input_name();
    let _ = gacast_media::default_output_name();
}

#[test]
fn opening_a_missing_device_is_an_error_not_a_panic() {
    let err = gacast_media::CpalSource::open(Some("no such microphone")).err();
    assert!(err.is_some());
    let err = gacast_media::CpalSink::open(Some("no such speaker")).err();
    assert!(err.is_some());
}
