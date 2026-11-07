//! End-to-end tests of the messaging features: two gacast apps in the schnellui simulator,
//! driven through their a11y trees against a testbed homeserver. Each test asserts what the
//! other person sees.
//!
//! Every test runs on Synapse and Conduit, except as noted:
//! - `bob_types_and_alice_sees_it`: the typing line
//! - `alice_reads_and_bob_sees_her_receipt`: the receipt avatar
//! - `a_bold_message_mentions_bob_with_a_pill`: bold text and an @-autocomplete pill
//! - `bob_replies_in_a_thread_and_alice_answers`: thread summary on the root, then the panel
//! - `bob_sees_three_versions_of_an_edited_message`: the "(edited)" dialog
//! - `alice_forwards_and_pins_a_message`: forwarded copy, pinned bar, jump to the pin
//! - `alice_searches_an_unencrypted_room_and_jumps_to_a_hit`: server search and jump
//! - `alice_creates_a_poll_bob_votes_alice_ends_it`: poll results on both sides
//! - `alice_shares_a_location_and_bob_opens_it`: coordinates and the OpenStreetMap link

#[path = "support/messages.rs"]
mod support;

use std::sync::Arc;

use gacast_core::{RichBlock, TimelineBody};
use gacast_platform::Browser;
use gacast_testbed::{ServerKind, Testbed};
use schnellui::a11y::Role;
use support::*;

/// So many messages after one that the timeline no longer shows it.
const FILLERS: usize = 30;

fn testbed(rt: &tokio::runtime::Runtime, server: ServerKind) -> Testbed {
    rt.block_on(Testbed::start(Testbed::server(server)))
        .unwrap()
}

