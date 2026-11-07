use gacast_platform::*;

#[cfg(feature = "testing")]
#[test]
fn memory_round_trip() {
    let s = MemorySecretStore::new();
    assert!(s.get("a").unwrap().is_none());
    s.put("a", b"secret").unwrap();
    let v: zeroize::Zeroizing<Vec<u8>> = s.get("a").unwrap().unwrap();
    assert_eq!(v.as_slice(), b"secret");
    s.put("a", b"other").unwrap();
    assert_eq!(s.get("a").unwrap().unwrap().as_slice(), b"other");
    s.delete("a").unwrap();
    s.delete("a").unwrap();
    assert!(s.get("a").unwrap().is_none());
    assert_eq!(s.backend(), "memory");
}

const FAST: KdfParams = KdfParams {
    m_kib: 64,
    t: 1,
    p: 1,
};

#[test]
fn derive_key_deterministic_and_salt_sensitive() {
    let salt = [7u8; 16];
    let a = derive_key("pw", &salt, &FAST);
    assert_eq!(*a, *derive_key("pw", &salt, &FAST));
    assert_ne!(*a, *derive_key("pw", &[8u8; 16], &FAST));
    assert_ne!(*a, *derive_key("pw2", &salt, &FAST));
    assert_ne!(*a, *derive_key("pw", &salt, &KdfParams { t: 2, ..FAST }));
}

#[test]
fn argon2id_known_answer() {
    // RFC 9106 section 5.3 uses secret and associated data, which derive_key
    // does not take, so the expected value comes from the argon2 CLI:
    // echo -n password | argon2 somesaltsomesalt -id -t 3 -m 16 -p 1 -l 32 -r
    let key = derive_key(
        "password",
        b"somesaltsomesalt",
        &KdfParams {
            m_kib: 65536,
            t: 3,
            p: 1,
        },
    );
    let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "7664ad4ba1a3c999fcdd0991ffc2270f78302d2383233db5e7befc85d1bb1819"
    );
}

#[test]
fn random_values_differ() {
    assert_ne!(new_salt(), new_salt());
    assert_ne!(*new_account_key(), *new_account_key());
}

#[test]
fn probe_does_not_panic() {
    if let Some(store) = KeyringSecretStore::probe() {
        assert!(!store.backend().is_empty());
    }
}

#[cfg(feature = "testing")]
#[test]
fn recording_browser_keeps_urls_and_calls_the_handler() {
    use std::sync::{Arc, Mutex};
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let b = RecordingBrowser::with_handler(move |u| s.lock().unwrap().push(u.to_string()));
    let url = url::Url::parse("https://auth.example/authorize?x=1").unwrap();
    b.open(&url).unwrap();
    assert_eq!(b.opened(), vec![url.clone()]);
    assert_eq!(*seen.lock().unwrap(), vec![url.to_string()]);
}

#[test]
fn system_browser_refuses_non_web_urls() {
    let u = url::Url::parse("file:///etc/passwd").unwrap();
    assert!(SystemBrowser.open(&u).is_err());
    let u = url::Url::parse("javascript:alert(1)").unwrap();
    assert!(SystemBrowser.open(&u).is_err());
    // Mail links may open; the check says so without starting a mail app.
    let u = url::Url::parse("mailto:alice@example.org").unwrap();
    assert!(gacast_platform::may_open(&u));
    assert!(!gacast_platform::is_web_page(&u));
}

#[cfg(feature = "testing")]
mod capture_doubles {
    use gacast_media::{FrameProbe, VideoSource};
    use gacast_platform::{
        CameraBackend, CaptureErrorKind, ScreenBackend, SyntheticCamera, SyntheticScreen,
    };

    fn first_frame(source: &mut dyn VideoSource) -> FrameProbe {
        let probe = FrameProbe::new();
        assert!(probe.pump(source));
        probe
    }

    #[test]
    fn the_synthetic_camera_shows_its_colour() {
        let cam = SyntheticCamera::new([255, 0, 0, 255]);
        let id = cam.list().remove(0).id;
        let mut src = cam.open(&id).unwrap();
        assert_eq!(
            first_frame(src.as_mut()).dominant_colour(),
            Some([255, 0, 0, 255])
        );
    }

    #[test]
    fn a_denied_camera_says_no_permission_and_a_missing_one_says_unavailable() {
        let denied = SyntheticCamera::denied();
        let err = denied.open("synthetic").err().unwrap();
        assert_eq!(err.kind(), CaptureErrorKind::NoPermission);
        let err = SyntheticCamera::new([0; 4]).open("nope").err().unwrap();
        assert_eq!(err.kind(), CaptureErrorKind::Unavailable);
    }

    #[test]
    fn a_screen_without_a_list_opens_straight_away() {
        let screen = SyntheticScreen::new([0, 0, 255, 255]);
        assert!(screen.sources().is_none());
        let mut src = screen.open(None).unwrap();
        assert_eq!(
            first_frame(src.as_mut()).dominant_colour(),
            Some([0, 0, 255, 255])
        );
    }

    #[test]
    fn a_screen_with_a_list_needs_a_choice_and_cancelling_is_its_own_error() {
        let screen = SyntheticScreen::with_list([0, 0, 255, 255]);
        let id = screen.sources().unwrap().remove(0).id;
        assert!(screen.open(Some(&id)).is_ok());
        let err = screen.open(None).err().unwrap();
        assert_eq!(err.kind(), CaptureErrorKind::Cancelled);
    }
}
