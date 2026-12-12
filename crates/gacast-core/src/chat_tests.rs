//! Reactions, replies, edits, deletes, attachments and the Explore search.

use crate::{
    Account, AccountId, Attachment, Change, Command, Core, Event, EventId, ItemOp, ItemOpKind,
    ListDiff, MediaId, MediaState, Membership, Message, MessageTrust, PendingOp, Protection,
    PublicRoom, RoomId, RoomSummary, SaveState, SendState, Thumbnail, TimelineBody, TimelineId,
    TimelineItem, UserId,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn tid(s: &str) -> TimelineId {
    TimelineId::new(s)
}

fn item(id: &str, own: bool, remote: bool, body: TimelineBody) -> TimelineItem {
    TimelineItem {
        id: tid(id),
        send_state: SendState::Sent,
        own,
        trust: MessageTrust::Encrypted,
        event_id: remote.then(|| EventId::new(format!("${id}:x")).unwrap()),
        sender: UserId::new(if own { "@a:x" } else { "@b:x" }).unwrap(),
        sender_name: None,
        can_edit: own && remote && body.text().is_some(),
        read_by: Vec::new(),
        mentions: Box::default(),
        mentioned: Box::default(),
        mentions_me: false,
        thread: None,
        body,
        timestamp_ms: 1,
        reactions: Vec::new(),
        reply_to: None,
        edited: false,
        sender_avatar: None,
    }
}

fn text(s: &str) -> TimelineBody {
    TimelineBody::Text(s.into())
}

fn picture(mxc: &str) -> TimelineBody {
    TimelineBody::Image(Box::new(Attachment {
        name: "cat.png".into(),
        caption: None,
        mime: Some("image/png".into()),
        size: Some(10),
        width: Some(2),
        height: Some(2),
        media: Some(MediaId::new(mxc)),
        spoiler: false,
    }))
}

/// Signed in, with `!r:x` open and four messages: theirs, mine, mine unsent, their picture.
fn open_room() -> Core {
    open_room_with(true)
}

/// An open room; `loaded` says whether the account's saved settings came in.
fn open_room_with(loaded: bool) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    if loaded {
        c.apply(Event::SendReadReceipts(true));
    }
    let room = |id: &str| RoomSummary {
        id: rid(id),
        name: id.into(),
        is_dm: false,
        unread: 0,
        highlight: 0,
        parent_spaces: vec![],
        encrypted: true,
        membership: Membership::Joined,
        dm_peer: None,
        can_join_call: true,
        marked_unread: false,
        alias: None,
        can_notify_room: false,
        can_pin: false,
        can_redact: false,
        is_call: false,
        preview: None,
        avatar: None,
    };
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        room("!r:x"),
        room("!next:x"),
    ])));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Reset(vec![
            item("theirs", false, true, text("hello")),
            item("mine", true, true, text("hi")),
            item("unsent", true, false, text("on its way")),
            item("pic", false, true, picture("mxc://x/cat")),
        ]),
    });
    c
}

fn pending(kind: ItemOpKind) -> ItemOp {
    ItemOp { kind, error: None }
}

#[test]
fn a_reaction_is_pending_at_once_and_clears_when_it_is_queued() {
    let mut c = open_room();
    let toggle = |item: &str, key: &str| Command::ToggleReaction {
        room: rid("!r:x"),
        item: tid(item),
        key: key.into(),
    };
    assert!(c.dispatch(toggle("theirs", "👍")).is_some());
    assert_eq!(
        c.state().item_ops.get(&tid("theirs")),
        Some(&pending(ItemOpKind::React))
    );
    let done = c.apply(Event::ItemOpFinished {
        room: rid("!r:x"),
        item: tid("theirs"),
        kind: ItemOpKind::React,
        error: None,
    });
    assert_eq!(done, [Change::ItemOp(tid("theirs"))]);
    assert!(c.state().item_ops.is_empty());

    // Nothing to react to: an unsent message, an empty key, a closed room, an unknown item.
    assert!(c.dispatch(toggle("unsent", "👍")).is_none());
    assert!(c.dispatch(toggle("theirs", " ")).is_none());
    assert!(c.dispatch(toggle("nope", "👍")).is_none());
    assert!(
        c.dispatch(Command::ToggleReaction {
            room: rid("!other:x"),
            item: tid("theirs"),
            key: "👍".into(),
        })
        .is_none()
    );
    assert!(c.state().item_ops.is_empty());
}

#[test]
fn a_failed_item_op_keeps_its_error_until_dismissed_or_replaced() {
    let mut c = open_room();
    let edit = Command::EditMessage {
        room: rid("!r:x"),
        item: tid("mine"),
        body: "hi there".into(),
    };
    assert!(c.dispatch(edit.clone()).is_some());
    let why = Message::new("err.external");
    c.apply(Event::ItemOpFinished {
        room: rid("!r:x"),
        item: tid("mine"),
        kind: ItemOpKind::Edit,
        error: Some(why.clone()),
    });
    assert_eq!(
        c.state().item_ops.get(&tid("mine")),
        Some(&ItemOp {
            kind: ItemOpKind::Edit,
            error: Some(why)
        })
    );
    // A late answer for an op that is not on its way changes nothing.
    assert!(
        c.apply(Event::ItemOpFinished {
            room: rid("!r:x"),
            item: tid("mine"),
            kind: ItemOpKind::Edit,
            error: None,
        })
        .is_empty()
    );
    // Trying again replaces the error with the pending op.
    assert!(c.dispatch(edit).is_some());
    assert_eq!(
        c.state().item_ops.get(&tid("mine")),
        Some(&pending(ItemOpKind::Edit))
    );
    c.apply(Event::ItemOpFinished {
        room: rid("!r:x"),
        item: tid("mine"),
        kind: ItemOpKind::Edit,
        error: Some(Message::new("err.external")),
    });
    assert!(
        c.dispatch(Command::DismissItemError { item: tid("mine") })
            .is_none()
    );
    assert!(c.state().item_ops.is_empty());
}

