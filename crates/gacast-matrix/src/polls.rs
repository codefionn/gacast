//! Polls (MSC3381) as the SDK supports them: reading a poll's state into core, and sending
//! a new poll, a vote and an end.
//!
//! The SDK sends new polls as the unstable `org.matrix.msc3381.poll.*` events and aggregates
//! unstable responses and ends, so gacast sends the unstable events too. Every client that
//! has polls today reads them.
//!
//! The SDK takes the first end it sees, from anyone (matrix-sdk-ui 0.19 applies a poll end
//! without looking at its sender), and drops the votes after it. MSC3381 lets only the
//! poll's creator or a user who may redact other people's events end a poll. So a poll the
//! SDK holds as ended shows as open until [`check_ends`] read the poll's references from the
//! event cache and found an end from such a sender. The votes are then counted again up to
//! that end, so an end from someone else cuts nobody's vote. Redact power is read as the room
//! has it now, not as it was when the end was sent.

use std::collections::{BTreeMap, HashMap};

use gacast_core::{
    Event, ItemOpKind, NewPoll, Poll, PollAnswer, PollKind, RoomId, TimelineBody, TimelineId,
    UserId,
};
use matrix_sdk::ruma::{
    MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedUserId, UInt,
    events::{
        AnyMessageLikeEventContent, AnySyncMessageLikeEvent, AnySyncTimelineEvent,
        SyncMessageLikeEvent,
        poll::{
            PollResponseData, compile_unstable_poll_results,
            start::PollKind as SdkKind,
            unstable_end::UnstablePollEndEventContent,
            unstable_response::UnstablePollResponseEventContent,
            unstable_start::{
                NewUnstablePollStartEventContent, UnstablePollAnswer, UnstablePollAnswers,
                UnstablePollStartContentBlock, UnstablePollStartEventContent,
            },
        },
        relation::RelationType,
    },
    serde::Raw,
};
use matrix_sdk_ui::timeline::{EventTimelineItem, PollState, TimelineItemKind};

use crate::error::{Error, Result};
use crate::service::{Inner, open_timeline};

/// The poll as core shows it. The votes per answer of an undisclosed poll stay out until it
/// ends; who voted stays, so [`mark_own_vote`] can mark the user's vote.
pub(crate) fn poll_body(state: &PollState) -> TimelineBody {
    let results = state.results();
    let kind = match results.kind {
        SdkKind::Undisclosed => PollKind::Undisclosed,
        _ => PollKind::Disclosed,
    };
    let ended = results.end_time.is_some();
    let counts = ended || kind == PollKind::Disclosed;
    let mut everyone = std::collections::BTreeSet::new();
    let answers = results
        .answers
        .iter()
        .map(|a| {
            let voters: Vec<UserId> = results
                .votes
                .get(&a.id)
                .into_iter()
                .flatten()
                .filter_map(|u| UserId::new(u.clone()).ok())
                .collect();
            everyone.extend(voters.iter().cloned());
            PollAnswer {
                id: a.id.clone(),
                text: a.text.clone(),
                votes: if counts {
                    u32::try_from(voters.len()).unwrap_or(u32::MAX)
                } else {
                    0
                },
                own: false,
                voters,
            }
        })
        .collect();
    TimelineBody::Poll(Box::new(Poll {
        question: results.question,
        kind,
        answers,
        total_votes: u32::try_from(everyone.len()).unwrap_or(u32::MAX),
        ended,
    }))
}

/// Marks the answer `me` voted for, then forgets who voted where the counts do not show.
pub(crate) fn mark_own_vote(body: &mut TimelineBody, me: Option<&UserId>) {
    let TimelineBody::Poll(poll) = body else {
        return;
    };
    let shows = poll.shows_counts();
    for answer in &mut poll.answers {
        answer.own = me.is_some_and(|me| answer.voters.contains(me));
        if !shows {
            answer.voters.clear();
        }
    }
}

/// A poll the SDK holds as ended, to check who ended it.
#[derive(Debug, Clone)]
pub(crate) struct EndedPoll {
    /// The SDK's unique id of the poll's item.
    pub unique: String,
    pub start: OwnedEventId,
    pub creator: OwnedUserId,
    /// The poll as it stands after edits, to count the votes again.
    pub block: UnstablePollStartContentBlock,
}