fn dirs() -> (tempfile::TempDir, tempfile::TempDir) {
    (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
}

// ---- 1: typing and read receipts ----

/// Bob types: alice sees "bob is typing…". Bob sends and the line goes away.
fn bob_types_and_alice_sees_it(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let dirs = dirs();
    let (mut alice, mut bob) = alice_and_bob(&rt, &tb, server, &dirs);

    let typing_suffix = en_with("composer.typing_one", &[("name", "")]);
    // Conduit gives new users a display name with an emoji after the user name.
    let bob_typing = |d: &schnellui::a11y::A11yTreeDump| {
        has_label(d, |n| n.starts_with("bob") && n.ends_with(&typing_suffix))
    };
    bob.focus_composer();
    bob.sim.type_text("hello there");
    wait_both(
        &mut alice,
        &mut bob,
        "alice sees bob typing",
        bob_typing,
        |_| true,
    );

    bob.enter_in_composer();
    wait_both(
        &mut alice,
        &mut bob,
        "bob's message and no typing line",
        |d| has_text(d, "hello there") && !bob_typing(d),
        |_| true,
    );
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(bob_types_and_alice_sees_it);

/// Bob writes while alice looks away. She comes back to the window, which reads the room, and
/// bob sees her receipt avatar under his message.
fn alice_reads_and_bob_sees_her_receipt(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let dirs = dirs();
    let (mut alice, mut bob) = alice_and_bob(&rt, &tb, server, &dirs);

    alice.handle.ui().set_window_focused(false);
    bob.send_from_composer("hello there");
    alice.wait_for("bob's message", |d| has_text(d, "hello there"));
    let read_by = en_with("receipts.read_by", &[("names", "")]);
    let alice_read = |d: &schnellui::a11y::A11yTreeDump| {
        has_node(d, Role::Image, |n| {
            n.starts_with(&read_by) && n.contains("alice")
        })
    };
    // Away from the window, alice has not read it.
    bob.wait_state("bob's message is on the server", |s| {
        s.timeline.as_ref().is_some_and(|(_, items)| {
            items.last().is_some_and(|i| {
                i.is_remote() && i.body.text() == Some("hello there") && i.read_by.is_empty()
            })
        })
    });

    alice.handle.ui().set_window_focused(true);
    wait_both(
        &mut alice,
        &mut bob,
        "bob sees alice's receipt",
        |_| true,
        alice_read,
    );
    bob.wait_state("the receipt is on bob's message", |s| {
        s.timeline.as_ref().is_some_and(|(_, items)| {
            items.last().is_some_and(|i| {
                i.body.text() == Some("hello there")
                    && i.read_by
                        .iter()
                        .any(|r| r.user.as_str().starts_with("@alice:"))
            })
        })
    });
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_reads_and_bob_sees_her_receipt);

// ---- 2: formatting and mentions ----

/// Alice writes bold text and picks bob from the @ suggestions. Bob sees the bold words and the
/// pill that mentions him, highlighted.
fn a_bold_message_mentions_bob_with_a_pill(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let dirs = dirs();
    let (mut alice, mut bob) = alice_and_bob(&rt, &tb, server, &dirs);
    let bob_id = bob.user_id();

    alice.focus_composer();
    alice.sim.type_text("**loud** news for @bo");
    alice.click_where(
        "bob in the mention suggestions",
        Some(&en("composer.mentions")),
        |n| n.contains(&bob_id),
    );
    alice.focus_composer();
    alice.enter_in_composer();

    // The pill stands in the words of the message, after "news for".
    bob.wait_for("the pill that mentions bob", |d| {
        has_label(d, |n| n.contains("news for") && n.contains("bob"))
            && has_text(d, &en("timeline.mentions_you"))
    });
    bob.wait_state("the bold words", |s| {
        s.timeline.as_ref().is_some_and(|(_, items)| {
            items.iter().any(|i| {
                i.mentions_me
                    && matches!(&i.body, TimelineBody::Rich(rich) if rich.blocks.iter().any(|b| {
                        matches!(b, RichBlock::Paragraph(spans)
                            if spans.iter().any(|s| s.style.bold && s.text == "loud"))
                    }))
            })
        })
    });
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(a_bold_message_mentions_bob_with_a_pill);

// ---- 3: threads ----

/// Bob answers alice's message in a thread from its actions. Alice sees the reply count on the
/// root, opens the thread and answers there, and bob sees her answer in his thread panel.
fn bob_replies_in_a_thread_and_alice_answers(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let dirs = dirs();
    let (mut alice, mut bob) = alice_and_bob(&rt, &tb, server, &dirs);

    alice.send_from_composer("the root here");
    bob.wait_for("alice's message", |d| has_text(d, "the root here"));
    bob.open_actions_of("the root here");
    bob.click(&en("thread.reply_in_thread"));
    // The panel takes a reply once the thread is loaded.
    let loading = en("thread.loading");
    bob.wait_for("the loaded thread", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == en("thread.input"))
            && !has_label(d, |n| n == loading)
    });
    bob.type_keys_into(&en("thread.input"), "bob in the thread");
    bob.click(&en("thread.send"));

    let open = en("thread.open");
    let one = en_with("thread.replies.one", &[("count", "1")]);
    wait_both(
        &mut alice,
        &mut bob,
        "the thread summary with one reply",
        |d| has_name(d, |n| n.starts_with(&open) && n.ends_with(&one)),
        |_| true,
    );
    alice.click_where("the thread summary", None, |n| {
        n.starts_with(&open) && n.ends_with(&one)
    });
    alice.wait_for("bob's reply in the loaded thread", |d| {
        has_node(d, Role::MultilineTextInput, |n| n == en("thread.input"))
            && !has_label(d, |n| n == loading)
            && count_mentions(d, "bob in the thread") >= 2
    });
    alice.type_keys_into(&en("thread.input"), "alice answers");
    alice.click(&en("thread.send"));

    let two = en_with("thread.replies.other", &[("count", "2")]);
    wait_both(
        &mut alice,
        &mut bob,
        "alice's answer in bob's thread and two replies on the root",
        |d| has_name(d, |n| n.starts_with(&open) && n.ends_with(&two)),
        |d| mentions(d, "alice answers"),
    );
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(bob_replies_in_a_thread_and_alice_answers);

// ---- 4: edit history ----

/// Alice edits her message twice. Bob opens "(edited)" and sees all three versions.
fn bob_sees_three_versions_of_an_edited_message(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let dirs = dirs();
    let (mut alice, mut bob) = alice_and_bob(&rt, &tb, server, &dirs);

    alice.send_from_composer("first take");
    for (old, new) in [("first take", "second take"), ("second take", "third take")] {
        alice.wait_state(&format!("{old:?} is on the server"), |s| {
            s.timeline.as_ref().is_some_and(|(_, items)| {
                items
                    .iter()
                    .any(|i| i.is_remote() && i.body.text() == Some(old))
            })
        });
        alice.open_actions_of(old);
        alice.click(&en("message.edit"));
        alice.replace_and_send(new);
        alice.wait_for(&format!("{new:?} in alice's timeline"), |d| {
            has_text(d, new)
        });
    }

    let edited = en("message.edited");
    bob.wait_for("the twice edited message", |d| {
        has_text(d, "third take") && has_name(d, |n| n == edited)
    });
    bob.click_where("the (edited) link", None, |n| n == edited);
    bob.wait_for("three versions in the edit history", |d| {
        has_text(d, &en("edit_history.title"))
            && has_text(d, &en("edit_history.original"))
            && mentions(d, "first take")
            && mentions(d, "second take")
            && mentions(d, "third take")
    });
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(bob_sees_three_versions_of_an_edited_message);

// ---- 5: forward and pin ----

/// Alice forwards a message of their DM to a second room and pins it in the DM. Bob sees the
/// pinned bar, which jumps back to the message after many newer ones, and the forwarded copy.
fn alice_forwards_and_pins_a_message(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let dirs = dirs();
    let (mut alice, mut bob) = alice_and_bob(&rt, &tb, server, &dirs);

    alice.create_room("Lobby", true);
    alice_invites_bob_to_the_open_room(&mut alice, &mut bob, "Lobby");
    alice.open_dm_with("bob");
    bob.open_dm_with("alice");

    let pinned = "keep this in mind";
    alice.send_from_composer(pinned);
    alice.wait_state("the message is on the server", |s| {
        s.timeline.as_ref().is_some_and(|(_, items)| {
            items
                .iter()
                .any(|i| i.is_remote() && i.body.text() == Some(pinned))
        })
    });
    alice.open_actions_of(pinned);
    alice.click(&en("message.forward"));
    alice.click_where(
        "the Lobby in the forward dialog",
        Some(&en("forward.title")),
        |n| n == "Lobby",
    );
    // The click picks the room; Forward sends the copy.
    alice.click_where(
        "Forward in the forward dialog",
        Some(&en("forward.title")),
        |n| n == en("forward.send"),
    );
    alice.wait_for("the forward dialog closed", |d| {
        !has_text(d, &en("forward.title"))
    });
    alice.open_actions_of(pinned);
    alice.click(&en("message.pin"));
    // The pin's line reads "sender: words".
    let jump_prefix = en_with("pins.jump", &[("text", "")]);
    let is_pin = |n: &str| n.starts_with(&jump_prefix) && n.ends_with(pinned);
    alice.wait_for("alice's pinned bar", |d| has_name(d, is_pin));
    alice.send_fillers(FILLERS);

    let last = format!("filler {FILLERS}");
    bob.wait_for("the pinned bar over the newest messages", |d| {
        has_name(d, is_pin) && has_text(d, &last)
    });
    let before = count_mentions(&bob.sim.tree(), pinned);
    bob.click_where("the pin", None, is_pin);
    bob.wait_for("the pinned message in view", |d| {
        count_mentions(d, pinned) > before && !has_text(d, &last)
    });

    bob.click_starting_with("Rooms on ");
    bob.click("Lobby");
    bob.wait_for("the forwarded copy in the Lobby", |d| has_text(d, pinned));
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_forwards_and_pins_a_message);

// ---- 6: search ----

/// Alice searches her unencrypted room on the server and jumps to the hit, which is far above
/// the newest messages.
fn alice_searches_an_unencrypted_room_and_jumps_to_a_hit(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    rt.block_on(
        tb.homeserver(server)
            .unwrap()
            .register_user("alice", "pw-alice-1"),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut alice = open(dir.path(), Arc::new(RecordingBrowser::default()));
    alice.submit_login(
        tb.homeserver_url().as_str(),
        "alice",
        "pw-alice-1",
        "Sign in",
    );
    alice.wait_for_button("Add");
    alice.create_room("Notes", false);
    alice.wait_for("the room is not encrypted", |d| {
        has_name(d, |n| n == en("timeline.not_encrypted"))
    });

    let hit = "apple pie recipe";
    alice.send_from_composer(hit);
    alice.send_fillers(FILLERS);
    let last = format!("filler {FILLERS}");
    alice.wait_for("the hit out of view", |d| {
        has_text(d, &last) && !mentions(d, hit)
    });

    alice.click(&en("search.button"));
    alice.type_into(&en("search.input"), "apple");
    alice.click(&en("search.go"));
    let count = en_with("search.count.one", &[("count", "1")]);
    alice.wait_for("one hit", |d| mentions(d, &count) && mentions(d, hit));
    let before = count_mentions(&alice.sim.tree(), hit);
    // A hit is named by its sender and time.
    let time = en_with("search.hit", &[("name", ""), ("time", "")]);
    alice.click_where("the hit", None, |n| {
        n.starts_with("alice") && n.contains(time.trim_end())
    });
    alice.wait_for("the hit in the timeline", |d| {
        count_mentions(d, hit) > before && !has_text(d, &last)
    });
    drop(alice);
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_searches_an_unencrypted_room_and_jumps_to_a_hit);

// ---- 7: polls ----

/// Alice creates a poll, bob votes, alice ends it, and both see the result.
fn alice_creates_a_poll_bob_votes_alice_ends_it(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let dirs = dirs();
    let (mut alice, mut bob) = alice_and_bob(&rt, &tb, server, &dirs);

    alice.click(&en("composer.poll"));
    alice.wait_for("the poll dialog", |d| {
        has_node(d, Role::TextInput, |n| n == en("poll.question"))
    });
    alice.type_into(&en("poll.question"), "Tea or coffee?");
    alice.type_into(&en_with("poll.answer", &[("n", "1")]), "Tea");
    alice.type_into(&en_with("poll.answer", &[("n", "2")]), "Coffee");
    alice.click_where("the disclosed kind", None, |n| {
        n == en("poll.kind.disclosed")
    });
    alice.click(&en("poll.create"));

    bob.wait_for("the poll", |d| {
        mentions(d, "Tea or coffee?") && has_node(d, Role::Button, |n| n == "Tea")
    });
    bob.click("Tea");
    let result = en_with(
        "poll.answer_result",
        &[
            ("votes", &en_with("poll.votes.one", &[("count", "1")])),
            ("percent", "100"),
        ],
    );
    alice.wait_for("bob's vote", |d| has_text(d, &result));
    alice.click(&en("poll.end"));

    let ended = en("poll.ended");
    let winner = en("poll.winner");
    wait_both(
        &mut alice,
        &mut bob,
        "the ended poll and its result on both sides",
        |d| has_text(d, &ended) && has_text(d, &result) && has_text(d, &winner),
        |d| has_text(d, &ended) && has_text(d, &result) && has_text(d, &winner),
    );
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_creates_a_poll_bob_votes_alice_ends_it);

// ---- 8: location ----

/// Alice shares a place through the dialog. Bob sees its description and coordinates, and
/// Open in browser hands his browser the OpenStreetMap page.
fn alice_shares_a_location_and_bob_opens_it(server: ServerKind) {
    let _serial = serial();
    let rt = runtime();
    let tb = testbed(&rt, server);
    let dirs = dirs();
    let bob_browser = Arc::new(RecordingBrowser::default());
    let browsers: (Arc<dyn Browser>, Arc<dyn Browser>) =
        (Arc::new(RecordingBrowser::default()), bob_browser.clone());
    let (mut alice, mut bob) = alice_and_bob_in_a_dm(&rt, &tb, server, &dirs, browsers);

    alice.click(&en("composer.location"));
    alice.wait_for("the location dialog", |d| {
        has_node(d, Role::TextInput, |n| n == en("location.latitude"))
    });
    alice.type_into(&en("location.latitude"), "52.5163");
    alice.type_into(&en("location.longitude"), "13.3777");
    alice.type_into(&en("location.description"), "Brandenburg Gate");
    alice.click(&en("location.send"));

    let coordinates = en_with("location.coordinates", &[("place", "52.5163, 13.3777")]);
    bob.wait_for("the location", |d| {
        has_text(d, "Brandenburg Gate")
            && has_text(d, &coordinates)
            && has_node(d, Role::Button, |n| n == en("location.open"))
    });
    bob.click(&en("location.open"));
    let want = "https://www.openstreetmap.org/?mlat=52.5163&mlon=13.3777#map=16/52.5163/13.3777";
    let start = std::time::Instant::now();
    // The app hands the link to the browser on a thread of its own.
    while !bob_browser.opened().iter().any(|u| u.as_str() == want) {
        bob.step();
        assert!(
            start.elapsed() < TIMEOUT,
            "bob's browser never opened the map; it opened {:?}",
            bob_browser.opened()
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    drop((alice, bob));
    rt.block_on(tb.shutdown()).unwrap();
}

gacast_testbed::server_matrix!(alice_shares_a_location_and_bob_opens_it);
