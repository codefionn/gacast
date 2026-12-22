//! Threads: the SDK's thread-focused timeline of one thread of the open room, sends into it,
//! threaded read receipts, and the room's thread list from `/threads`.
//!
//! The main timeline hides threaded replies (`hide_threaded_events`), so a reply in a thread
//! shows only here and as the root's summary.

use std::sync::Arc;

use futures_util::{FutureExt, StreamExt};
use gacast_core::{
    Event, EventId, Mention, Message, Quoted, RoomId, ThreadRow, ThreadsPaging, TimelineBody,
    UserId,
};
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
use matrix_sdk_ui::{
    Timeline,
    timeline::{
        RoomExt, TimelineDetails, TimelineFocus,
        thread_list_service::{
            ThreadListItem, ThreadListItemEvent, ThreadListPaginationState, ThreadListService,
        },
    },
};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::{
    error::{Error, Result},
    service::{Inner, install_thread, open_thread, spawn_boxed, thread_context},
    timeline,
};

/// The open thread of the open room: the handle sends go through and the task that feeds core.
pub(crate) struct ThreadTimeline {
    pub(crate) root: EventId,
    pub(crate) timeline: Arc<Timeline>,
    pub(crate) local: mpsc::UnboundedSender<timeline::Local>,
    pub(crate) task: JoinHandle<()>,
}

