//! QR login (MSC4108) in both directions.
//!
//! The new device either shows a QR code (`LoginQr`) or scans one
//! (`LoginQrScanned`). A signed-in device does the same for linking a new
//! one (`LinkDevice`, `LinkDeviceScanned`). The SDK reports progress on a
//! stream; this module turns it into the phases core knows.
//!
//! The device that shows the QR code asks the user for the two-digit check
//! code the scanning device displays. That code arrives as `SubmitCheckCode`
//! and goes to the SDK through the sender kept in [`Inner::check_code`].

use std::sync::Arc;

use futures_util::{Stream, StreamExt};
use gacast_core::{Event, LinkDeviceState, QrPhase};
use matrix_sdk::authentication::oauth::qrcode::{
    CheckCodeSender, GeneratedQrProgress, GrantLoginProgress, LoginProgress, QRCodeGrantLoginError,
    QRCodeLoginError, QrCodeData, SecureChannelError,
};
use tokio::{sync::oneshot, task::JoinHandle};

use crate::{
    error::{Error, Result},
    service::{Inner, spawn_boxed},
};

/// Aborts the progress task when the flow ends, however it ends.
pub(crate) struct Pump(pub(crate) JoinHandle<()>);

impl Drop for Pump {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) fn decode(data: &[u8]) -> Result<QrCodeData> {
    QrCodeData::from_bytes(data).map_err(|_| Error::other("err.qr_not_matrix"))
}

const BAD_CODE: &str = "err.check_code_mismatch";
const NOT_FOUND: &str = "err.qr_not_found";

pub(crate) fn login_error(e: QRCodeLoginError) -> Error {
    match e {
        QRCodeLoginError::SecureChannel(SecureChannelError::InvalidCheckCode) => {
            Error::other(BAD_CODE)
        }
        QRCodeLoginError::NotFound => Error::other(NOT_FOUND),
        e => Error::external(e),
    }
}

pub(crate) fn grant_error(e: QRCodeGrantLoginError) -> Error {
    match e {
        QRCodeGrantLoginError::SecureChannel(SecureChannelError::InvalidCheckCode)
        | QRCodeGrantLoginError::InvalidCheckCode => Error::other(BAD_CODE),
        QRCodeGrantLoginError::NotFound => Error::other(NOT_FOUND),
        e => Error::external(e),
    }
}

/// Keeps the sender that takes the check code the user types for `flow`.
fn hold_check_code(inner: &Inner, flow: u64, sender: CheckCodeSender) {
    inner
        .check_code
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(flow, sender);
}

/// Forgets the sender of `flow`, when the flow ends.
pub(crate) fn drop_check_code(inner: &Inner, flow: u64) {
    inner
        .check_code
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&flow);
}

/// Hands the typed check code to the flow that asked for it.
pub(crate) fn submit_check_code(inner: Arc<Inner>, flow: u64, code: u8) {
    let sender = inner
        .check_code
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&flow);
    let Some(sender) = sender else {
        tracing::info!("a check code arrived but flow {flow} waits for none");
        return;
    };
    spawn_boxed(async move {
        // The flow reports a wrong code itself, when the channel check fails.
        if let Err(e) = sender.send(code).await {
            tracing::info!("the check code could not be delivered: {e}");
        }
    });
}

/// Follows a new device that shows the QR code.
pub(crate) fn watch_login_generated(
    inner: &Arc<Inner>,
    flow: u64,
    mut progress: impl Stream<Item = LoginProgress<GeneratedQrProgress>> + Send + Unpin + 'static,
) -> Pump {
    let inner = inner.clone();
    Pump(tokio::spawn(async move {
        while let Some(p) = progress.next().await {
            let phase = match p {
                LoginProgress::Starting => continue,
                LoginProgress::EstablishingSecureChannel(GeneratedQrProgress::QrReady(d)) => {
                    QrPhase::ShowingCode { qr: d.to_bytes() }
                }
                LoginProgress::EstablishingSecureChannel(GeneratedQrProgress::QrScanned(tx)) => {
                    hold_check_code(&inner, flow, tx);
                    QrPhase::EnterCheckCode
                }
                LoginProgress::WaitingForToken { user_code } => {
                    QrPhase::ShowUserCode { code: user_code }
                }
                LoginProgress::SyncingSecrets => QrPhase::WaitingForOther,
                LoginProgress::Done => QrPhase::Done,
            };
            inner.sink.send(Event::LoginQrPhase { flow, phase });
        }
    }))
}

/// Follows a new device that scanned the other device's QR code.
pub(crate) fn watch_login_scanned(
    inner: &Arc<Inner>,
    flow: u64,
    mut progress: impl Stream<
        Item = LoginProgress<matrix_sdk::authentication::oauth::qrcode::QrProgress>,
    > + Send
    + Unpin
    + 'static,
) -> Pump {
    let inner = inner.clone();
    Pump(tokio::spawn(async move {
        while let Some(p) = progress.next().await {
            let phase = match p {
                LoginProgress::Starting => continue,
                LoginProgress::EstablishingSecureChannel(q) => {
                    QrPhase::ShowCheckCode { code: q.check_code }
                }
                LoginProgress::WaitingForToken { user_code } => {
                    QrPhase::ShowUserCode { code: user_code }
                }
                LoginProgress::SyncingSecrets => QrPhase::WaitingForOther,
                LoginProgress::Done => QrPhase::Done,
            };
            inner.sink.send(Event::LoginQrPhase { flow, phase });
        }
    }))
}