#[test]
fn only_own_sent_text_can_be_edited_and_only_to_something_new() {
    let mut c = open_room();
    let edit = |item: &str, body: &str| Command::EditMessage {
        room: rid("!r:x"),
        item: tid(item),
        body: body.into(),
    };
    assert!(c.dispatch(edit("theirs", "x")).is_none(), "not mine");
    assert!(c.dispatch(edit("unsent", "x")).is_none(), "not sent yet");
    assert!(c.dispatch(edit("mine", "hi")).is_none(), "unchanged");
    assert!(c.dispatch(edit("mine", "  ")).is_none(), "empty");
    assert!(c.state().item_ops.is_empty());
    assert!(c.dispatch(edit("mine", "hi!")).is_some());
}

#[test]
fn a_formatted_message_of_mine_can_be_edited_from_its_plain_words() {
    let mut c = open_room();
    let rich = crate::RichBody::plain(crate::TextKind::Text, "**bold**");
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::PushBack(item("fmt", true, true, TimelineBody::Rich(Box::new(rich)))),
    });
    let edit = |body: &str| Command::EditMessage {
        room: rid("!r:x"),
        item: tid("fmt"),
        body: body.into(),
    };
    assert!(c.dispatch(edit("**bold**")).is_none(), "unchanged");
    assert!(c.dispatch(edit("*italic*")).is_some());
}

#[test]
fn delete_is_for_own_messages_and_runs_once() {
    let mut c = open_room();
    let delete = |item: &str| Command::DeleteMessage {
        room: rid("!r:x"),
        item: tid(item),
    };
    assert!(c.dispatch(delete("theirs")).is_none());
    assert!(c.dispatch(delete("mine")).is_some());
    assert!(c.dispatch(delete("mine")).is_none(), "already on its way");
    // An unsent own message can be taken back too.
    assert!(c.dispatch(delete("unsent")).is_some());
}

#[test]
fn a_reply_needs_a_message_the_server_has() {
    let mut c = open_room();
    let reply = |to: &str, body: &str| Command::SendReply {
        room: rid("!r:x"),
        to: EventId::new(to).unwrap(),
        body: body.into(),
    };
    assert!(c.dispatch(reply("$theirs:x", "sure")).is_some());
    assert!(c.dispatch(reply("$theirs:x", " ")).is_none());
    assert!(c.dispatch(reply("$gone:x", "sure")).is_none());
}

#[test]
fn opening_another_room_forgets_ops_media_and_saves() {
    let mut c = open_room();
    c.dispatch(Command::DeleteMessage {
        room: rid("!r:x"),
        item: tid("mine"),
    });
    c.dispatch(Command::LoadMedia {
        room: rid("!r:x"),
        media: MediaId::new("mxc://x/cat"),
    });
    c.dispatch(Command::SaveAttachment {
        room: rid("!r:x"),
        item: tid("pic"),
    });
    assert_eq!(c.state().item_ops.len(), 1);
    assert_eq!(c.state().media.len(), 1);
    assert_eq!(c.state().saves.len(), 1);
    // The same room again keeps them, like it keeps the timeline.
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    assert_eq!(c.state().item_ops.len(), 1);
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert!(c.state().item_ops.is_empty());
    assert!(c.state().media.is_empty());
    assert!(c.state().saves.is_empty());
    // Answers that arrive now belong to nothing.
    let pixels = Thumbnail {
        rgba: vec![0; 4],
        width: 1,
        height: 1,
    };
    assert!(
        c.apply(Event::MediaLoaded {
            media: MediaId::new("mxc://x/cat"),
            result: Ok(pixels),
        })
        .is_empty()
    );
    assert!(
        c.apply(Event::AttachmentSaved {
            room: rid("!r:x"),
            item: tid("pic"),
            result: Ok("/d/cat.png".into()),
        })
        .is_empty()
    );
}

#[test]
fn a_picture_loads_once_and_a_failed_load_can_be_retried() {
    let mut c = open_room();
    let media = MediaId::new("mxc://x/cat");
    let load = Command::LoadMedia {
        room: rid("!r:x"),
        media: media.clone(),
    };
    assert!(c.dispatch(load.clone()).is_some());
    assert_eq!(c.state().media.get(&media), Some(&MediaState::Loading));
    assert!(c.dispatch(load.clone()).is_none(), "already loading");
    let failed = c.apply(Event::MediaLoaded {
        media: media.clone(),
        result: Err(Message::new("err.external")),
    });
    assert_eq!(failed, [Change::Media(media.clone())]);
    assert!(matches!(
        c.state().media.get(&media),
        Some(MediaState::Failed(_))
    ));
    assert!(c.dispatch(load.clone()).is_some(), "retry");
    let pixels = Thumbnail {
        rgba: vec![1, 2, 3, 4],
        width: 1,
        height: 1,
    };
    c.apply(Event::MediaLoaded {
        media: media.clone(),
        result: Ok(pixels.clone()),
    });
    assert_eq!(
        c.state().media.get(&media),
        Some(&MediaState::Ready(pixels))
    );
    assert!(c.dispatch(load).is_none(), "already there");
}

