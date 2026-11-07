//! URL previews through the authenticated media `preview_url` endpoint. The page lives on a
//! web server on the run's network, so the homeserver fetches it the way it would a real one.
//!
//! Exclusions (the tests that exist only for Synapse):
//! - `a_link_preview_comes_from_the_homeserver_and_never_for_an_encrypted_room`:
//!   `Capability::UrlPreview`. Conduit v0.10.15 has no URL previews: it answers
//!   `GET /_matrix/client/v1/media/preview_url` with 404 M_UNRECOGNIZED (seen on a run).

use gacast_core::{Command, Event, PreviewState, RoomId};
use gacast_testbed::ServerKind;
use matrix_sdk::ruma::{
    api::client::room::create_room::v3::{Request as CreateRoom, RoomPreset},
    events::{InitialStateEvent, room::encryption::RoomEncryptionEventContent},
};
use tempfile::tempdir;

mod common;
use common::*;

const TITLE: &str = "Release notes";
const ABOUT: &str = "What changed this week.";

/// A 64 by 32 PNG.
fn picture() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(64, 32, image::Rgba([200, 80, 40, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn page(base: &url::Url) -> String {
    format!(
        r#"<!doctype html><html><head><title>{TITLE}</title>
<meta property="og:title" content="{TITLE}">
<meta property="og:description" content="{ABOUT}">
<meta property="og:image" content="{base}pic.png">
</head><body><p>{ABOUT}</p></body></html>"#
    )
}

fn load(room: &RoomId, url: &str) -> Command {
    Command::LoadPreview {
        room: room.clone(),
        url: url.to_owned(),
    }
}

fn answers(app: &App) -> usize {
    app.sink
        .lock()
        .events
        .iter()
        .filter(|e| matches!(e, Event::PreviewLoaded { .. }))
        .count()
}

/// With the setting off nothing is asked. In an encrypted room nothing is asked even with it
/// on, and the adapter refuses on its own too. In an unencrypted room the homeserver fetches
/// the page and its picture, and the card has title, description and a scaled picture.
async fn a_link_preview_comes_from_the_homeserver_and_never_for_an_encrypted_room(
    server: ServerKind,
) {
    let tb = testbed(server).await;
    // The page names its own base, which is only known once the server runs; the name is
    // fixed by the run id, so it is written first and the page follows.
    let base = url::Url::parse(&format!(
        "http://{}/",
        gacast_testbed::web::container_name(tb.run_id())
    ))
    .unwrap();
    let html = page(&base);
    let png = picture();
    let started = tb
        .start_web(&[("page.html", html.as_bytes()), ("pic.png", &png)])
        .await
        .unwrap();
    assert_eq!(started, base);
    let url = format!("{base}page.html");

    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let bob = other_client(&tb, "bob", "pw-bob-1").await;
    let mut open = CreateRoom::new();
    open.name = Some("Open".into());
    open.preset = Some(RoomPreset::PublicChat);
    let open = bob.create_room(open).await.unwrap();
    let mut secret = CreateRoom::new();
    secret.name = Some("Secret".into());
    secret.preset = Some(RoomPreset::PublicChat);
    secret.initial_state = vec![
        InitialStateEvent::with_empty_state_key(
            RoomEncryptionEventContent::with_recommended_defaults(),
        )
        .to_raw_any(),
    ];
    let secret = bob.create_room(secret).await.unwrap();

    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    // One join at a time: core keeps a second one back while the first is on its way.
    for (room, name) in [(&open, "Open"), (&secret, "Secret")] {
        app.dispatch(Command::Join {
            address: room.room_id().to_string(),
        });
        app.wait_for(name, |l| {
            l.core.state().rooms.iter().any(|r| r.name == name)
        })
        .await;
    }
    app.wait_for("both rooms", |l| {
        let rooms = &l.core.state().rooms;
        rooms.iter().any(|r| r.name == "Open")
            && rooms.iter().any(|r| r.name == "Secret" && r.encrypted)
    })
    .await;
    let (open_id, secret_id) = (room_named(&app, "Open"), room_named(&app, "Secret"));

    // Off by default: core keeps the request.
    assert!(!app.sink.lock().core.state().link_previews);
    app.dispatch(Command::SelectRoom(open_id.clone()));
    app.dispatch(load(&open_id, &url));
    assert!(app.sink.lock().core.state().previews.is_empty());

    app.dispatch(Command::SetLinkPreviews(true));
    // On, but encrypted: core keeps it again.
    app.dispatch(Command::SelectRoom(secret_id.clone()));
    app.dispatch(load(&secret_id, &url));
    assert!(app.sink.lock().core.state().previews.is_empty());
    // Past core, the adapter refuses before any request.
    app.handle.send(load(&secret_id, &url));
    app.wait_for("the adapter's refusal", |l| {
        l.events
            .iter()
            .any(|e| matches!(e, Event::PreviewLoaded { result: Err(_), .. }))
    })
    .await;
    assert_eq!(answers(&app), 1);
    let log = tb.web_log().await;
    assert!(!log.contains("page.html"), "the page was fetched: {log}");

    // Unencrypted: the homeserver fetches the page and its picture.
    app.dispatch(Command::SelectRoom(open_id.clone()));
    app.dispatch(load(&open_id, &url));
    app.wait_for("the preview", |l| {
        !matches!(
            l.core.state().previews.get(&url),
            None | Some(PreviewState::Loading)
        )
    })
    .await;
    let state = app.sink.lock().core.state().previews.get(&url).cloned();
    let Some(PreviewState::Ready(card)) = state else {
        panic!("no preview: {state:?}");
    };
    assert_eq!(card.title.as_deref(), Some(TITLE));
    assert_eq!(card.description.as_deref(), Some(ABOUT));
    let image = card.image.expect("the page's picture");
    assert_eq!((image.width, image.height), (64, 32));
    let log = tb.web_log().await;
    assert!(log.contains("GET /page.html"), "no page request: {log}");
    assert!(log.contains("GET /pic.png"), "no picture request: {log}");
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(
    a_link_preview_comes_from_the_homeserver_and_never_for_an_encrypted_room,
    needs = [Capability::UrlPreview]
);