impl Drop for ThreadTimeline {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Builds the thread timeline of `root` in the open `room` and installs it as the open
/// thread. Its task feeds core only once it is installed: a build that another open
/// overtook is dropped without a word to core.
pub(crate) async fn open(inner: &Arc<Inner>, room: RoomId, root: EventId) -> Result<()> {
    let (client, tracker) = thread_context(inner, &room).await?;
    let room_id = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
    let sdk_room = client
        .get_room(&room_id)
        .ok_or_else(|| Error::other("err.unknown_room"))?;
    let root_event_id =
        matrix_sdk::ruma::OwnedEventId::try_from(root.as_str()).map_err(Error::external)?;
    let tl = Arc::new(
        Box::pin(
            sdk_room
                .timeline_builder()
                .with_focus(TimelineFocus::Thread {
                    thread_id: root_event_id,
                })
                .build(),
        )
        .await?,
    );
    let me = UserId::new(
        client
            .user_id()
            .ok_or_else(|| Error::other("err.not_signed_in"))?
            .to_string(),
    )
    .map_err(Error::external)?;
    let (local, local_rx) = mpsc::unbounded_channel();
    let (go, gate) = tokio::sync::oneshot::channel::<()>();
    let run = timeline::run(
        room.clone(),
        Some(root.clone()),
        sdk_room,
        me,
        tl.clone(),
        timeline::Sends {
            local: local_rx,
            seed: Vec::new(),
            // A refused send in a thread shows in the thread only while it is open.
            refused: timeline::Refused::default(),
        },
        inner.sink.clone(),
        tracker,
    );
    let task = spawn_boxed(async move {
        if gate.await.is_ok() {
            run.await;
        }
    });
    install_thread(
        inner,
        &room,
        ThreadTimeline {
            root,
            timeline: tl,
            local,
            task,
        },
        go,
    )
    .await;
    Ok(())
}

/// Sends `body` with its pills into the open thread `root`, as one spoiler with `spoiler`.
/// The thread-focused timeline adds
/// the `m.thread` relation with the in-reply-to fallback to its latest event. A send the
/// queue refuses shows as a failed own message in the thread.
pub(crate) async fn send(
    inner: &Inner,
    room: &RoomId,
    root: &EventId,
    body: &str,
    mentions: &[Mention],
    spoiler: bool,
) -> Result<()> {
    let (tl, local) = open_thread(inner, room, root).await?;
    let content = crate::mention::content(body, mentions, spoiler);
    if let Err(e) = tl.send(content.with_relation(None).into()).await {
        let _ = local.send(timeline::Local::Fail {
            body: body.to_owned(),
            error: Message::with_error("err.external", e),
        });
    }
    Ok(())
}

/// Sends the receipt for `up_to` in the open thread `root`. The SDK makes it a threaded
/// receipt because the timeline is focused on the thread.
pub(crate) async fn mark_read(
    inner: &Inner,
    room: &RoomId,
    root: &EventId,
    up_to: &EventId,
    private: bool,
) {
    let r = async {
        let (tl, _) = open_thread(inner, room, root).await?;
        let event =
            matrix_sdk::ruma::OwnedEventId::try_from(up_to.as_str()).map_err(Error::external)?;
        let kind = if private {
            ReceiptType::ReadPrivate
        } else {
            ReceiptType::Read
        };
        tl.send_single_receipt(kind, event)
            .await
            .map(drop)
            .map_err(Error::external)
    }
    .await;
    if let Err(e) = r {
        tracing::warn!("marking a thread of {room:?} read failed: {e}");
    }
}

/// Loads the thread list of `room` and sends it to core now and on every change, until the
/// task is aborted. Each message on `more` loads the next page, or retries one that failed.
pub(crate) async fn run_list(
    inner: Arc<Inner>,
    room: RoomId,
    mut more: mpsc::UnboundedReceiver<()>,
) {
    // Set when the list's updates end while the room is still open.
    let mut ended = false;
    let r = async {
        let client = crate::service::active_client(&inner).await?;
        let room_id = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
        let sdk_room = client
            .get_room(&room_id)
            .ok_or_else(|| Error::other("err.unknown_room"))?;
        let service = sdk_room.thread_list_service();
        let (initial, mut updates) = service.subscribe_to_items_updates();
        let mut items: eyeball_im::Vector<ThreadListItem> = initial;
        let send_rows = |items: &eyeball_im::Vector<ThreadListItem>| {
            inner.sink.send(Event::ThreadsChanged {
                room: room.clone(),
                threads: items.iter().filter_map(row_of).collect(),
            });
        };
        let page = async |service: &ThreadListService| {
            inner.sink.send(Event::ThreadsPaging {
                room: room.clone(),
                paging: ThreadsPaging::Loading,
            });
            let r = service.paginate().await;
            if let Err(e) = &r {
                tracing::debug!("thread list page: {e}");
            }
            paging_of(r.is_ok(), &service.pagination_state())
        };
        // The panel says the list is loading until the first page is in. A page that fails
        // still ends the loading, with the threads the store already had or none, and the
        // panel offers to try again.
        let paging = page(&service).await;
        apply_ready(&mut updates, &mut items);
        send_rows(&items);
        inner.sink.send(Event::ThreadsPaging {
            room: room.clone(),
            paging,
        });
        loop {
            tokio::select! {
                batch = updates.next() => {
                    let Some(batch) = batch else {
                        tracing::warn!("the thread list of {room:?} stopped updating");
                        ended = true;
                        break;
                    };
                    for diff in batch {
                        diff.apply(&mut items);
                    }
                    send_rows(&items);
                }
                asked = more.recv() => {
                    // The room closed: nobody shows the list any more.
                    if asked.is_none() {
                        break;
                    }
                    let paging = page(&service).await;
                    apply_ready(&mut updates, &mut items);
                    send_rows(&items);
                    inner.sink.send(Event::ThreadsPaging {
                        room: room.clone(),
                        paging,
                    });
                }
            }
        }
        Ok::<(), Error>(())
    }
    .await;
    if let Err(e) = &r {
        tracing::warn!("thread list of {room:?} failed: {e}");
    }
    if r.is_err() || ended {
        // The list stopped for good: a "Load more" would wait forever, so the panel offers
        // to try again instead.
        inner.sink.send(Event::ThreadsPaging {
            room,
            paging: ThreadsPaging::Failed,
        });
    }
}

/// Applies the updates that are already waiting, such as the items of a page that just
/// loaded. Core gets a page's rows before it hears how the page went, so the panel never
/// shows the new paging state over the old rows.
fn apply_ready<S, B>(updates: &mut S, items: &mut eyeball_im::Vector<ThreadListItem>)
where
    S: futures_util::Stream<Item = B> + Unpin,
    B: IntoIterator<Item = eyeball_im::VectorDiff<ThreadListItem>>,
{
    while let Some(Some(batch)) = updates.next().now_or_never() {
        for diff in batch {
            diff.apply(items);
        }
    }
}

/// What core hears after a page: whether it worked, and the service's state after it.
fn paging_of(ok: bool, state: &ThreadListPaginationState) -> ThreadsPaging {
    match state {
        _ if !ok => ThreadsPaging::Failed,
        ThreadListPaginationState::Loading => ThreadsPaging::Loading,
        ThreadListPaginationState::Idle { end_reached: true } => ThreadsPaging::End,
        ThreadListPaginationState::Idle { end_reached: false } => ThreadsPaging::More,
    }
}

/// One thread of the list. A root whose ids do not parse is left out.
fn row_of(item: &ThreadListItem) -> Option<ThreadRow> {
    let root = &item.root_event;
    let quoted = quoted_of(root)?;
    Some(ThreadRow {
        root: EventId::new(root.event_id.to_string()).ok()?,
        sender: quoted.sender,
        sender_name: quoted.sender_name,
        body: quoted.body,
        replies: item.num_replies,
        latest: item.latest_event.as_ref().and_then(quoted_of),
        activity_ms: u64::from(item.latest_event.as_ref().unwrap_or(root).timestamp.get()),
    })
}

/// A list event cut down like a quote.
fn quoted_of(ev: &ThreadListItemEvent) -> Option<Quoted> {
    let sender = UserId::new(ev.sender.to_string()).ok()?;
    let sender_name = match &ev.sender_profile {
        TimelineDetails::Ready(p) => p.display_name.clone(),
        _ => None,
    };
    let body = match &ev.content {
        Some(content) => timeline::excerpt_body(timeline::body_of(
            content,
            sender_name.as_deref().unwrap_or(sender.as_str()),
        )),
        None => TimelineBody::Other("timeline.kind.unsupported_message".into()),
    };
    Some(Quoted {
        sender,
        sender_name,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_maps_to_core_paging() {
        let idle = |end_reached| ThreadListPaginationState::Idle { end_reached };
        assert_eq!(paging_of(true, &idle(false)), ThreadsPaging::More);
        assert_eq!(paging_of(true, &idle(true)), ThreadsPaging::End);
        assert_eq!(paging_of(false, &idle(false)), ThreadsPaging::Failed);
        assert_eq!(
            paging_of(true, &ThreadListPaginationState::Loading),
            ThreadsPaging::Loading
        );
    }
}