#[test]
fn saving_needs_an_attachment_and_reports_the_path() {
    let mut c = open_room();
    let save = |item: &str| Command::SaveAttachment {
        room: rid("!r:x"),
        item: tid(item),
    };
    assert!(c.dispatch(save("theirs")).is_none(), "a text has no file");
    assert!(c.dispatch(save("pic")).is_some());
    assert_eq!(c.state().saves.get(&tid("pic")), Some(&SaveState::Saving));
    assert!(c.dispatch(save("pic")).is_none(), "already saving");
    let saved = c.apply(Event::AttachmentSaved {
        room: rid("!r:x"),
        item: tid("pic"),
        result: Ok("/d/cat.png".into()),
    });
    assert_eq!(saved, [Change::Save(tid("pic"))]);
    assert_eq!(
        c.state().saves.get(&tid("pic")),
        Some(&SaveState::Saved("/d/cat.png".into()))
    );
    // Saving again makes another copy.
    assert!(c.dispatch(save("pic")).is_some());
}

#[test]
fn sending_a_file_is_pending_until_it_is_queued() {
    let mut c = open_room();
    let send = |room: &str| Command::SendFile {
        room: rid(room),
        path: "/tmp/a.png".into(),
        thread: None,
        spoiler: false,
    };
    assert!(c.dispatch(send("!other:x")).is_none());
    assert!(c.dispatch(send("!r:x")).is_some());
    assert!(c.state().pending.contains(&PendingOp::SendFile));
    c.apply(Event::OpFinished {
        op: PendingOp::SendFile,
        error: Some(Message::new("err.attach_read")),
    });
    assert!(!c.state().pending.contains(&PendingOp::SendFile));
    assert!(c.state().errors.contains_key(&PendingOp::SendFile));
    // The next send clears the old error.
    assert!(c.dispatch(send("!r:x")).is_some());
    assert!(!c.state().errors.contains_key(&PendingOp::SendFile));
    // The dialog is only for the open room.
    let attach = |room: &str| Command::AttachFile {
        room: rid(room),
        title: "Send a file".into(),
        thread: None,
        spoiler: false,
    };
    assert!(c.dispatch(attach("!other:x")).is_none());
    assert!(c.dispatch(attach("!r:x")).is_some());
}

#[test]
fn a_file_for_a_thread_keeps_its_root_on_the_way_to_the_adapter() {
    let mut c = open_room();
    let root = Some(crate::EventId::new("$root").unwrap());
    let attach = Command::AttachFile {
        room: rid("!r:x"),
        title: "Send a file".into(),
        thread: root.clone(),
        spoiler: true,
    };
    assert_eq!(c.dispatch(attach.clone()), Some(attach));
    let send = Command::SendFile {
        room: rid("!r:x"),
        path: "/tmp/a.png".into(),
        thread: root,
        spoiler: true,
    };
    assert_eq!(c.dispatch(send.clone()), Some(send));
    assert!(c.state().pending.contains(&PendingOp::SendFile));
}

fn public(id: &str) -> PublicRoom {
    PublicRoom {
        id: rid(id),
        alias: None,
        name: Some(id.into()),
        topic: None,
        members: 1,
        is_space: false,
        knock: false,
    }
}

#[test]
fn a_search_replaces_the_explore_list_and_drops_stale_answers() {
    let mut c = open_room();
    c.dispatch(Command::OpenExplore);
    c.apply(Event::PublicRooms(vec![public("!all:x")]));
    assert!(c.state().explore.loaded);

    let sent = c.dispatch(Command::SearchExplore {
        term: "  rust ".into(),
        server: Some(" ".into()),
    });
    assert_eq!(
        sent,
        Some(Command::SearchExplore {
            term: "rust".into(),
            server: None,
        })
    );
    assert!(!c.state().explore.loaded);
    assert_eq!(c.state().explore.term, "rust");
    assert!(c.state().pending.contains(&PendingOp::SearchExplore));

    // The whole directory, asked for before the search, comes in late: not the answer.
    assert!(
        c.apply(Event::PublicRooms(vec![public("!all:x")]))
            .is_empty()
    );
    // So does the answer to an older search.
    assert!(
        c.apply(Event::ExploreResults {
            term: "ru".into(),
            server: None,
            rooms: vec![public("!old:x")],
        })
        .is_empty()
    );
    let got = c.apply(Event::ExploreResults {
        term: "rust".into(),
        server: None,
        rooms: vec![public("!rust:x")],
    });
    assert_eq!(got, [Change::Explore]);
    assert!(c.state().explore.loaded);
    assert_eq!(c.state().explore.rooms, vec![public("!rust:x")]);
    c.apply(Event::OpFinished {
        op: PendingOp::SearchExplore,
        error: None,
    });
    assert!(!c.state().pending.contains(&PendingOp::SearchExplore));

    // Opening Explore again starts from the whole directory.
    c.dispatch(Command::OpenExplore);
    assert_eq!(c.state().explore.term, "");
    assert!(
        !c.apply(Event::PublicRooms(vec![public("!all:x")]))
            .is_empty()
    );
}

fn mark_read() -> Command {
    Command::MarkRead {
        room: rid("!r:x"),
        up_to: None,
        private: false,
    }
}