/// The poll of `ev`, when the SDK holds it as ended. `None` for an open poll, or one the
/// server does not have yet.
pub(crate) fn ended_poll(
    unique: String,
    ev: &EventTimelineItem,
    state: &PollState,
) -> Option<EndedPoll> {
    let results = state.results();
    results.end_time?;
    let answers: Vec<UnstablePollAnswer> = results
        .answers
        .iter()
        .map(|a| UnstablePollAnswer::new(a.id.clone(), a.text.clone()))
        .collect();
    let mut block = UnstablePollStartContentBlock::new(results.question, answers.try_into().ok()?);
    block.kind = results.kind;
    block.max_selections = UInt::new(results.max_selections)?;
    Some(EndedPoll {
        unique,
        start: ev.event_id()?.to_owned(),
        creator: ev.sender().to_owned(),
        block,
    })
}

/// A response to a poll or an end of it, as the event cache holds it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Related {
    Response {
        sender: OwnedUserId,
        ts: MilliSecondsSinceUnixEpoch,
        answers: Vec<String>,
    },
    End {
        sender: OwnedUserId,
        ts: MilliSecondsSinceUnixEpoch,
    },
}

/// The response or end of the poll `start` that `raw` is. `None` for anything else, and for
/// an event that could not be decrypted: the SDK cannot count that either.
pub(crate) fn related_of(raw: &Raw<AnySyncTimelineEvent>, start: &OwnedEventId) -> Option<Related> {
    let AnySyncTimelineEvent::MessageLike(ev) = raw.deserialize().ok()? else {
        return None;
    };
    match ev {
        AnySyncMessageLikeEvent::UnstablePollResponse(SyncMessageLikeEvent::Original(r))
            if r.content.relates_to.event_id == *start =>
        {
            Some(Related::Response {
                sender: r.sender,
                ts: r.origin_server_ts,
                answers: r.content.poll_response.answers,
            })
        }
        AnySyncMessageLikeEvent::UnstablePollEnd(SyncMessageLikeEvent::Original(e))
            if e.content.relates_to.event_id == *start =>
        {
            Some(Related::End {
                sender: e.sender,
                ts: e.origin_server_ts,
            })
        }
        _ => None,
    }
}

/// What the responses and ends of a poll add up to, as gacast trusts them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tally {
    /// The creator, or a user who may redact, ended the poll.
    pub ended: bool,
    /// Who voted for each answer, by answer id, up to that end.
    pub votes: BTreeMap<String, Vec<UserId>>,
}

/// Counts the votes of `poll` up to its first end from the creator or a sender that
/// `may_redact` lets redact. Ends from anyone else count for nothing.
pub(crate) fn tally(
    poll: &EndedPoll,
    related: &[Related],
    may_redact: impl Fn(&matrix_sdk::ruma::UserId) -> bool,
) -> Tally {
    let end = related
        .iter()
        .filter_map(|r| match r {
            Related::End { sender, ts } if *sender == poll.creator || may_redact(sender) => {
                Some(*ts)
            }
            _ => None,
        })
        .min();
    let responses = related.iter().filter_map(|r| match r {
        Related::Response {
            sender,
            ts,
            answers,
        } => Some(PollResponseData {
            sender,
            origin_server_ts: *ts,
            selections: answers,
        }),
        Related::End { .. } => None,
    });
    let votes = compile_unstable_poll_results(&poll.block, responses, end)
        .into_iter()
        .map(|(id, users)| {
            let users = users
                .into_iter()
                .filter_map(|u| UserId::new(u.to_string()).ok())
                .collect();
            (id.to_owned(), users)
        })
        .collect();
    Tally {
        ended: end.is_some(),
        votes,
    }
}

/// Reads the responses and ends of each of `polls` from the event cache of `room` and counts
/// them as [`tally`] does, by unique item id. A poll the cache cannot answer for is left
/// out, so it shows as open.
pub(crate) async fn check_ends(
    room: &matrix_sdk::Room,
    polls: Vec<EndedPoll>,
) -> HashMap<String, Tally> {
    let mut out = HashMap::new();
    let Ok((cache, _drop)) = crate::room_event_cache(room).await else {
        return out;
    };
    let levels = room.power_levels().await.ok();
    let may_redact = |u: &matrix_sdk::ruma::UserId| {
        levels
            .as_ref()
            .is_some_and(|l| l.user_can_redact_event_of_other(u))
    };
    for poll in polls {
        let events = match cache
            .find_event_relations(&poll.start, Some(vec![RelationType::Reference]))
            .await
        {
            Ok(events) => events,
            Err(e) => {
                tracing::debug!("poll relations: {e}");
                continue;
            }
        };
        let related: Vec<Related> = events
            .iter()
            .filter_map(|e| related_of(e.raw(), &poll.start))
            .collect();
        out.insert(poll.unique.clone(), tally(&poll, &related, may_redact));
    }
    out
}

