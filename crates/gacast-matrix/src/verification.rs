//! The one open verification flow: requests in, SAS and QR streams out.
//!
//! A [`Flows`] belongs to one active account. It tracks at most one flow that
//! is not finished. A second incoming request while one is open is declined
//! with the cancel code `m.user` (`VerificationRequest::cancel`) and logged.
//! All crypto is the SDK's: this module only maps its states to core's
//! [`Verification`] and forwards the user's answers.
//!
//! QR: when a request is ready, the flow makes our code (`generate_qr_code`) and reports it as
//! `QrShown` with the bytes to encode. A code the camera read arrives as bytes through
//! [`Flows::scan_qr`], which only decodes them and hands them to the SDK. When the other side
//! scans ours the flow reports `QrScannedByOther`, and the user's answer goes to
//! [`Flows::confirm_qr_scanned`] or [`Flows::deny_qr_scanned`].
//!
//! Emoji: either side may start it once the request is ready, whoever sent the request. A SAS
//! the other side started is accepted at once, since the user already chose to verify.

use std::{pin::Pin, sync::Arc};

use futures_util::{Stream, StreamExt};
use gacast_core::{Event, Message, UserId, Verification, VerificationPhase};
use matrix_sdk::{
    Client,
    encryption::verification::{
        QrVerification, QrVerificationData, QrVerificationState, SasState, SasVerification,
        VerificationRequest,
    },
    encryption::verification::{Verification as SdkVerification, VerificationRequestState},
    ruma::events::{
        key::verification::{VerificationMethod, request::ToDeviceKeyVerificationRequestEvent},
        room::message::{MessageType, OriginalSyncRoomMessageEvent},
    },
};
use tokio::{sync::Notify, task::JoinHandle};

use crate::{
    error::{Error, Result},
    service::EventSink,
};

/// Emoji (SAS), and QR codes both ways: we show ours, we scan theirs, and we answer a scan.
pub(crate) fn methods() -> Vec<VerificationMethod> {
    vec![
        VerificationMethod::SasV1,
        VerificationMethod::QrCodeShowV1,
        VerificationMethod::QrCodeScanV1,
        VerificationMethod::ReciprocateV1,
    ]
}

/// What the user reads when a scanned code does not belong to the open request. The same words
/// for a code that is no verification code at all, for one meant for another request and for
/// one the other side cannot answer.
pub(crate) const NOT_FOR_THIS_REQUEST: &str = "err.not_verification_code";

/// Why a verification ended, as a message. The SDK words the reason in English, so gacast
/// names the cancel codes itself and keeps the SDK's text only for a code it does not know.
fn cancel_message(info: &matrix_sdk::encryption::verification::CancelInfo) -> Message {
    use matrix_sdk::ruma::events::key::verification::cancel::CancelCode;
    match info.cancel_code() {
        CancelCode::User => Message::new("verify.cancel.user"),
        CancelCode::Timeout => Message::new("verify.cancel.timeout"),
        CancelCode::MismatchedSas => Message::new("verify.cancel.mismatched_sas"),
        CancelCode::Accepted => Message::new("verify.cancel.accepted"),
        CancelCode::KeyMismatch | CancelCode::UserMismatch | CancelCode::MismatchedCommitment => {
            Message::new("verify.cancel.mismatch")
        }
        CancelCode::UnknownMethod => Message::new("verify.cancel.unknown_method"),
        CancelCode::InvalidMessage
        | CancelCode::UnexpectedMessage
        | CancelCode::UnknownTransaction => Message::new("verify.cancel.protocol"),
        _ => Message::with_error("err.external", info.reason()),
    }
}

struct Flow {
    id: String,
    /// Always set outside tests.
    request: Option<VerificationRequest>,
    sas: Option<SasVerification>,
    qr: Option<QrVerification>,
    /// What core was told last, to tell it again when a step it showed at once fails.
    last: Option<Verification>,
    finished: bool,
    task: JoinHandle<()>,
}

impl Drop for Flow {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) struct Flows {
    sink: Arc<dyn EventSink>,
    /// Tells the trust watcher to look again (a flow ended).
    pulse: Arc<Notify>,
    /// Used to refresh the other user's keys when a verification ends.
    /// `None` in unit tests.
    client: Option<Client>,
    /// Asks for the SDK's queued requests to go out now. The SDK answers some steps of an
    /// in-room flow on its own, and with sliding sync that answer waits for the next
    /// encryption sync (see [`crate::sliding`]).
    send_queued: Arc<Notify>,
    current: std::sync::Mutex<Option<Flow>>,
    /// Ids of every flow that was started or declined. A request seen once is
    /// never started again, even after its flow was dismissed or replaced.
    seen: std::sync::Mutex<std::collections::HashSet<String>>,
    /// Set when the account is dropped: no new flow starts.
    closed: std::sync::atomic::AtomicBool,
}