#[test]
fn mark_read_names_the_newest_remote_message_once() {
    let mut c = open_room();
    // The unsent one has no event yet, so the receipt goes to the picture.
    assert_eq!(
        c.dispatch(mark_read()),
        Some(Command::MarkRead {
            room: rid("!r:x"),
            up_to: Some(EventId::new("$pic:x").unwrap()),
            private: false,
        })
    );
    assert_eq!(c.dispatch(mark_read()), None, "nothing new to read");
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::PushBack(item("new", false, true, text("more"))),
    });
    assert!(
        c.dispatch(mark_read()).is_some(),
        "a new message is read again"
    );
    // A room that is not open is not read.
    assert_eq!(
        c.dispatch(Command::MarkRead {
            room: rid("!next:x"),
            up_to: None,
            private: false,
        }),
        None
    );
}

#[test]
fn no_receipt_goes_out_before_the_setting_loads() {
    let mut c = open_room();
    // A switch of account forgets the old account's choice.
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@b:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    assert!(!c.state().read_settings_loaded);
    let mut c = open_room_with(false);
    assert_eq!(
        c.dispatch(mark_read()),
        None,
        "public or private is not known yet"
    );
    assert_eq!(
        c.apply(Event::SendReadReceipts(false)),
        [Change::SendReadReceipts]
    );
    assert!(matches!(
        c.dispatch(mark_read()),
        Some(Command::MarkRead { private: true, .. })
    ));
}

#[test]
fn receipts_turned_off_send_a_private_receipt() {
    let mut c = open_room();
    assert!(c.dispatch(Command::SetSendReadReceipts(false)).is_some());
    assert!(!c.state().send_read_receipts);
    assert_eq!(c.dispatch(Command::SetSendReadReceipts(false)), None);
    assert!(matches!(
        c.dispatch(mark_read()),
        Some(Command::MarkRead { private: true, .. })
    ));
    assert_eq!(
        c.apply(Event::SendReadReceipts(true)),
        [Change::SendReadReceipts]
    );
    assert!(c.state().send_read_receipts);
}

#[test]
fn the_fully_read_marker_is_kept_from_when_the_room_opened() {
    let mut c = open_room();
    let at = |e: &str| Event::FullyRead {
        room: rid("!r:x"),
        event: Some(EventId::new(e).unwrap()),
    };
    assert_eq!(c.apply(at("$theirs:x")), [Change::FullyRead]);
    // Reading moves the marker on the server, but the line stays where it was.
    assert!(c.apply(at("$pic:x")).is_empty());
    assert_eq!(
        c.state().fully_read,
        Some((rid("!r:x"), Some(EventId::new("$theirs:x").unwrap())))
    );
    // Another room's marker is ignored, and opening another room forgets it.
    assert!(
        c.apply(Event::FullyRead {
            room: rid("!next:x"),
            event: None
        })
        .is_empty()
    );
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert_eq!(c.state().fully_read, None);
}

#[test]
fn mark_unread_goes_out_only_when_it_changes_the_flag() {
    let mut c = open_room();
    let set = |unread: bool| Command::SetMarkedUnread {
        room: rid("!next:x"),
        unread,
    };
    assert_eq!(c.dispatch(set(false)), None);
    assert_eq!(c.dispatch(set(true)), Some(set(true)));
    assert_eq!(
        c.dispatch(Command::SetMarkedUnread {
            room: rid("!gone:x"),
            unread: true
        }),
        None
    );
}

fn pill(start: usize, end: usize, target: crate::MentionTarget) -> crate::Mention {
    crate::Mention { start, end, target }
}

fn open_room_notifying(may: bool) -> Core {
    let mut c = open_room();
    let mut rooms = c.state().rooms.clone();
    for r in &mut rooms {
        r.can_notify_room = may;
        r.alias = (r.id.as_str() == "!next:x").then(|| "#next:x".into());
    }
    c.apply(Event::RoomsChanged(ListDiff::Reset(rooms)));
    c
}

#[test]
fn a_mention_send_keeps_its_pills_and_needs_the_open_room() {
    let mut c = open_room_notifying(false);
    let bob = crate::MentionTarget::User(UserId::new("@b:x").unwrap());
    let send = |room: &str, body: &str, mentions: Vec<crate::Mention>| Command::SendMentions {
        room: rid(room),
        body: body.into(),
        mentions,
        reply_to: None,
        spoiler: false,
    };
    let cmd = send("!r:x", "hi Bob", vec![pill(3, 6, bob.clone())]);
    assert_eq!(c.dispatch(cmd.clone()), Some(cmd));
    assert!(c.dispatch(send("!next:x", "hi Bob", vec![])).is_none());
    assert!(c.dispatch(send("!r:x", "  ", vec![])).is_none());
    // A pill outside the text is refused.
    assert!(
        c.dispatch(send("!r:x", "hi", vec![pill(3, 6, bob)]))
            .is_none()
    );
}

#[test]
fn a_mention_of_the_room_needs_the_power_to_notify_it() {
    let send = || Command::SendMentions {
        room: rid("!r:x"),
        body: "@room look".into(),
        mentions: vec![pill(0, 5, crate::MentionTarget::Everyone)],
        reply_to: None,
        spoiler: false,
    };
    let mut c = open_room_notifying(false);
    match c.dispatch(send()) {
        Some(Command::SendMentions { mentions, .. }) => assert!(mentions.is_empty()),
        other => panic!("{other:?}"),
    }
    let mut c = open_room_notifying(true);
    assert_eq!(c.dispatch(send()), Some(send()));
}