/// Puts what gacast trusts about a poll's end into `body`. A poll the SDK holds as ended
/// stays open until `tally` names an end from someone allowed to end it, and its votes are
/// the tally's. An open poll stays as the SDK has it. Runs before [`mark_own_vote`].
pub(crate) fn apply_tally(body: &mut TimelineBody, tally: Option<&Tally>) {
    let TimelineBody::Poll(poll) = body else {
        return;
    };
    if !poll.ended {
        return;
    }
    match tally {
        None => poll.ended = false,
        Some(t) => {
            poll.ended = t.ended;
            for answer in &mut poll.answers {
                answer.voters = t.votes.get(&answer.id).cloned().unwrap_or_default();
            }
        }
    }
    let shows = poll.shows_counts();
    let mut everyone = std::collections::BTreeSet::new();
    for answer in &mut poll.answers {
        everyone.extend(answer.voters.iter().cloned());
        answer.votes = if shows {
            u32::try_from(answer.voters.len()).unwrap_or(u32::MAX)
        } else {
            0
        };
    }
    poll.total_votes = u32::try_from(everyone.len()).unwrap_or(u32::MAX);
}

/// The unstable poll start event for `poll`, with a plain-text fallback that lists the
/// answers.
pub(crate) fn start_content(poll: &NewPoll) -> Result<AnyMessageLikeEventContent> {
    let answers: Vec<UnstablePollAnswer> = poll
        .answers
        .iter()
        .enumerate()
        .map(|(n, text)| UnstablePollAnswer::new(format!("a{n}"), text.clone()))
        .collect();
    let answers = UnstablePollAnswers::try_from(answers).map_err(Error::external)?;
    let mut block = UnstablePollStartContentBlock::new(poll.question.clone(), answers);
    block.kind = match poll.kind {
        PollKind::Disclosed => SdkKind::Disclosed,
        PollKind::Undisclosed => SdkKind::Undisclosed,
    };
    let mut fallback = poll.question.clone();
    for (n, answer) in poll.answers.iter().enumerate() {
        fallback.push_str(&format!("\n{}. {answer}", n + 1));
    }
    Ok(AnyMessageLikeEventContent::UnstablePollStart(
        UnstablePollStartEventContent::New(NewUnstablePollStartEventContent::plain_text(
            fallback, block,
        )),
    ))
}

