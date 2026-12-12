//! The channels between the UI thread and the runtime.

use std::sync::{Arc, OnceLock, Weak, mpsc};

use futures_util::future::BoxFuture;
use gacast_core::{AccountId, Command, Event};
use gacast_matrix::{EventSink, SessionBlob};
use gacast_platform::{PassphrasePrompt, PromptReason, PromptReply};
use gacast_ui::{CommandSink, PassphraseAnswer, PassphraseMode, PassphraseRequest};
use schnellui::RedrawSignal;
use tokio::sync::mpsc::UnboundedSender;

use crate::engine::Engine;

/// What the runtime hands to the UI thread.
// Events are the common message and move by value through a channel, so boxing them
// would add an allocation per event to save a few bytes on the rare small variants.
#[allow(clippy::large_enum_variant)]
pub(crate) enum UiMsg {
    Event(Event),
    /// The scanner read this code. The UI thread knows what the camera view is for, so it
    /// decides which command the bytes become.
    Scanned(Vec<u8>),
    /// A command for core, from the app itself.
    Command(Command),
    /// The file manager did not show a saved file, for this reason.
    ShowFailed(gacast_core::Message),
    Prompt {
        request: PassphraseRequest,
        reply: mpsc::Sender<PassphraseAnswer>,
    },
}

/// Sends to the UI thread and wakes the window.
#[derive(Clone)]
pub(crate) struct Wake {
    tx: mpsc::Sender<UiMsg>,
    redraw: RedrawSignal,
}

impl Wake {
    pub(crate) fn new(tx: mpsc::Sender<UiMsg>, redraw: RedrawSignal) -> Self {
        Self { tx, redraw }
    }

    /// False when the UI is gone.
    pub(crate) fn send(&self, msg: UiMsg) -> bool {
        let sent = self.tx.send(msg).is_ok();
        if sent {
            self.redraw.request_redraw();
        }
        sent
    }

    /// Asks the window host to bring the window to the front.
    pub(crate) fn focus_window(&self) {
        self.redraw.request_focus();
    }
}

/// What the Matrix adapter says, in the order it said it. One task reads
/// them, so a session is stored before the `SignedIn` that follows it.
// Events are the common message and move by value through a channel, so boxing them
// would add an allocation per event to save a few bytes on the rare small variants.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Item {
    Event(Event),
    Session(AccountId, SessionBlob),
    /// A failure that belongs to no sign-in in flight (a failed restore, a
    /// sign-in that never started). It reaches the UI as `AuthFailed` but
    /// leaves the key of a sign-in in flight alone.
    Failure(gacast_core::Message),
    /// The QR scanner read a code.
    Scanned(Vec<u8>),
    /// A command the app gives core itself, such as closing a camera view that failed.
    Command(Command),
}

/// The adapter's channel to the app. The engine is linked in once it exists,
/// so the adapter can read and write the registered OAuth client ids.
pub(crate) struct Sink(
    pub(crate) UnboundedSender<Item>,
    pub(crate) Arc<OnceLock<Weak<Engine>>>,
);

impl Sink {
    fn engine(&self) -> Option<Arc<Engine>> {
        self.1.get().and_then(Weak::upgrade)
    }
}

impl EventSink for Sink {
    fn send(&self, event: Event) {
        let _ = self.0.send(Item::Event(event));
    }

    fn oauth_client_id<'a>(&'a self, issuer: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async move { self.engine()?.oauth_client(issuer).await })
    }

    fn oauth_client_registered<'a>(
        &'a self,
        issuer: &'a str,
        client_id: &'a str,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(engine) = self.engine() {
                engine.set_oauth_client(issuer, client_id).await;
            }
        })
    }

    fn oauth_client_forgotten<'a>(&'a self, issuer: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(engine) = self.engine() {
                engine.forget_oauth_client(issuer).await;
            }
        })
    }

    fn restore_failed(&self, message: gacast_core::Message) {
        let _ = self.0.send(Item::Failure(message));
    }

    fn session(&self, account: &AccountId, blob: SessionBlob) {
        let _ = self.0.send(Item::Session(account.clone(), blob));
    }
}

/// Forwards what `Core::dispatch` returned to the runtime.
pub(crate) struct Forward(pub(crate) UnboundedSender<Command>);

impl CommandSink for Forward {
    fn dispatch(&self, command: Command) {
        let _ = self.0.send(command);
    }
}

/// Asks through the UI's passphrase dialog. `passphrase` blocks until the
/// user answers, so only call it from a blocking thread.
pub(crate) struct UiPrompt(pub(crate) Wake);

impl PassphrasePrompt for UiPrompt {
    fn passphrase(&self, reason: PromptReason) -> PromptReply {
        let (reply, answer) = mpsc::channel();
        let (mode, account) = match reason {
            PromptReason::Create => (PassphraseMode::Create, None),
            PromptReason::Unlock => (PassphraseMode::Unlock, None),
            PromptReason::Retry => (PassphraseMode::Retry, None),
            PromptReason::UnlockStartOver => (PassphraseMode::UnlockStartOver, None),
            PromptReason::RetryStartOver => (PassphraseMode::RetryStartOver, None),
            PromptReason::LegacyUnlock { account } => (PassphraseMode::Legacy, Some(account)),
            PromptReason::LegacyRetry { account } => (PassphraseMode::LegacyRetry, Some(account)),
        };
        let request = PassphraseRequest { account, mode };
        if !self.0.send(UiMsg::Prompt { request, reply }) {
            return PromptReply::Cancel;
        }
        // A dropped UI drops the reply sender, which ends the wait.
        match answer.recv() {
            // The typed passphrase moves into sealed memory here, at the app boundary.
            Ok(PassphraseAnswer::Passphrase(pass)) => PromptReply::Passphrase(pass.into()),
            Ok(PassphraseAnswer::Skip) => PromptReply::Skip,
            Ok(PassphraseAnswer::StartOver) => PromptReply::StartOver,
            Ok(PassphraseAnswer::Cancel) | Err(_) => PromptReply::Cancel,
        }
    }
}