#[test]
fn a_mention_reply_needs_a_message_the_server_has() {
    let mut c = open_room();
    let reply = |to: &str| Command::SendMentions {
        room: rid("!r:x"),
        body: "sure".into(),
        mentions: vec![],
        reply_to: Some(EventId::new(to).unwrap()),
        spoiler: false,
    };
    assert!(c.dispatch(reply("$theirs:x")).is_some());
    assert!(c.dispatch(reply("$gone:x")).is_none());
}

#[test]
fn a_spoiler_keeps_its_mark_when_core_drops_an_at_room_pill() {
    let send = || Command::SendMentions {
        room: rid("!r:x"),
        body: "@room the end".into(),
        mentions: vec![pill(0, 5, crate::MentionTarget::Everyone)],
        reply_to: None,
        spoiler: true,
    };
    let mut c = open_room_notifying(false);
    match c.dispatch(send()) {
        Some(Command::SendMentions {
            mentions, spoiler, ..
        }) => {
            assert!(mentions.is_empty());
            assert!(spoiler, "the spoiler mark goes on to the adapter");
        }
        other => panic!("expected the send, got {other:?}"),
    }
}

#[test]
fn mention_suggestions_offer_the_senders_while_the_members_load() {
    let c = open_room();
    let s = c.state();
    let users: Vec<String> = crate::mention_suggestions(s, &rid("!r:x"), "b:", false)
        .into_iter()
        .map(|m| m.detail)
        .collect();
    assert_eq!(
        users,
        vec!["@b:x".to_owned()],
        "once each, the user left out"
    );
}

#[test]
fn mention_suggestions_list_members_rooms_and_everyone() {
    let mut c = open_room_notifying(true);
    // The member list loads once, without the member panel.
    let list = Command::ListMembers { room: rid("!r:x") };
    assert!(c.dispatch(list.clone()).is_some());
    c.apply(Event::MembersChanged {
        room: rid("!r:x"),
        members: vec![
            crate::Member {
                user: UserId::new("@a:x").unwrap(),
                name: Some("Me".into()),
                avatar: None,
            },
            crate::Member {
                user: UserId::new("@b:x").unwrap(),
                name: Some("Bob".into()),
                avatar: None,
            },
        ],
    });
    assert!(c.state().side_panel.is_none());
    assert!(c.dispatch(list).is_none(), "already loaded");
    let s = c.state();
    let labels = |v: Vec<crate::MentionSuggestion>| -> Vec<String> {
        v.into_iter().map(|m| m.label).collect()
    };
    assert_eq!(
        labels(crate::mention_suggestions(s, &rid("!r:x"), "", false)),
        vec!["@room".to_owned(), "Bob".to_owned()],
        "the user is not offered"
    );
    assert_eq!(
        labels(crate::mention_suggestions(s, &rid("!r:x"), "bo", false)),
        vec!["Bob".to_owned()]
    );
    assert_eq!(
        labels(crate::mention_suggestions(s, &rid("!r:x"), "next", true)),
        vec!["#next:x".to_owned()]
    );
    // A room without an alias goes by its id.
    assert_eq!(
        labels(crate::mention_suggestions(s, &rid("!r:x"), "r:x", true)),
        vec!["!r:x".to_owned()]
    );
    // No @room without the right to notify it; before the members load, the senders.
    let c = open_room_notifying(false);
    assert_eq!(
        labels(crate::mention_suggestions(
            c.state(),
            &rid("!r:x"),
            "",
            false
        )),
        vec!["@b:x".to_owned()]
    );
}

#[test]
fn mention_pills_are_found_in_the_text() {
    use crate::MentionTarget::{Everyone, User};
    let bob = User(UserId::new("@b:x").unwrap());
    let found = crate::locate_mentions(
        "Bob and Bob, @room",
        &[
            ("Bob".into(), bob.clone()),
            ("Bob".into(), bob.clone()),
            ("@room".into(), Everyone),
            ("Gone".into(), bob.clone()),
        ],
    );
    assert_eq!(
        found,
        vec![
            pill(0, 3, bob.clone()),
            pill(8, 11, bob),
            pill(13, 18, Everyone)
        ]
    );
}

fn edited_room() -> Core {
    let mut c = open_room();
    let mut edited = item("ed", true, true, text("third"));
    edited.edited = true;
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::PushBack(edited),
    });
    c
}

fn open_history(item: &str) -> Command {
    Command::OpenEditHistory {
        room: rid("!r:x"),
        item: tid(item),
        event: EventId::new(format!("${item}:x")).unwrap(),
    }
}

fn version(body: &str, at: u64, original: bool) -> crate::EditVersion {
    crate::EditVersion {
        sender: UserId::new("@a:x").unwrap(),
        timestamp_ms: at,
        body: text(body),
        original,
    }
}

#[test]
fn edit_history_opens_only_for_an_edited_message_of_the_open_room() {
    let mut c = edited_room();
    assert!(c.dispatch(open_history("mine")).is_none(), "never edited");
    assert!(c.dispatch(open_history("nope")).is_none(), "unknown");
    assert!(
        c.dispatch(Command::OpenEditHistory {
            room: rid("!r:x"),
            item: tid("ed"),
            event: EventId::new("$other:x").unwrap(),
        })
        .is_none(),
        "another event"
    );
    assert!(c.state().edit_history.is_none());
    assert!(c.dispatch(open_history("ed")).is_some());
    let h = c.state().edit_history.as_ref().unwrap();
    assert_eq!(h.state, crate::EditHistoryState::Loading);
    assert!(c.dispatch(Command::CloseEditHistory).is_none());
    assert!(c.state().edit_history.is_none());
}