type SasStream = Pin<Box<dyn Stream<Item = SasState> + Send>>;
type QrStream = Pin<Box<dyn Stream<Item = QrVerificationState> + Send>>;

impl Flows {
    pub fn new(
        sink: Arc<dyn EventSink>,
        pulse: Arc<Notify>,
        client: Option<Client>,
        send_queued: Arc<Notify>,
    ) -> Arc<Self> {
        Arc::new(Self {
            sink,
            pulse,
            client,
            send_queued,
            current: std::sync::Mutex::new(None),
            seen: std::sync::Mutex::new(std::collections::HashSet::new()),
            closed: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Aborts the open flow's task and refuses new flows. Called when the
    /// account's `Active` drops: the task holds an `Arc<Flows>`, so dropping
    /// the last outside handle would never stop it.
    pub fn shutdown(&self) {
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        // Dropping the flow aborts its task.
        drop(self.lock().take());
    }

    /// Records a flow id. False if it was seen before.
    fn mark_seen(&self, id: &str) -> bool {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.to_owned())
    }

    /// Whether a flow is open that has not finished.
    fn is_open(&self) -> bool {
        self.lock().as_ref().is_some_and(|f| !f.finished)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Flow>> {
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Starts following `request`. Gives it back if another flow is still
    /// open, so the caller can decline it.
    #[allow(clippy::result_large_err)] // the caller gets the request back to decline it
    pub fn track(
        self: &Arc<Self>,
        request: VerificationRequest,
    ) -> Result<(), VerificationRequest> {
        let id = request.flow_id().to_owned();
        let mut g = self.lock();
        if self.closed.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(());
        }
        match g.as_ref() {
            Some(f) if f.id == id => return Ok(()),
            Some(f) if !f.finished => return Err(request),
            _ => {}
        }
        self.mark_seen(&id);
        let task = tokio::spawn(Box::pin(run_flow(self.clone(), request.clone())));
        // Replacing drops (and aborts) a finished flow's task.
        *g = Some(Flow {
            id,
            request: Some(request),
            sas: None,
            qr: None,
            last: None,
            finished: false,
            task,
        });
        Ok(())
    }

    /// Whether an incoming request with flow id `id` should open a flow. Not
    /// if it is already finished, if it is the open flow, or if it was seen
    /// before. The same request can reach both handlers, or come again after
    /// its flow was dismissed; only the first sighting counts.
    fn should_open(&self, id: &str, done: bool) -> bool {
        if done || self.lock().as_ref().is_some_and(|f| f.id == id) {
            return false;
        }
        !self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(id)
    }

    /// A request that came in from another user or session.
    pub async fn incoming(self: &Arc<Self>, request: VerificationRequest) {
        if request.we_started() || request.is_passive() {
            return;
        }
        let id = request.flow_id().to_owned();
        let done = request.is_done() || request.is_cancelled();
        // `mark_seen` decides a race between the two handlers: only one of
        // them records the id first.
        if !self.should_open(&id, done) || !self.mark_seen(&id) {
            return;
        }
        if let Err(request) = self.track(request) {
            tracing::info!(
                flow = request.flow_id(),
                "declining a verification request: another flow is open"
            );
            if let Err(e) = request.cancel().await {
                tracing::warn!("could not decline the verification request: {e}");
            }
        }
    }

    fn request(&self) -> Result<VerificationRequest> {
        self.lock()
            .as_ref()
            .and_then(|f| f.request.clone())
            .ok_or_else(|| Error::other("err.no_verification"))
    }

    fn sas(&self) -> Result<SasVerification> {
        self.lock()
            .as_ref()
            .and_then(|f| f.sas.clone())
            .ok_or_else(|| Error::other("err.no_emoji_verification"))
    }

    pub async fn accept(&self) -> Result<()> {
        Ok(self.request()?.accept_with_methods(methods()).await?)
    }

    /// Starts emoji verification. Core shows it starting at once, so a start that does not
    /// happen tells core the flow's phase again.
    pub async fn start_sas(&self) -> Result<()> {
        // The other side started one already: that is the one to follow, and it was accepted
        // when it came in. A second start would replace it on both sides.
        if self.lock().as_ref().is_some_and(|f| f.sas.is_some()) {
            self.resend();
            return Ok(());
        }
        let request = self.request()?;
        match request.start_sas().await {
            Ok(Some(_)) => Ok(()),
            // The other side cannot do emoji, or the request moved on meanwhile.
            Ok(None) => {
                self.resend();
                Err(Error::other("err.no_emoji_other"))
            }
            // The SDK moved to the SAS before the start went out, so the other side waits
            // for nothing. End the flow, so the user sees why and can ask again.
            Err(e) => {
                if let Err(c) = request.cancel().await {
                    tracing::warn!("could not cancel after a failed emoji start: {c}");
                }
                Err(e.into())
            }
        }
    }

    /// Tells core the phase it was told last.
    fn resend(&self) {
        let last = self.lock().as_ref().and_then(|f| f.last.clone());
        if let Some(v) = last {
            self.sink.send(Event::VerificationChanged(Some(v)));
        }
    }

    fn set_last(&self, v: &Verification) {
        if let Some(f) = self.lock().as_mut()
            && f.id == v.id
        {
            f.last = Some(v.clone());
        }
    }

    fn qr(&self) -> Result<QrVerification> {
        self.lock()
            .as_ref()
            .and_then(|f| f.qr.clone())
            .ok_or_else(|| Error::other("err.no_qr_verification"))
    }

    /// Checks a scanned code against the open request and answers it. Bytes that are not a
    /// verification code, or are one for another request, fail with [`NOT_FOR_THIS_REQUEST`]
    /// and leave the flow as it was.
    pub async fn scan_qr(&self, bytes: &[u8]) -> Result<()> {
        let refuse = |why: &dyn std::fmt::Display| {
            tracing::info!("refusing a scanned code: {why}");
            Error::other(NOT_FOR_THIS_REQUEST)
        };
        let data = QrVerificationData::from_bytes(bytes).map_err(|e| refuse(&e))?;
        let request = self.request()?;
        match request.scan_qr_code(data).await {
            Ok(Some(qr)) => {
                // The flow's task sees the request move to the QR verification and reports it.
                let id = request.flow_id().to_owned();
                if let Some(f) = self.lock().as_mut()
                    && f.id == id
                {
                    f.qr = Some(qr);
                }
                Ok(())
            }
            Ok(None) => Err(Error::other("err.scan_not_now")),
            Err(e) => Err(refuse(&e)),
        }
    }

    /// The other side scanned our code and shows a green check.
    pub async fn confirm_qr_scanned(&self) -> Result<()> {
        Ok(self.qr()?.confirm().await?)
    }

    /// The other side did not show a green check: cancels the flow.
    pub async fn deny_qr_scanned(&self) -> Result<()> {
        Ok(self.qr()?.cancel().await?)
    }

    pub async fn confirm(&self) -> Result<()> {
        Ok(self.sas()?.confirm().await?)
    }

    pub async fn mismatch(&self) -> Result<()> {
        Ok(self.sas()?.mismatch().await?)
    }

    pub async fn cancel(&self) -> Result<()> {
        Ok(self.request()?.cancel().await?)
    }

    /// Forgets a finished flow.
    pub fn dismiss(&self) {
        let mut g = self.lock();
        if g.as_ref().is_some_and(|f| f.finished) {
            *g = None;
        }
    }

    /// Asks the trust watcher to look again.
    pub fn poke(&self) {
        self.pulse.notify_one();
    }

    fn set_sas(&self, id: &str, sas: SasVerification) {
        if let Some(f) = self.lock().as_mut()
            && f.id == id
        {
            f.sas = Some(sas);
        }
    }

    fn set_qr(&self, id: &str, qr: Option<QrVerification>) {
        if let Some(f) = self.lock().as_mut()
            && f.id == id
        {
            f.qr = qr;
        }
    }

    fn set_finished(&self, id: &str) {
        if let Some(f) = self.lock().as_mut()
            && f.id == id
        {
            f.finished = true;
        }
        self.pulse.notify_one();
    }
}

fn describe(
    request: &VerificationRequest,
    device: &Option<String>,
    phase: VerificationPhase,
) -> Option<Verification> {
    Some(Verification {
        id: request.flow_id().to_owned(),
        other_user: UserId::new(request.other_user_id().to_string()).ok()?,
        other_device: device.clone(),
        incoming: !request.we_started(),
        self_verification: request.is_self_verification(),
        phase,
    })
}

fn sas_phase(state: &SasState) -> Option<VerificationPhase> {
    Some(match state {
        SasState::Created { .. } | SasState::Started { .. } | SasState::Accepted { .. } => {
            VerificationPhase::SasStarting
        }
        SasState::KeysExchanged {
            emojis: Some(emojis),
            ..
        } => VerificationPhase::Sas {
            emoji: emojis
                .emojis
                .iter()
                .map(|e| (e.symbol.to_owned(), e.description.to_owned()))
                .collect(),
        },
        SasState::KeysExchanged { emojis: None, .. } => {
            VerificationPhase::Cancelled("err.no_emoji_other".into())
        }
        SasState::Confirmed => VerificationPhase::WaitingForOther,
        SasState::Done { .. } => VerificationPhase::Done,
        SasState::Cancelled(info) => VerificationPhase::Cancelled(cancel_message(info)),
    })
}

/// `shown` is the payload of our own code, if this is it.
fn qr_phase(state: &QrVerificationState, shown: Option<&[u8]>) -> VerificationPhase {
    match state {
        QrVerificationState::Started => match shown {
            Some(payload) => VerificationPhase::QrShown {
                payload: payload.to_vec(),
            },
            None => VerificationPhase::Ready,
        },
        QrVerificationState::Scanned => VerificationPhase::QrScannedByOther,
        // We scanned theirs, or we confirmed theirs: the other side has the next move.
        QrVerificationState::Reciprocated | QrVerificationState::Confirmed => {
            VerificationPhase::WaitingForOther
        }
        QrVerificationState::Done { .. } => VerificationPhase::Done,
        QrVerificationState::Cancelled(info) => VerificationPhase::Cancelled(cancel_message(info)),
    }
}

/// After a verification of another user, reads their keys until the SDK has
/// recorded them as verified. The SDK sets that flag when a `/keys/query`
/// answer carries our signature on their master key, which it only asks for
/// when the server lists the user in `device_lists.changed`. Synapse does so
/// after the signature upload, Conduit v0.10 does not. Without the flag a
/// later identity reset shows as a pin violation instead of a lost
/// verification. The signature upload runs after the flow ends, so this
/// retries. The flow reports Done only afterwards.
async fn latch_verified(client: &Client, user: &matrix_sdk::ruma::UserId) {
    if client.user_id() == Some(user) {
        return;
    }
    for _ in 0..30 {
        let r = client.encryption().request_user_identity(user).await;
        match r {
            Ok(Some(identity)) if identity.was_previously_verified() => {
                return;
            }
            Ok(Some(_)) => {}
            _ => return,
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    tracing::debug!("{user} stayed unrecorded as verified");
}

/// Follows a request, and the SAS it turns into, until one of them ends.
async fn run_flow(flows: Arc<Flows>, request: VerificationRequest) {
    let id = request.flow_id().to_owned();
    let mut device: Option<String> = None;
    let mut req_stream = Box::pin(request.changes());
    let mut sas_stream: Option<SasStream> = None;
    let mut qr_stream: Option<QrStream> = None;
    // Our own code's bytes, once we made it.
    let mut shown: Option<Vec<u8>> = None;
    let mut qr_offered = false;
    let in_room = request.room_id().is_some();
    let mut pending = Some(request.state());
    loop {
        enum Step {
            Request(VerificationRequestState),
            Sas(SasState),
            Qr(QrVerificationState),
        }
        let step = match pending.take() {
            Some(s) => Step::Request(s),
            None => tokio::select! {
                s = req_stream.next() => match s {
                    Some(s) => Step::Request(s),
                    None => return,
                },
                s = next_sas(&mut sas_stream) => Step::Sas(s),
                s = next_qr(&mut qr_stream) => Step::Qr(s),
            },
        };
        let phase = match step {
            Step::Request(state) => match state {
                VerificationRequestState::Created { .. } => Some(VerificationPhase::Requested),
                VerificationRequestState::Requested {
                    other_device_data, ..
                } => {
                    device = Some(other_device_data.device_id().to_string());
                    Some(VerificationPhase::Requested)
                }
                VerificationRequestState::Ready {
                    other_device_data, ..
                } => {
                    device = Some(other_device_data.device_id().to_string());
                    // Our code goes out once, when the request first becomes ready. No code
                    // (the other side cannot scan) leaves it at Ready, with emoji and
                    // scanning theirs.
                    let mut phase = VerificationPhase::Ready;
                    if !qr_offered && qr_stream.is_none() && sas_stream.is_none() {
                        qr_offered = true;
                        match request.generate_qr_code().await {
                            Ok(Some(qr)) => match qr.to_bytes() {
                                Ok(bytes) => {
                                    flows.set_qr(&id, Some(qr.clone()));
                                    qr_stream = Some(Box::pin(qr.changes()));
                                    phase = qr_phase(&qr.state(), Some(&bytes));
                                    shown = Some(bytes);
                                }
                                Err(e) => tracing::warn!("could not encode our QR code: {e}"),
                            },
                            Ok(None) => {}
                            Err(e) => tracing::warn!("could not make a QR code: {e}"),
                        }
                    }
                    Some(phase)
                }
                // Each SAS the request moves to is a new one: ours, theirs, or theirs replacing
                // ours when both sides started at once and theirs won. Follow the newest.
                VerificationRequestState::Transitioned {
                    verification: SdkVerification::SasV1(sas),
                } => {
                    flows.set_sas(&id, sas.clone());
                    // A SAS the other side started waits for our accept. `we_started` cannot
                    // tell: it says who sent the request, not who started the SAS. Only theirs
                    // is ever in `Started`, ours begins in `Created`.
                    if matches!(sas.state(), SasState::Started { .. })
                        && let Err(e) = sas.accept().await
                    {
                        tracing::warn!("could not accept the emoji verification: {e}");
                    }
                    // Listen before reading the state: a change between the two would
                    // otherwise be lost, and the emoji would never show.
                    sas_stream = Some(Box::pin(sas.changes()));
                    let initial = sas_phase(&sas.state());
                    // Emoji took over: the codes are off.
                    qr_stream = None;
                    shown = None;
                    flows.set_qr(&id, None);
                    initial
                }
                VerificationRequestState::Transitioned {
                    verification: SdkVerification::QrV1(qr),
                } if sas_stream.is_none() => {
                    // Either we scanned theirs, or they scanned ours. Our own code keeps its
                    // bytes for the phase while nobody scanned it.
                    flows.set_qr(&id, Some(qr.clone()));
                    qr_stream = Some(Box::pin(qr.changes()));
                    let initial = qr_phase(&qr.state(), shown.as_deref());
                    Some(initial)
                }
                VerificationRequestState::Transitioned { .. } => None,
                VerificationRequestState::Done => Some(VerificationPhase::Done),
                VerificationRequestState::Cancelled(info) => {
                    Some(VerificationPhase::Cancelled(cancel_message(&info)))
                }
            },
            Step::Sas(state) => sas_phase(&state),
            Step::Qr(state) => Some(qr_phase(&state, shown.as_deref())),
        };
        // Whatever the SDK answered to this step waits in its queue. A to-device flow's steps
        // come over the encryption connection, which sends the queue after each of them.
        if in_room {
            flows.send_queued.notify_one();
        }
        let Some(phase) = phase else { continue };
        let finished = phase.is_finished();
        if matches!(phase, VerificationPhase::Done)
            && let Some(client) = &flows.client
        {
            // Done means the identity is recorded as verified.
            latch_verified(client, request.other_user_id()).await;
        }
        if let Some(v) = describe(&request, &device, phase) {
            flows.set_last(&v);
            flows.sink.send(Event::VerificationChanged(Some(v)));
        }
        if finished {
            flows.set_finished(&id);
            return;
        }
    }
}

async fn next_qr(stream: &mut Option<QrStream>) -> QrVerificationState {
    match stream {
        Some(s) => match s.next().await {
            Some(state) => state,
            None => {
                *stream = None;
                std::future::pending().await
            }
        },
        None => std::future::pending().await,
    }
}

async fn next_sas(stream: &mut Option<SasStream>) -> SasState {
    match stream {
        Some(s) => match s.next().await {
            Some(state) => state,
            None => {
                *stream = None;
                std::future::pending().await
            }
        },
        None => std::future::pending().await,
    }
}

/// Fetches a request the crypto machine learned from a sync. It can lag the
/// event handler by a moment.
async fn find(
    client: &Client,
    user: &matrix_sdk::ruma::UserId,
    flow: &str,
) -> Option<VerificationRequest> {
    for _ in 0..50 {
        if let Some(r) = client
            .encryption()
            .get_verification_request(user, flow)
            .await
        {
            return Some(r);
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    None
}

/// The SDK drops an in-room request from a user whose devices it has not
/// fetched yet, so no request object exists to cancel. While a flow is open
/// the answer is still "no": fetch their keys and send the cancel event
/// ourselves.
async fn decline_unknown(
    client: &Client,
    room: &matrix_sdk::Room,
    sender: &matrix_sdk::ruma::UserId,
    event_id: &str,
) {
    // Without their devices the cancel would be encrypted for nobody and
    // they would never read it.
    if let Err(e) = client.encryption().request_user_identity(sender).await {
        tracing::warn!("could not fetch the sender's keys: {e}");
    }
    let content = serde_json::json!({
        "code": "m.user",
        "reason": "Another verification is already open",
        "m.relates_to": { "rel_type": "m.reference", "event_id": event_id },
    });
    tracing::info!(event_id, "declining an unknown verification request");
    if let Err(e) = room.send_raw("m.key.verification.cancel", content).await {
        tracing::warn!("could not decline the verification request: {e}");
    }
}

/// Registers the handlers that notice incoming requests, to-device and in a
/// room. The guards unregister them when dropped.
pub(crate) fn watch_incoming(
    client: &Client,
    flows: &Arc<Flows>,
) -> Vec<matrix_sdk::event_handler::EventHandlerDropGuard> {
    let f = flows.clone();
    let to_device = client.add_event_handler(
        move |ev: ToDeviceKeyVerificationRequestEvent, client: Client| {
            let flows = f.clone();
            // The SDK awaits handlers inline, so waiting here would stall
            // sync processing. Do the lookup on a task.
            tokio::spawn(async move {
                if let Some(r) = find(&client, &ev.sender, ev.content.transaction_id.as_str()).await
                {
                    flows.incoming(r).await;
                }
            });
            async {}
        },
    );
    let f = flows.clone();
    let in_room = client.add_event_handler(
        move |ev: OriginalSyncRoomMessageEvent, client: Client, room: matrix_sdk::Room| {
            let flows = f.clone();
            let ours = client.user_id() == Some(&*ev.sender);
            if !ours && matches!(ev.content.msgtype, MessageType::VerificationRequest(_)) {
                tokio::spawn(async move {
                    if let Some(r) = find(&client, &ev.sender, ev.event_id.as_str()).await {
                        flows.incoming(r).await;
                    } else if flows.is_open() {
                        decline_unknown(&client, &room, &ev.sender, ev.event_id.as_str()).await;
                    }
                });
            }
            async {}
        },
    );
    vec![
        client.event_handler_drop_guard(to_device),
        client.event_handler_drop_guard(in_room),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Null;
    impl EventSink for Null {
        fn send(&self, _: Event) {}
    }

    fn flows() -> Arc<Flows> {
        Flows::new(
            Arc::new(Null),
            Arc::new(Notify::new()),
            None,
            Arc::new(Notify::new()),
        )
    }

    #[test]
    fn a_flow_id_is_seen_once() {
        let f = flows();
        assert!(f.mark_seen("$req"));
        assert!(!f.mark_seen("$req"));
        assert!(f.mark_seen("$other"));
    }

    #[tokio::test]
    async fn should_open_skips_repeated_finished_and_current_requests() {
        let f = flows();
        assert!(f.should_open("$req", false));
        // Asking does not record anything.
        assert!(f.should_open("$req", false));
        // A finished request never opens.
        assert!(!f.should_open("$req", true));
        // A request seen before does not open again.
        assert!(f.mark_seen("$req"));
        assert!(!f.should_open("$req", false));
        // The flow that is open is not opened twice, seen or not.
        let task = tokio::spawn(async {});
        *f.lock() = Some(Flow {
            id: "$cur".into(),
            request: None,
            sas: None,
            qr: None,
            last: None,
            finished: false,
            task,
        });
        assert!(!f.should_open("$cur", false));
        assert!(f.should_open("$new", false));
    }

    #[tokio::test]
    async fn shutdown_aborts_the_flow_task_that_holds_the_flows() {
        let f = flows();
        // Like `run_flow`: the task holds its own handle on the flows.
        let held = f.clone();
        let task = tokio::spawn(async move {
            let _held = held;
            std::future::pending::<()>().await;
        });
        *f.lock() = Some(Flow {
            id: "$x".into(),
            request: None,
            sas: None,
            qr: None,
            last: None,
            finished: false,
            task,
        });
        assert_eq!(Arc::strong_count(&f), 2);
        f.shutdown();
        for _ in 0..50 {
            if Arc::strong_count(&f) == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(Arc::strong_count(&f), 1, "the flow task is still alive");
        assert!(f.lock().is_none());
    }
}