fn link(inner: &Inner, flow: u64, state: LinkDeviceState) {
    inner.sink.send(Event::LinkDevicePhase { flow, state });
}

/// Maps the grant stream's steps the two directions share.
async fn grant_step<Q>(
    inner: &Inner,
    flow: u64,
    p: GrantLoginProgress<Q>,
    establishing: impl FnOnce(Q) -> Option<LinkDeviceState>,
) {
    let state = match p {
        GrantLoginProgress::Starting => return,
        GrantLoginProgress::EstablishingSecureChannel(q) => match establishing(q) {
            Some(s) => s,
            None => return,
        },
        GrantLoginProgress::WaitingForAuth {
            verification_uri,
            continuation_sender,
        } => {
            link(
                inner,
                flow,
                LinkDeviceState::ConfirmInBrowser {
                    url: verification_uri.to_string(),
                },
            );
            // The new device only shows its user code and starts polling once
            // this side says the browser is open. The consent itself happens
            // in the browser, so waiting for it here would stall the flow.
            if let Err(e) = continuation_sender.confirm().await {
                tracing::info!("could not continue the device link: {e}");
            }
            return;
        }
        GrantLoginProgress::SyncingSecrets => LinkDeviceState::Waiting,
        GrantLoginProgress::Done => LinkDeviceState::Done,
    };
    link(inner, flow, state);
}

/// Runs "link a new device" on the signed-in `client`. `scan` is the decoded
/// QR code of the new device; without it this device shows its own.
pub(crate) async fn link_device(
    inner: &Arc<Inner>,
    client: matrix_sdk::Client,
    flow: u64,
    scan: Option<Vec<u8>>,
    mut cancel: oneshot::Receiver<()>,
) {
    let run = async {
        let oauth = client.oauth();
        match scan {
            None => {
                let grant = oauth.grant_login_with_qr_code().generate();
                let mut progress = grant.subscribe_to_progress();
                let pump_inner = inner.clone();
                let _pump = Pump(tokio::spawn(async move {
                    while let Some(p) = progress.next().await {
                        grant_step(&pump_inner, flow, p, |q| match q {
                            GeneratedQrProgress::QrReady(d) => {
                                Some(LinkDeviceState::ShowingCode { qr: d.to_bytes() })
                            }
                            GeneratedQrProgress::QrScanned(tx) => {
                                hold_check_code(&pump_inner, flow, tx);
                                Some(LinkDeviceState::EnterCheckCode)
                            }
                        })
                        .await;
                    }
                }));
                grant.await.map_err(grant_error)
            }
            Some(bytes) => {
                let data = decode(&bytes)?;
                let grant = oauth.grant_login_with_qr_code().scan(&data);
                let mut progress = grant.subscribe_to_progress();
                let pump_inner = inner.clone();
                let _pump = Pump(tokio::spawn(async move {
                    while let Some(p) = progress.next().await {
                        grant_step(&pump_inner, flow, p, |q| {
                            Some(LinkDeviceState::ShowCheckCode { code: q.check_code })
                        })
                        .await;
                    }
                }));
                grant.await.map_err(grant_error)
            }
        }
    };
    let r: Result<()> = tokio::select! {
        r = run => r,
        _ = &mut cancel => Err(Error::Cancelled),
        () = tokio::time::sleep(crate::login::FLOW_TIMEOUT) => Err(Error::other("err.sign_in_timeout")),
    };
    drop_check_code(inner, flow);
    match r {
        Ok(()) => link(inner, flow, LinkDeviceState::Done),
        Err(Error::Cancelled) => tracing::info!("device link cancelled"),
        Err(e) => {
            tracing::info!("device link failed: {e}");
            link(inner, flow, LinkDeviceState::Failed(e.user_message()));
        }
    }
}

/// Starts linking from the actor loop.
pub(crate) fn start_link(
    inner: Arc<Inner>,
    flow: u64,
    scan: Option<Vec<u8>>,
    client: Result<matrix_sdk::Client>,
) {
    let client = match client {
        Ok(c) => c,
        Err(e) => {
            link(&inner, flow, LinkDeviceState::Failed(e.user_message()));
            return;
        }
    };
    let (tx, rx) = oneshot::channel();
    *inner.link_cancel.lock().unwrap_or_else(|p| p.into_inner()) = Some((flow, tx));
    spawn_boxed(async move {
        link_device(&inner, client, flow, scan, rx).await;
        let mut slot = inner.link_cancel.lock().unwrap_or_else(|p| p.into_inner());
        if slot.as_ref().is_some_and(|(f, _)| *f == flow) {
            *slot = None;
        }
    });
}

/// Stops the device link that is running, if any.
pub(crate) fn cancel_link(inner: &Inner) {
    let tx = inner
        .link_cancel
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    if let Some((flow, tx)) = tx {
        let _ = tx.send(());
        drop_check_code(inner, flow);
    }
}