#[test]
fn edit_history_lists_versions_newest_first_or_its_error() {
    let mut c = edited_room();
    c.dispatch(open_history("ed"));
    let changes = c.apply(Event::EditHistoryLoaded {
        room: rid("!r:x"),
        item: tid("ed"),
        result: Ok(vec![
            version("second", 20, false),
            version("first", 10, true),
            version("third", 30, false),
        ]),
    });
    assert_eq!(changes, [Change::EditHistory]);
    let crate::EditHistoryState::Loaded(v) = &c.state().edit_history.as_ref().unwrap().state else {
        panic!("not loaded");
    };
    let bodies: Vec<_> = v.iter().map(|v| v.body.text().unwrap()).collect();
    assert_eq!(bodies, ["third", "second", "first"]);

    c.dispatch(open_history("ed"));
    c.apply(Event::EditHistoryLoaded {
        room: rid("!r:x"),
        item: tid("ed"),
        result: Err(Message::new("error.network")),
    });
    assert!(matches!(
        c.state().edit_history.as_ref().unwrap().state,
        crate::EditHistoryState::Failed(_)
    ));
}

#[test]
fn a_late_edit_history_answer_after_close_or_room_switch_is_dropped() {
    let mut c = edited_room();
    c.dispatch(open_history("ed"));
    c.dispatch(Command::CloseEditHistory);
    let late = || Event::EditHistoryLoaded {
        room: rid("!r:x"),
        item: tid("ed"),
        result: Ok(vec![version("first", 10, true)]),
    };
    assert!(c.apply(late()).is_empty());
    c.dispatch(open_history("ed"));
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert!(c.state().edit_history.is_none(), "closed with its room");
    assert!(c.apply(late()).is_empty());
}

// ---- threads ----

fn eid(s: &str) -> EventId {
    EventId::new(s).unwrap()
}

/// `!r:x` open with the thread of `theirs` open in the side panel.
fn open_thread() -> Core {
    let mut c = open_room();
    let open = Command::OpenThread {
        room: rid("!r:x"),
        root: eid("$theirs:x"),
    };
    assert_eq!(c.dispatch(open.clone()), Some(open));
    c
}

fn thread_row(root: &str, activity_ms: u64) -> crate::ThreadRow {
    crate::ThreadRow {
        root: eid(root),
        sender: UserId::new("@b:x").unwrap(),
        sender_name: None,
        body: text("root"),
        replies: 1,
        latest: None,
        activity_ms,
    }
}

#[test]
fn a_thread_opens_in_the_side_panel_on_a_message_the_server_has() {
    let mut c = open_room();
    // A message still on its way starts no thread, and neither does another room.
    assert_eq!(
        c.dispatch(Command::OpenThread {
            room: rid("!r:x"),
            root: eid("$nothere:x"),
        }),
        None
    );
    assert_eq!(
        c.dispatch(Command::OpenThread {
            room: rid("!next:x"),
            root: eid("$theirs:x"),
        }),
        None
    );
    let c = {
        drop(c);
        open_thread()
    };
    assert_eq!(
        c.state.side_panel,
        Some(crate::SidePanel::Thread {
            root: eid("$theirs:x")
        })
    );
    let thread = c.state.thread.as_ref().unwrap();
    assert_eq!((thread.room.as_str(), thread.items.len()), ("!r:x", 0));
}

#[test]
fn a_thread_opens_from_the_thread_list_when_its_root_is_not_loaded() {
    let mut c = open_room();
    let open = Command::OpenThread {
        room: rid("!r:x"),
        root: eid("$old:x"),
    };
    assert_eq!(c.dispatch(open.clone()), None);
    c.dispatch(Command::OpenThreads { room: rid("!r:x") });
    c.apply(Event::ThreadsChanged {
        room: rid("!r:x"),
        threads: vec![thread_row("$old:x", 5)],
    });
    assert_eq!(c.dispatch(open.clone()), Some(open));
    assert_eq!(
        c.state.side_panel,
        Some(crate::SidePanel::Thread {
            root: eid("$old:x")
        })
    );
}

#[test]
fn the_thread_timeline_fills_only_the_open_thread() {
    let mut c = open_thread();
    let other = c.apply(Event::ThreadTimelineChanged {
        room: rid("!r:x"),
        root: eid("$mine:x"),
        diff: ListDiff::Reset(vec![item("x", false, true, text("no"))]),
    });
    assert!(other.is_empty());
    let ch = c.apply(Event::ThreadTimelineChanged {
        room: rid("!r:x"),
        root: eid("$theirs:x"),
        diff: ListDiff::Reset(vec![
            item("theirs", false, true, text("hello")),
            item("r1", false, true, text("in the thread")),
        ]),
    });
    assert!(matches!(ch.as_slice(), [Change::ThreadTimeline { .. }]));
    assert_eq!(c.state.thread.as_ref().unwrap().items.len(), 2);
    // The main timeline is untouched.
    assert_eq!(c.state.timeline.as_ref().unwrap().1.len(), 4);
}

#[test]
fn switching_rooms_closes_the_thread_and_the_thread_list() {
    let mut c = open_thread();
    c.apply(Event::ThreadsChanged {
        room: rid("!r:x"),
        threads: vec![thread_row("$theirs:x", 5)],
    });
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert_eq!(c.state.side_panel, None);
    assert!(c.state.thread.is_none());
    assert!(c.state.threads.is_none());
}