/// Sends a new poll to the open room `room`. The answer is [`Event::PollCreated`]; the poll
/// shows through the timeline.
pub(crate) async fn create(inner: &Inner, room: RoomId, poll: NewPoll) {
    let r = async {
        let (tl, _) = open_timeline(inner, &room).await?;
        tl.send(start_content(&poll)?)
            .await
            .map(|_| ())
            .map_err(Error::external)
    }
    .await;
    let error = r.err().map(|e| {
        tracing::info!("sending a poll failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::PollCreated { room, error });
}

/// The event id of the poll start `item` of the open timeline, and the poll's end text.
async fn poll_start(
    tl: &matrix_sdk_ui::Timeline,
    item: &TimelineId,
) -> Result<(OwnedEventId, Option<String>)> {
    tl.items()
        .await
        .iter()
        .find(|i| i.unique_id().0 == crate::timeline::sdk_unique(item))
        .and_then(|i| match i.kind() {
            TimelineItemKind::Event(ev) => {
                let poll = ev.content().as_poll()?;
                Some((ev.event_id()?.to_owned(), poll.fallback_text()))
            }
            _ => None,
        })
        .ok_or_else(|| Error::other("err.unknown_message"))
}

/// The timeline that holds the poll `item` of the open `room` and the poll's start event:
/// the room's own timeline, else its open thread's. A thread's items have ids of their own,
/// also for its root. The response or end goes out through that timeline; its reference to
/// the start keeps it out of the thread's replies.
async fn poll_timeline(
    inner: &Inner,
    room: &RoomId,
    item: &TimelineId,
) -> Result<(std::sync::Arc<matrix_sdk_ui::Timeline>, OwnedEventId)> {
    let tl = crate::service::item_timeline(inner, room, item).await?;
    let (start, _) = poll_start(&tl, item).await?;
    Ok((tl, start))
}

/// Votes for `answer` on the poll `item` of the room or its open thread, replacing the
/// user's earlier vote.
pub(crate) async fn vote(inner: &Inner, room: RoomId, item: TimelineId, answer: String) {
    let r = async {
        let (tl, start) = poll_timeline(inner, &room, &item).await?;
        let content = UnstablePollResponseEventContent::new(vec![answer], start);
        tl.send(AnyMessageLikeEventContent::UnstablePollResponse(content))
            .await
            .map(|_| ())
            .map_err(Error::external)
    }
    .await;
    finish(inner, room, item, ItemOpKind::Vote, r);
}

/// Ends the poll `item`. Core lets only its creator or a user with redact power ask.
pub(crate) async fn end(inner: &Inner, room: RoomId, item: TimelineId) {
    let r = async {
        let (tl, start) = poll_timeline(inner, &room, &item).await?;
        let content = UnstablePollEndEventContent::new("The poll has ended.", start);
        tl.send(AnyMessageLikeEventContent::UnstablePollEnd(content))
            .await
            .map(|_| ())
            .map_err(Error::external)
    }
    .await;
    finish(inner, room, item, ItemOpKind::EndPoll, r);
}

fn finish(inner: &Inner, room: RoomId, item: TimelineId, kind: ItemOpKind, r: Result<()>) {
    let error = r.err().map(|e| {
        tracing::info!("{kind:?} failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::ItemOpFinished {
        room,
        item,
        kind,
        error,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_poll_goes_out_as_an_unstable_start_with_its_kind() {
        let poll = NewPoll {
            question: "Lunch?".into(),
            answers: vec!["Pizza".into(), "Soup".into()],
            kind: PollKind::Undisclosed,
        };
        let AnyMessageLikeEventContent::UnstablePollStart(UnstablePollStartEventContent::New(c)) =
            start_content(&poll).unwrap()
        else {
            panic!("not a poll start");
        };
        assert_eq!(c.poll_start.question.text, "Lunch?");
        assert_eq!(c.poll_start.answers.len(), 2);
        assert_eq!(c.poll_start.kind, SdkKind::Undisclosed);
        assert_eq!(c.text.as_deref(), Some("Lunch?\n1. Pizza\n2. Soup"));
    }

    fn ended(creator: &str) -> EndedPoll {
        let answers = vec![
            UnstablePollAnswer::new("a", "Pizza"),
            UnstablePollAnswer::new("b", "Soup"),
        ];
        EndedPoll {
            unique: "item".into(),
            start: OwnedEventId::try_from("$start:x").unwrap(),
            creator: OwnedUserId::try_from(creator).unwrap(),
            block: UnstablePollStartContentBlock::new("Lunch?", answers.try_into().unwrap()),
        }
    }

    fn user(id: &str) -> OwnedUserId {
        OwnedUserId::try_from(id).unwrap()
    }

    fn at(ms: u32) -> MilliSecondsSinceUnixEpoch {
        MilliSecondsSinceUnixEpoch(ms.into())
    }

    fn vote(sender: &str, ms: u32, answer: &str) -> Related {
        Related::Response {
            sender: user(sender),
            ts: at(ms),
            answers: vec![answer.into()],
        }
    }

    fn end(sender: &str, ms: u32) -> Related {
        Related::End {
            sender: user(sender),
            ts: at(ms),
        }
    }

    fn voters(t: &Tally, answer: &str) -> Vec<String> {
        t.votes[answer]
            .iter()
            .map(|u| u.as_str().to_owned())
            .collect()
    }

    #[test]
    fn an_end_from_a_member_without_power_ends_nothing_and_cuts_no_vote() {
        let poll = ended("@alice:x");
        let related = [
            vote("@bob:x", 10, "a"),
            end("@mallory:x", 20),
            vote("@carol:x", 30, "b"),
        ];
        let t = tally(&poll, &related, |_| false);
        assert!(!t.ended);
        assert_eq!(voters(&t, "a"), ["@bob:x"]);
        assert_eq!(
            voters(&t, "b"),
            ["@carol:x"],
            "a vote after the false end counts"
        );
    }

    #[test]
    fn the_first_end_from_the_creator_or_a_redactor_ends_the_poll() {
        let poll = ended("@alice:x");
        let related = [
            vote("@bob:x", 10, "a"),
            end("@mallory:x", 15),
            vote("@carol:x", 20, "b"),
            end("@alice:x", 40),
            vote("@dave:x", 50, "b"),
        ];
        let t = tally(&poll, &related, |_| false);
        assert!(t.ended, "the creator ended it");
        assert_eq!(voters(&t, "b"), ["@carol:x"], "dave voted after the end");

        let related = [
            vote("@bob:x", 10, "a"),
            end("@mod:x", 25),
            vote("@carol:x", 30, "b"),
            end("@alice:x", 40),
        ];
        let t = tally(&poll, &related, |u| u.as_str() == "@mod:x");
        assert!(t.ended, "a redactor ended it");
        assert!(
            voters(&t, "b").is_empty(),
            "counted up to the moderator's end"
        );
    }

    #[test]
    fn an_sdk_end_shows_only_with_a_trusted_tally() {
        let body = || {
            TimelineBody::Poll(Box::new(Poll {
                question: "q".into(),
                kind: PollKind::Undisclosed,
                answers: vec![PollAnswer {
                    id: "a".into(),
                    text: "A".into(),
                    votes: 1,
                    own: false,
                    voters: vec![UserId::new("@bob:x").unwrap()],
                }],
                total_votes: 1,
                ended: true,
            }))
        };
        let poll = |b: TimelineBody| match b {
            TimelineBody::Poll(p) => *p,
            _ => unreachable!(),
        };
        let mut b = body();
        apply_tally(&mut b, None);
        let p = poll(b);
        assert!(!p.ended, "nobody trusted ended it yet");
        assert_eq!(
            p.answers[0].votes, 0,
            "an open undisclosed poll hides its counts"
        );

        let mut b = body();
        let two = vec![
            UserId::new("@bob:x").unwrap(),
            UserId::new("@carol:x").unwrap(),
        ];
        apply_tally(
            &mut b,
            Some(&Tally {
                ended: true,
                votes: BTreeMap::from([("a".to_owned(), two)]),
            }),
        );
        let p = poll(b);
        assert!(p.ended);
        assert_eq!((p.answers[0].votes, p.total_votes), (2, 2));
    }

    #[test]
    fn a_poll_reference_is_read_from_the_raw_event() {
        let start = OwnedEventId::try_from("$start:x").unwrap();
        let raw = |json: serde_json::Value| Raw::new(&json).unwrap().cast_unchecked();
        let end_json = serde_json::json!({
            "type": "org.matrix.msc3381.poll.end",
            "event_id": "$end:x",
            "sender": "@mallory:x",
            "origin_server_ts": 20,
            "content": {
                "org.matrix.msc1767.text": "ended",
                "org.matrix.msc3381.poll.end": {},
                "m.relates_to": { "rel_type": "m.reference", "event_id": "$start:x" }
            }
        });
        assert_eq!(
            related_of(&raw(end_json), &start),
            Some(end("@mallory:x", 20))
        );
        let vote_json = serde_json::json!({
            "type": "org.matrix.msc3381.poll.response",
            "event_id": "$vote:x",
            "sender": "@bob:x",
            "origin_server_ts": 10,
            "content": {
                "org.matrix.msc3381.poll.response": { "answers": ["a"] },
                "m.relates_to": { "rel_type": "m.reference", "event_id": "$other:x" }
            }
        });
        assert_eq!(
            related_of(&raw(vote_json), &start),
            None,
            "another poll's vote"
        );
    }

    #[test]
    fn the_own_vote_is_marked_and_hidden_voters_are_forgotten() {
        let me = UserId::new("@me:x").unwrap();
        let answer = |id: &str, voters: Vec<UserId>| PollAnswer {
            id: id.into(),
            text: id.into(),
            votes: 0,
            own: false,
            voters,
        };
        let mut body = TimelineBody::Poll(Box::new(Poll {
            question: "q".into(),
            kind: PollKind::Undisclosed,
            answers: vec![
                answer("a", vec![UserId::new("@o:x").unwrap()]),
                answer("b", vec![me.clone()]),
            ],
            total_votes: 2,
            ended: false,
        }));
        mark_own_vote(&mut body, Some(&me));
        let TimelineBody::Poll(p) = body else {
            unreachable!()
        };
        assert_eq!(p.own_vote(), Some("b"));
        assert!(p.answers.iter().all(|a| a.voters.is_empty()));
    }
}
