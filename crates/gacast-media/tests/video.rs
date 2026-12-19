use std::time::Duration;

use gacast_media::{FrameProbe, FrameSlot, PatternSource, VideoFrame, VideoSource, qr};

fn close(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    (0..3).all(|i| (i32::from(a[i]) - i32::from(b[i])).abs() <= tol) && a[3] == b[3]
}

#[test]
fn solid_colours_survive_the_i420_round_trip() {
    for rgba in [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [90, 120, 200, 255],
    ] {
        // Odd sizes too: the chroma planes round up.
        for (w, h) in [(16, 8), (7, 5)] {
            let frame = VideoFrame::solid(w, h, rgba);
            let i420 = frame.to_i420();
            assert_eq!(i420.y.len(), (w * h) as usize);
            assert_eq!(i420.u.len(), (w.div_ceil(2) * h.div_ceil(2)) as usize);
            let back = VideoFrame::from_i420(&i420);
            assert_eq!((back.width, back.height), (w, h));
            let got = back.pixel(w - 1, h - 1);
            assert!(close(got, rgba, 3), "{rgba:?} came back as {got:?}");
        }
    }
}

#[test]
fn red_is_red_in_the_planes() {
    let i420 = VideoFrame::solid(4, 4, [255, 0, 0, 255]).to_i420();
    // BT.601 limited range red: Y 82, U 90, V 240.
    assert!((i32::from(i420.y[0]) - 82).abs() <= 1);
    assert!((i32::from(i420.u[0]) - 90).abs() <= 1);
    assert!((i32::from(i420.v[0]) - 240).abs() <= 1);
}

#[test]
fn a_frame_needs_the_right_byte_count() {
    assert!(VideoFrame::new(2, 2, vec![0u8; 16]).is_some());
    assert!(VideoFrame::new(2, 2, vec![0u8; 15]).is_none());
}

#[test]
fn pattern_frames_differ_over_time_and_keep_their_colour() {
    let mut src = PatternSource::new([200, 30, 30, 255], (64, 48), 20);
    let probe = FrameProbe::new();
    assert!(probe.pump(&mut src));
    let first = probe.last().unwrap();
    // Faster than the frame rate there is nothing new. At 20 fps a slow
    // runner has 50 ms to get here.
    assert!(src.poll().is_none());
    std::thread::sleep(Duration::from_millis(60));
    assert!(probe.pump(&mut src));
    let second = probe.last().unwrap();
    assert_ne!(first.data, second.data);
    assert_eq!(probe.count(), 2);
    assert!(probe.last_at().is_some());
    assert_eq!(probe.dominant_colour(), Some([200, 30, 30, 255]));
}

#[test]
fn the_probe_reports_the_dominant_colour() {
    let probe = FrameProbe::new();
    assert_eq!(probe.dominant_colour(), None);
    probe.push(VideoFrame::solid(32, 32, [0, 0, 255, 255]));
    assert_eq!(probe.dominant_colour(), Some([0, 0, 255, 255]));
    assert_eq!(probe.count(), 1);
}

#[test]
fn a_slot_keeps_only_the_newest_frame() {
    let slot = FrameSlot::new();
    assert!(slot.take().is_none());
    slot.push(VideoFrame::solid(2, 2, [1, 1, 1, 255]));
    slot.push(VideoFrame::solid(2, 2, [2, 2, 2, 255]));
    assert_eq!(slot.revision(), 2);
    assert_eq!(slot.take().unwrap().pixel(0, 0), [2, 2, 2, 255]);
    assert!(slot.take().is_none());
    assert!(slot.latest().is_some());
}

#[test]
fn qr_scan_reads_a_binary_matrix_payload() {
    // Bytes at and above 0x80 are not UTF-8, which is what decode() would insist on.
    let mut payload = b"MATRIX".to_vec();
    payload.extend_from_slice(&[2, 4, 0x80, 0xff, 0xfe, 0x90, 0x00, 0x1b]);
    payload.extend((0..32u8).map(|i| i.wrapping_mul(37) | 0x80));
    payload.extend_from_slice(b"https://rendezvous.example/abc");
    assert!(std::str::from_utf8(&payload).is_err());
    let frame = qr::render(&payload, 4).expect("fits in one code");
    assert_eq!(qr::scan(&frame), Some(payload));
}

#[test]
fn qr_scan_finds_nothing_in_a_blank_frame() {
    assert_eq!(
        qr::scan(&VideoFrame::solid(200, 200, [255, 255, 255, 255])),
        None
    );
    assert_eq!(qr::scan(&VideoFrame::solid(200, 200, [0, 0, 0, 255])), None);
}

#[test]
fn a_closed_slot_reports_why_its_source_ended() {
    use gacast_media::SlotSource;
    let slot = FrameSlot::new();
    let mut source = SlotSource::new(slot.clone(), ());
    slot.push(VideoFrame::solid(2, 2, [1, 1, 1, 255]));
    assert_eq!(source.ended(), None);
    slot.close("stopped");
    slot.close("later reason is ignored");
    assert_eq!(source.ended().as_deref(), Some("stopped"));
    // The last frame is still delivered.
    assert!(source.poll().is_some());
    assert_eq!(PatternSource::new([0; 4], (8, 8), 30).ended(), None);
}