#[test]
fn the_thread_list_is_newest_activity_first_and_only_for_the_open_room() {
    let mut c = open_room();
    assert_eq!(
        c.dispatch(Command::OpenThreads { room: rid("!r:x") }),
        Some(Command::OpenThreads { room: rid("!r:x") })
    );
    assert_eq!(c.state.side_panel, Some(crate::SidePanel::Threads));
    assert!(
        c.apply(Event::ThreadsChanged {
            room: rid("!next:x"),
            threads: vec![thread_row("$a:x", 1)],
        })
        .is_empty()
    );
    let ch = c.apply(Event::ThreadsChanged {
        room: rid("!r:x"),
        threads: vec![
            thread_row("$old:x", 10),
            thread_row("$new:x", 30),
            thread_row("$mid:x", 20),
        ],
    });
    assert_eq!(ch, vec![Change::Threads]);
    let (_, rows) = c.state.threads.as_ref().unwrap();
    let order: Vec<&str> = rows.iter().map(|r| r.root.as_str()).collect();
    assert_eq!(order, ["$new:x", "$mid:x", "$old:x"]);
}

#[test]
fn the_thread_list_pages_until_the_end_and_retries_a_failed_page() {
    use crate::ThreadsPaging;
    let mut c = open_room();
    let more = Command::LoadMoreThreads { room: rid("!r:x") };
    // Nothing to page before the first page is in.
    assert_eq!(c.dispatch(more.clone()), None);
    c.dispatch(Command::OpenThreads { room: rid("!r:x") });
    c.apply(Event::ThreadsChanged {
        room: rid("!r:x"),
        threads: vec![thread_row("$a:x", 1)],
    });
    assert_eq!(c.state.threads_paging, ThreadsPaging::More);
    assert_eq!(c.dispatch(more.clone()), Some(more.clone()));
    assert_eq!(c.state.threads_paging, ThreadsPaging::Loading);
    // A second ask while the page loads goes nowhere.
    assert_eq!(c.dispatch(more.clone()), None);
    let ch = c.apply(Event::ThreadsPaging {
        room: rid("!r:x"),
        paging: ThreadsPaging::Failed,
    });
    assert_eq!(ch, vec![Change::ThreadsPaging]);
    // Try again.
    assert_eq!(c.dispatch(more.clone()), Some(more.clone()));
    c.apply(Event::ThreadsPaging {
        room: rid("!r:x"),
        paging: ThreadsPaging::End,
    });
    assert_eq!(c.dispatch(more.clone()), None);
    // Another room's paging is not this one's.
    assert!(
        c.apply(Event::ThreadsPaging {
            room: rid("!next:x"),
            paging: ThreadsPaging::More,
        })
        .is_empty()
    );
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert_eq!(c.state.threads_paging, ThreadsPaging::More);
}

#[test]
fn a_thread_reply_goes_only_into_the_open_thread() {
    let mut c = open_thread();
    let send = |root: &str, body: &str| Command::SendThreadReply {
        room: rid("!r:x"),
        root: eid(root),
        body: body.into(),
        mentions: Vec::new(),
        spoiler: false,
    };
    assert_eq!(c.dispatch(send("$mine:x", "hi")), None);
    // Before the first ThreadTimelineChanged the adapter has no timeline to send into, so
    // the send waits instead of getting lost.
    assert_eq!(c.dispatch(send("$theirs:x", "hi")), None);
    c.apply(Event::ThreadTimelineChanged {
        room: rid("!r:x"),
        root: eid("$theirs:x"),
        diff: ListDiff::Reset(vec![item("theirs", false, true, text("hello"))]),
    });
    assert_eq!(c.dispatch(send("$theirs:x", "  ")), None);
    assert_eq!(
        c.dispatch(send("$theirs:x", "hi")),
        Some(send("$theirs:x", "hi"))
    );
}

#[test]
fn a_thread_read_sends_one_threaded_receipt_for_its_newest_message() {
    let mut c = open_thread();
    let mark = Command::MarkThreadRead {
        room: rid("!r:x"),
        root: eid("$theirs:x"),
        up_to: None,
        private: false,
    };
    // Nothing loaded yet: nothing to read.
    assert_eq!(c.dispatch(mark.clone()), None);
    c.apply(Event::ThreadTimelineChanged {
        room: rid("!r:x"),
        root: eid("$theirs:x"),
        diff: ListDiff::Reset(vec![
            item("theirs", false, true, text("hello")),
            item("r1", false, true, text("reply")),
        ]),
    });
    assert_eq!(
        c.dispatch(mark.clone()),
        Some(Command::MarkThreadRead {
            room: rid("!r:x"),
            root: eid("$theirs:x"),
            up_to: Some(eid("$r1:x")),
            private: false,
        })
    );
    // A repeat for the same message is dropped, and the main read marker is untouched.
    assert_eq!(c.dispatch(mark), None);
    assert!(c.state.read_up_to.is_none());
}

#[test]
fn a_new_thread_reply_on_the_newest_root_lets_mark_read_through_again() {
    let mut c = open_room();
    assert!(c.dispatch(mark_read()).is_some());
    assert_eq!(c.dispatch(mark_read()), None, "nothing new to read");
    let items = c.state().timeline.as_ref().unwrap().1.clone();
    let index = items.iter().rposition(|i| i.event_id.is_some()).unwrap();
    let mut root = items[index].clone();
    root.thread = Some(Box::new(crate::ThreadSummary {
        replies: 1,
        latest: None,
    }));
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Set { index, value: root },
    });
    assert!(
        c.dispatch(mark_read()).is_some(),
        "the reply in the thread is read with the room"
    );
    assert_eq!(c.dispatch(mark_read()), None, "and only once");
}

