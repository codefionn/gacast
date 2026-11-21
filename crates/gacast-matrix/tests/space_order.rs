//! The user's order of spaces through `MatrixService`, on Synapse and Conduit: moving a space
//! writes `m.space_order` room account data (MSC3230, sent under its unstable name as other
//! clients send it) on the spaces, a second session of the user reads the same order from the
//! server, and the app's list follows once sync brings the account data back.
//!
//! No exclusions: room account data is in the spec and both servers store any type of it.

use gacast_core::{Command, NewRoom, RoomId};
use gacast_testbed::ServerKind;
use matrix_sdk::{Client, config::SyncSettings, ruma::events::space_order::SpaceOrderEventContent};
use tempfile::tempdir;

mod common;
use common::*;

/// The ids of the app's spaces, in its order.
fn order(app: &App) -> Vec<RoomId> {
    let l = app.sink.lock();
    l.core.state().spaces.iter().map(|s| s.id.clone()).collect()
}

/// The `m.space_order` a bare client reads from the server for `space`, after a sync.
async fn stored(client: &Client, space: &RoomId) -> Option<String> {
    client.sync_once(SyncSettings::default()).await.unwrap();
    let id = matrix_sdk::ruma::RoomId::parse(space.as_str()).unwrap();
    let event = client
        .get_room(&id)?
        .account_data_static::<SpaceOrderEventContent>()
        .await
        .unwrap()?;
    Some(event.deserialize().unwrap().content.order.to_string())
}

async fn a_moved_space_keeps_its_place_on_the_server(server: ServerKind) {
    let tb = testbed(server).await;
    tb.homeserver(server)
        .unwrap()
        .register_user("alice", "pw-alice-1")
        .await
        .unwrap();
    let dir = tempdir().unwrap();
    let app = App::start(dir.path());
    app.login(&tb, "alice", "pw-alice-1").await;
    for name in ["One", "Two", "Three"] {
        app.dispatch(Command::CreateRoom(NewRoom::space(name)));
        app.wait_for("the space", |l| {
            l.core.state().pending.is_empty()
                && l.core.state().spaces.iter().any(|s| s.name == name)
        })
        .await;
    }
    let before = order(&app);
    assert_eq!(before.len(), 3);

    // The last space goes to the top.
    let (last, first) = (before[2].clone(), before[0].clone());
    app.dispatch(Command::MoveSpace {
        space: last.clone(),
        target: first.clone(),
        order: Vec::new(),
    });
    let want = vec![last.clone(), before[0].clone(), before[1].clone()];
    app.wait_for("the new order", |l| {
        l.core.state().spaces.iter().map(|s| &s.id).eq(want.iter())
    })
    .await;

    // Another session of alice reads the order from the server: the strings sort as the
    // spaces now stand.
    let other = Client::builder()
        .homeserver_url(tb.homeserver_url())
        .build()
        .await
        .expect("client");
    other
        .matrix_auth()
        .login_username("alice", "pw-alice-1")
        .send()
        .await
        .expect("login");
    let mut orders = Vec::new();
    for space in &want {
        orders.push(stored(&other, space).await.expect("an order on the server"));
    }
    assert!(orders.windows(2).all(|w| w[0] < w[1]), "{orders:?}");

    // One step back down: the app's list follows again.
    app.dispatch(Command::MoveSpace {
        space: last.clone(),
        target: before[0].clone(),
        order: Vec::new(),
    });
    let want = [before[0].clone(), last, before[1].clone()];
    app.wait_for("the order after the second move", |l| {
        l.core.state().spaces.iter().map(|s| &s.id).eq(want.iter())
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(a_moved_space_keeps_its_place_on_the_server);
