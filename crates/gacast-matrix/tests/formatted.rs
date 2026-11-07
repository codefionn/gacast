#![allow(clippy::await_holding_lock)] // guards are dropped before the awaits that follow
//! Formatted messages through `MatrixService`, on Synapse and Conduit: Markdown one client
//! sends arrives formatted at the other, and an edit keeps its formatting.
//!
//! No exclusions: every test runs on both servers.

use gacast_core::{Command, RichBlock, RichBody, TextKind, TimelineBody, TimelineItem};
use gacast_testbed::ServerKind;
use tempfile::tempdir;

mod common;
use common::*;

/// The rich body of the open item whose plain words are `plain`.
fn rich_item(l: &Log, plain: &str) -> Option<(TimelineItem, RichBody)> {
    open_items(l).into_iter().find_map(|i| match &i.body {
        TimelineBody::Rich(rich) if rich.plain == plain => {
            let rich = (**rich).clone();
            Some((i, rich))
        }
        _ => None,
    })
}

async fn markdown_arrives_formatted_and_an_edit_keeps_it(server: ServerKind) {
    let tb = testbed(server).await;
    for (user, pw) in [("alice", "pw-alice-1"), ("bob", "pw-bob-1")] {
        tb.homeserver(server)
            .unwrap()
            .register_user(user, pw)
            .await
            .unwrap();
    }
    let (da, db) = (tempdir().unwrap(), tempdir().unwrap());
    let alice = App::start(da.path());
    let bob = App::start(db.path());
    alice.login(&tb, "alice", "pw-alice-1").await;
    bob.login(&tb, "bob", "pw-bob-1").await;
    let room = dm_between(&alice, &bob, &format!("@bob:{}", tb.server_name())).await;

    let markdown = "## Plan\n\n**bold** and [docs](https://example.org/)\n\n- one\n- two";
    alice.dispatch(Command::SendText {
        room: room.clone(),
        body: markdown.into(),
    });
    bob.wait_for("bob gets the message formatted", |l| {
        rich_item(l, markdown).is_some()
    })
    .await;
    let (_, rich) = rich_item(&bob.sink.lock(), markdown).unwrap();
    assert_eq!(rich.kind, TextKind::Text);
    assert!(
        matches!(&rich.blocks[0], RichBlock::Heading { level: 2, spans } if spans[0].text == "Plan"),
        "{rich:#?}"
    );
    let spans = rich.blocks[1].spans();
    assert!(
        spans.iter().any(|s| s.text == "bold" && s.style.bold),
        "{rich:#?}"
    );
    assert!(
        spans
            .iter()
            .any(|s| s.text == "docs" && s.link.as_deref() == Some("https://example.org/")),
        "{rich:#?}"
    );
    let items = rich
        .blocks
        .iter()
        .filter(|b| matches!(b, RichBlock::ListItem { number: None, .. }))
        .count();
    assert_eq!(items, 2, "{rich:#?}");

    // Alice's own copy is formatted too, and she may edit it from its Markdown.
    alice
        .wait_for("alice has her message from the server", |l| {
            rich_item(l, markdown).is_some_and(|(i, _)| i.can_edit && i.event_id.is_some())
        })
        .await;
    let (mine, _) = rich_item(&alice.sink.lock(), markdown).unwrap();
    alice.dispatch(Command::EditMessage {
        room: room.clone(),
        item: mine.id.clone(),
        body: "now *italic*".into(),
    });
    bob.wait_for("bob sees the edit formatted", |l| {
        rich_item(l, "now *italic*").is_some_and(|(i, rich)| {
            i.edited
                && rich.blocks[0]
                    .spans()
                    .iter()
                    .any(|s| s.text == "italic" && s.style.italic)
        })
    })
    .await;
    tb.shutdown().await.unwrap();
}

gacast_testbed::server_matrix!(markdown_arrives_formatted_and_an_edit_keeps_it);