#[test]
fn a_picture_of_a_person_or_a_room_is_asked_for_once() {
    let mut c = open_room();
    let face = "mxc://x/face";
    let load = |mxc: &str| Command::LoadAvatar { mxc: mxc.into() };
    assert!(c.dispatch(load(face)).is_some());
    assert_eq!(c.state().avatars.get(face), Some(&MediaState::Loading));
    // Asked for while it loads, or by a uri that is no picture: nothing goes out.
    assert!(c.dispatch(load(face)).is_none());
    assert!(c.dispatch(load("https://x/face.png")).is_none());
    let pixels = Thumbnail {
        rgba: vec![0; 4],
        width: 1,
        height: 1,
    };
    assert_eq!(
        c.apply(Event::AvatarLoaded {
            mxc: face.into(),
            result: Ok(pixels.clone()),
        }),
        vec![Change::Avatar(face.into())]
    );
    assert_eq!(
        c.state().avatars.get(face),
        Some(&MediaState::Ready(pixels))
    );
    assert!(c.dispatch(load(face)).is_none());
    // A picture that failed shows initials and is not asked for again.
    let broken = "mxc://x/broken";
    assert!(c.dispatch(load(broken)).is_some());
    c.apply(Event::AvatarLoaded {
        mxc: broken.into(),
        result: Err(Message::new("err.rate_limited")),
    });
    assert!(c.dispatch(load(broken)).is_none());
    // An answer nobody asked for is dropped.
    assert!(
        c.apply(Event::AvatarLoaded {
            mxc: "mxc://x/other".into(),
            result: Err(Message::new("err.rate_limited")),
        })
        .is_empty()
    );
}

#[test]
fn an_own_picture_keeps_its_pixels_when_its_echo_names_the_uploaded_file() {
    let mut c = open_room();
    // Our picture's local echo names the copy on this device, which loads at once.
    let local = MediaId::new("mxc://send-queue.localhost/cat");
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::PushBack(item("sent-pic", true, false, picture(local.as_str()))),
    });
    c.dispatch(Command::LoadMedia {
        room: rid("!r:x"),
        media: local.clone(),
    });
    let pixels = Thumbnail {
        rgba: vec![9, 9, 9, 255],
        width: 1,
        height: 1,
    };
    c.apply(Event::MediaLoaded {
        media: local,
        result: Ok(pixels.clone()),
    });
    // The upload is done: the same message names the file on the server.
    let uploaded = MediaId::new("mxc://x/uploaded-cat");
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Set {
            index: 4,
            value: item("sent-pic", true, true, picture(uploaded.as_str())),
        },
    });
    assert_eq!(
        c.state().media.get(&uploaded),
        Some(&MediaState::Ready(pixels)),
        "the picture shows on, with no fetch of the upload"
    );
    // Another message's new picture is not taken for it.
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Set {
            index: 3,
            value: item("pic", false, true, picture("mxc://x/dog")),
        },
    });
    assert!(!c.state().media.contains_key(&MediaId::new("mxc://x/dog")));
}

#[test]
fn older_messages_load_a_page_at_a_time_until_the_room_starts() {
    use crate::HistoryPaging;
    let mut c = open_room();
    let older = Command::LoadOlder { room: rid("!r:x") };
    assert_eq!(c.state().history, HistoryPaging::Idle);
    assert!(c.dispatch(older.clone()).is_some());
    assert_eq!(c.state().history, HistoryPaging::Loading);
    assert!(c.dispatch(older.clone()).is_none(), "a page is on its way");
    // Another room's answer changes nothing.
    assert!(
        c.apply(Event::HistoryPaging {
            room: rid("!next:x"),
            paging: HistoryPaging::Start,
        })
        .is_empty()
    );
    let page = c.apply(Event::HistoryPaging {
        room: rid("!r:x"),
        paging: HistoryPaging::Idle,
    });
    assert_eq!(page, [Change::HistoryPaging]);
    assert!(c.dispatch(older.clone()).is_some(), "the next page");
    c.apply(Event::HistoryPaging {
        room: rid("!r:x"),
        paging: HistoryPaging::Start,
    });
    assert!(
        c.dispatch(older).is_none(),
        "nothing is older than the room's first event"
    );
    // A room opened afresh pages in its own history.
    c.dispatch(Command::SelectRoom(rid("!next:x")));
    assert_eq!(c.state().history, HistoryPaging::Idle);
}

#[test]
fn a_failed_page_of_older_messages_waits_for_a_retry() {
    use crate::HistoryPaging;
    let mut c = open_room();
    let older = Command::LoadOlder { room: rid("!r:x") };
    c.dispatch(older.clone());
    let failed = HistoryPaging::Failed(Message::new("err.rate_limited"));
    c.apply(Event::HistoryPaging {
        room: rid("!r:x"),
        paging: failed.clone(),
    });
    // The SDK goes back to idle after the failure: the failure stays, so the timeline does
    // not ask again by itself.
    assert!(
        c.apply(Event::HistoryPaging {
            room: rid("!r:x"),
            paging: HistoryPaging::Idle,
        })
        .is_empty()
    );
    assert_eq!(c.state().history, failed);
    assert!(c.dispatch(older).is_some(), "the retry");
    assert_eq!(c.state().history, HistoryPaging::Loading);
}
