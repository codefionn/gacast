//! Polls: validation of a new poll, the create dialog, voting and ending.

use crate::{
    Account, AccountId, Change, Command, Core, Event, EventId, ItemOpKind, ListDiff, Membership,
    Message, MessageTrust, NewPoll, Poll, PollAnswer, PollDialogState, PollField, PollKind,
    Protection, RoomId, RoomSummary, SendState, TimelineBody, TimelineId, TimelineItem, UserId,
};

fn rid(s: &str) -> RoomId {
    RoomId::new(s).unwrap()
}

fn tid(s: &str) -> TimelineId {
    TimelineId::new(s)
}

fn poll(ended: bool) -> Poll {
    let answer = |id: &str, votes: u32, own: bool| PollAnswer {
        id: id.into(),
        text: id.to_uppercase(),
        votes,
        own,
        voters: Vec::new(),
    };
    Poll {
        question: "Lunch?".into(),
        kind: PollKind::Disclosed,
        answers: vec![answer("a", 2, true), answer("b", 1, false)],
        total_votes: 3,
        ended,
    }
}

fn item(id: &str, own: bool, remote: bool, body: TimelineBody) -> TimelineItem {
    TimelineItem {
        id: tid(id),
        send_state: SendState::Sent,
        own,
        trust: MessageTrust::Encrypted,
        event_id: remote.then(|| EventId::new(format!("${id}:x")).unwrap()),
        sender: UserId::new("@b:x").unwrap(),
        sender_name: None,
        can_edit: false,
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

fn summary(id: &str, can_redact: bool) -> RoomSummary {
    RoomSummary {
        id: rid(id),
        name: "r".into(),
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
        can_redact,
        is_call: false,
        preview: None,
        avatar: None,
    }
}

/// `!r:x` open with the user's poll `mine`, someone else's poll `theirs`, an ended poll
/// `done`, a poll still on its way `local` and a text `text`.
fn open_room(can_redact: bool) -> Core {
    let mut c = Core::new();
    c.apply(Event::SignedIn(Account {
        id: AccountId::new("@a:x").unwrap(),
        homeserver: "http://h".into(),
        display_name: None,
        protection: Protection::Passphrase,
        sign_in: crate::SignIn::Password,
    }));
    c.apply(Event::RoomsChanged(ListDiff::Reset(vec![
        summary("!r:x", can_redact),
        summary("!o:x", false),
    ])));
    c.dispatch(Command::SelectRoom(rid("!r:x")));
    let p = |ended| TimelineBody::Poll(Box::new(poll(ended)));
    c.apply(Event::TimelineChanged {
        room: rid("!r:x"),
        diff: ListDiff::Reset(vec![
            item("mine", true, true, p(false)),
            item("theirs", false, true, p(false)),
            item("done", true, true, p(true)),
            item("local", true, false, p(false)),
            item("text", false, true, TimelineBody::Text("hi".into())),
        ]),
    });
    c
}

fn new_poll(question: &str, answers: &[&str]) -> NewPoll {
    NewPoll {
        question: question.into(),
        answers: answers.iter().map(|a| (*a).to_owned()).collect(),
        kind: PollKind::Undisclosed,
    }
}

#[test]
fn a_poll_needs_a_question_and_two_to_twenty_answers_with_words() {
    let field = |p: NewPoll| p.problem().map(|p| p.field);
    assert_eq!(field(new_poll(" ", &["a", "b"])), Some(PollField::Question));
    assert_eq!(field(new_poll("q", &["a"])), Some(PollField::Answers));
    let many: Vec<String> = (0..21).map(|n| n.to_string()).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    assert_eq!(field(new_poll("q", &many)), Some(PollField::Answers));
    assert_eq!(field(new_poll("q", &many[..20])), None);
    assert_eq!(
        field(new_poll("q", &["a", " ", "c"])),
        Some(PollField::Answer(1))
    );
    assert_eq!(field(new_poll("q", &["a", "b"])), None);
    assert_eq!(NewPoll::empty().answers.len(), 2);
}

#[test]
fn create_keeps_a_problem_in_the_dialog_and_sends_a_good_poll_trimmed() {
    let mut c = open_room(false);
    let create = |poll| Command::CreatePoll {
        room: rid("!r:x"),
        poll,
    };
    assert!(
        c.dispatch(create(new_poll("q", &["a", "b"]))).is_none(),
        "no dialog"
    );
    c.dispatch(Command::OpenPollDialog { room: rid("!r:x") });
    assert!(c.dispatch(create(new_poll("", &["a", "b"]))).is_none());
    let d = c.state().poll_dialog.clone().unwrap();
    assert!(matches!(
        d.state,
        PollDialogState::Editing { problem: Some(ref p) } if p.field == PollField::Question
    ));
    let sent = c.dispatch(create(new_poll(" q ", &[" a", "b "])));
    assert_eq!(sent, Some(create(new_poll("q", &["a", "b"]))));
    assert_eq!(
        c.state().poll_dialog.as_ref().unwrap().state,
        PollDialogState::Sending
    );
    assert!(
        c.dispatch(create(new_poll("q", &["a", "b"]))).is_none(),
        "one at a time"
    );

    let failed = c.apply(Event::PollCreated {
        room: rid("!r:x"),
        error: Some(Message::new("err.external")),
    });
    assert!(failed.contains(&Change::PollDialog));
    assert!(matches!(
        c.state().poll_dialog.as_ref().unwrap().state,
        PollDialogState::Failed(_)
    ));
    c.dispatch(create(new_poll("q", &["a", "b"])));
    c.apply(Event::PollCreated {
        room: rid("!r:x"),
        error: None,
    });
    assert!(c.state().poll_dialog.is_none(), "sent closes it");
}

#[test]
fn a_vote_goes_out_for_a_new_answer_of_an_open_poll() {
    let mut c = open_room(false);
    let vote = |item: &str, answer: &str| Command::VotePoll {
        room: rid("!r:x"),
        item: tid(item),
        answer: answer.into(),
    };
    assert!(
        open_room(false).dispatch(vote("theirs", "a")).is_none(),
        "already voted a"
    );
    assert!(
        open_room(false).dispatch(vote("theirs", "zz")).is_none(),
        "unknown answer"
    );
    assert!(
        open_room(false).dispatch(vote("done", "b")).is_none(),
        "ended"
    );
    assert!(
        open_room(false).dispatch(vote("local", "b")).is_none(),
        "not on the server"
    );
    assert!(
        open_room(false).dispatch(vote("text", "b")).is_none(),
        "no poll"
    );
    assert!(c.dispatch(vote("theirs", "b")).is_some(), "a changed vote");
    assert_eq!(c.state().item_ops[&tid("theirs")].kind, ItemOpKind::Vote);
    c.apply(Event::ItemOpFinished {
        room: rid("!r:x"),
        item: tid("theirs"),
        kind: ItemOpKind::Vote,
        error: Some(Message::new("err.external")),
    });
    assert!(c.state().item_ops[&tid("theirs")].error.is_some());
}

#[test]
fn only_the_creator_or_a_redactor_ends_an_open_poll() {
    let end = |item: &str| Command::EndPoll {
        room: rid("!r:x"),
        item: tid(item),
    };
    let mut c = open_room(false);
    assert!(
        open_room(false).dispatch(end("theirs")).is_none(),
        "not the creator"
    );
    assert!(
        open_room(false).dispatch(end("done")).is_none(),
        "already ended"
    );
    assert!(
        open_room(false).dispatch(end("local")).is_none(),
        "not on the server"
    );
    assert!(c.dispatch(end("mine")).is_some());
    assert_eq!(c.state().item_ops[&tid("mine")].kind, ItemOpKind::EndPoll);

    let mut c = open_room(true);
    assert!(c.dispatch(end("theirs")).is_some(), "redact power");
}

#[test]
fn an_ended_poll_marks_its_winner_and_counts_show() {
    let p = poll(true);
    assert_eq!(p.winners(), vec!["a"]);
    assert_eq!(p.percent(&p.answers[0]), 66);
    assert!(p.shows_counts());
    let open = Poll {
        kind: PollKind::Undisclosed,
        ..poll(false)
    };
    assert!(open.winners().is_empty());
    assert!(!open.shows_counts());
    assert_eq!(open.own_vote(), Some("a"));
}

#[test]
fn another_room_closes_the_dialog() {
    let mut c = open_room(false);
    c.dispatch(Command::OpenPollDialog { room: rid("!r:x") });
    assert!(c.state().poll_dialog.is_some());
    c.dispatch(Command::SelectRoom(rid("!o:x")));
    assert!(c.state().poll_dialog.is_none());
}

#[test]
fn a_poll_in_the_open_thread_takes_votes_and_an_end() {
    let mut c = open_room(false);
    let root = EventId::new("$text:x").unwrap();
    c.dispatch(Command::OpenThread {
        room: rid("!r:x"),
        root: root.clone(),
    });
    let p = TimelineBody::Poll(Box::new(poll(false)));
    c.apply(Event::ThreadTimelineChanged {
        room: rid("!r:x"),
        root,
        diff: ListDiff::Reset(vec![
            item("t-root", false, true, TimelineBody::Text("hi".into())),
            item("t-poll", true, true, p),
        ]),
    });
    let vote = Command::VotePoll {
        room: rid("!r:x"),
        item: tid("t-poll"),
        answer: "b".into(),
    };
    assert_eq!(c.dispatch(vote.clone()), Some(vote));
    assert_eq!(c.state().item_ops[&tid("t-poll")].kind, ItemOpKind::Vote);
    let end = Command::EndPoll {
        room: rid("!r:x"),
        item: tid("t-poll"),
    };
    assert_eq!(c.dispatch(end.clone()), Some(end));
    assert!(
        c.dispatch(Command::VotePoll {
            room: rid("!o:x"),
            item: tid("t-poll"),
            answer: "b".into(),
        })
        .is_none(),
        "another room's poll"
    );
}
