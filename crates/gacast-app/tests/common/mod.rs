//! Drives `gacast_app::build` the way a window host does, with the
//! simulator, against a Synapse from the testbed.

#![allow(dead_code)]

use std::{
    collections::{HashSet, VecDeque},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    thread::ThreadId,
    time::{Duration, Instant},
};

use gacast_app::{AppConfig, AppHandle, SecretStoreChoice};
use gacast_core::AuthState;
use gacast_platform::{
    MemorySecretStore, PassphrasePrompt, PromptReason, PromptReply, SecretStore,
};
use schnellui::{a11y::Role, testing::Simulator};
use zeroize::Zeroizing;

static SERIAL: Mutex<()> = Mutex::new(());

/// The schnellui signal runtime is process-global: one app at a time.
pub fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// One scripted answer of a [`FixedPrompt`].
#[derive(Clone, Copy, Debug)]
pub enum Say {
    Pass(&'static str),
    Skip,
    StartOver,
    Cancel,
}

/// A prompt that answers from a script and remembers every question. A prompt after the script
/// ran out is cancelled, so an unexpected question shows as a failure.
pub struct FixedPrompt {
    script: Mutex<VecDeque<Say>>,
    /// What every question gets when there is no script.
    always: Option<Say>,
    pub calls: Mutex<Vec<PromptReason>>,
}

impl FixedPrompt {
    /// Answers every question with `answer`, or cancels every question with `None`.
    pub fn new(answer: Option<&'static str>) -> Arc<Self> {
        Arc::new(Self {
            script: Mutex::default(),
            always: Some(answer.map_or(Say::Cancel, Say::Pass)),
            calls: Mutex::default(),
        })
    }

    /// Answers the questions in order.
    pub fn script(answers: impl IntoIterator<Item = Say>) -> Arc<Self> {
        Arc::new(Self {
            script: Mutex::new(answers.into_iter().collect()),
            always: None,
            calls: Mutex::default(),
        })
    }

    pub fn reasons(&self) -> Vec<PromptReason> {
        self.calls.lock().unwrap().clone()
    }

    /// How many questions were asked.
    pub fn asked(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl PassphrasePrompt for FixedPrompt {
    fn passphrase(&self, reason: PromptReason) -> PromptReply {
        self.calls.lock().unwrap().push(reason);
        let say = self
            .script
            .lock()
            .unwrap()
            .pop_front()
            .or(self.always)
            .unwrap_or(Say::Cancel);
        match say {
            Say::Pass(p) => PromptReply::Passphrase(Zeroizing::new(p.to_owned())),
            Say::Skip => PromptReply::Skip,
            Say::StartOver => PromptReply::StartOver,
            Say::Cancel => PromptReply::Cancel,
        }
    }
}

/// A memory store that notes which threads touched it.
#[derive(Default)]
pub struct RecordingStore {
    pub inner: MemorySecretStore,
    pub threads: Mutex<HashSet<ThreadId>>,
}

impl RecordingStore {
    fn note(&self) {
        self.threads
            .lock()
            .unwrap()
            .insert(std::thread::current().id());
    }
}

impl SecretStore for RecordingStore {
    fn get(&self, name: &str) -> gacast_platform::Result<Option<Zeroizing<Vec<u8>>>> {
        self.note();
        self.inner.get(name)
    }

    fn put(&self, name: &str, secret: &[u8]) -> gacast_platform::Result<()> {
        self.note();
        self.inner.put(name, secret)
    }

    fn delete(&self, name: &str) -> gacast_platform::Result<()> {
        self.note();
        self.inner.delete(name)
    }

    fn backend(&self) -> &str {
        self.inner.backend()
    }
}

/// An app in a simulator, on the test thread (the UI thread).
pub struct Session {
    pub sim: Simulator,
    pub handle: AppHandle,
}

pub fn open(
    dir: &Path,
    secret_store: SecretStoreChoice,
    prompt: Option<Arc<FixedPrompt>>,
) -> Session {
    open_with_audio(dir, secret_store, prompt, None)
}

/// Like [`open`], with the audio devices of calls replaced.
pub fn open_with_audio(
    dir: &Path,
    secret_store: SecretStoreChoice,
    prompt: Option<Arc<FixedPrompt>>,
    audio: Option<Arc<dyn gacast_app::AudioBackend>>,
) -> Session {
    open_with_media(dir, secret_store, prompt, audio, None)
}

/// A camera and a screen that make plain pictures, so a test never reaches for the real ones.
pub fn synthetic_video() -> Arc<dyn gacast_app::VideoBackend> {
    Arc::new(gacast_app::PlatformVideo::new(
        gacast_platform::SyntheticCamera::new([0, 0, 0, 255]),
        gacast_platform::SyntheticScreen::new([0, 0, 0, 255]),
    ))
}

/// Like [`open_with_audio`], with the cameras and screens of calls replaced as well. Without
/// `video`, the app gets [`synthetic_video`].
pub fn open_with_media(
    dir: &Path,
    secret_store: SecretStoreChoice,
    prompt: Option<Arc<FixedPrompt>>,
    audio: Option<Arc<dyn gacast_app::AudioBackend>>,
    video: Option<Arc<dyn gacast_app::VideoBackend>>,
) -> Session {
    let mut config = AppConfig::new(dir);
    config.video = video.unwrap_or_else(synthetic_video);
    config.secret_store = secret_store;
    config.passphrase_prompt = prompt.map(|p| p as Arc<dyn PassphrasePrompt>);
    // No test lists or opens this machine's microphone or speakers.
    config.audio = audio.unwrap_or_else(|| Arc::new(gacast_app::testing::NoAudio::default()));
    let (app, handle) = gacast_app::build(config);
    let mut session = Session {
        sim: Simulator::new(app),
        handle,
    };
    session.step();
    session
}

impl Session {
    /// What the window host does each frame.
    pub fn step(&mut self) {
        self.handle.sync(self.sim.app_mut());
        self.sim.frame();
    }

    pub fn wait_for(&mut self, what: &str, pred: impl Fn(&Session) -> bool) {
        let start = Instant::now();
        loop {
            self.step();
            if pred(self) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "timeout waiting for {what}; buttons: {:?}; texts: {:?}",
                self.sim.names(Role::Button),
                self.texts()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn ready(&self) -> bool {
        self.handle.ui().with_state(|s| s.auth == AuthState::Ready)
    }

    pub fn auth_error(&self) -> Option<gacast_core::Message> {
        self.handle.ui().with_state(|s| match &s.auth {
            AuthState::SignedOut { error, .. } | AuthState::Choose { error, .. } => error.clone(),
            _ => None,
        })
    }

    pub fn has_button(&self, name: &str) -> bool {
        self.sim.find(Role::Button, Some(name)).is_ok()
    }

    pub fn texts(&self) -> Vec<String> {
        let tree = self.sim.tree();
        let mut out = Vec::new();
        let mut stack: Vec<_> = tree.root.iter().collect();
        while let Some(node) = stack.pop() {
            out.extend(node.name.clone());
            out.extend(node.value.clone());
            stack.extend(node.children.iter());
        }
        out
    }

    pub fn mentions(&self, needle: &str) -> bool {
        self.texts().iter().any(|t| t.contains(needle))
    }

    /// Like the UI tests' `settle`: regions rebuild over a few frames.
    pub fn settle(&mut self) {
        for _ in 0..4 {
            self.step();
        }
    }

    pub fn click(&mut self, name: &str) {
        self.sim
            .click(Role::Button, Some(name))
            .unwrap_or_else(|e| panic!("click {name:?}: {e}"));
        self.settle();
    }

    pub fn type_into(&mut self, name: &str, value: &str) {
        let id = self
            .sim
            .find(Role::TextInput, Some(name))
            .or_else(|_| self.sim.find(Role::PasswordInput, Some(name)))
            .unwrap_or_else(|e| panic!("field {name:?}: {e}"));
        self.sim.app_mut().set_text_value(id, value);
        self.settle();
    }

    /// Types the server, clicks Continue and waits for the password form, then
    /// fills it and clicks `button` ("Sign in" or "Create account").
    pub fn submit_login(&mut self, homeserver: &str, user: &str, password: &str, button: &str) {
        self.type_into("Homeserver", homeserver);
        self.click("Continue");
        self.wait_for("the sign-in methods", |s| s.has_button("Sign in"));
        self.fill_password_form(user, password, button);
    }

    /// The same without a server: discovery is answered by the test, so no
    /// network is touched. A late failure of the real discovery is ignored by core.
    pub fn submit_login_offline(
        &mut self,
        homeserver: &str,
        user: &str,
        password: &str,
        button: &str,
    ) {
        self.type_into("Homeserver", homeserver);
        self.click("Continue");
        self.handle
            .ui()
            .apply_event(gacast_core::Event::ServerDiscovered {
                server: homeserver.to_owned(),
                methods: vec![gacast_core::LoginMethod::Password],
            });
        self.settle();
        self.fill_password_form(user, password, button);
    }

    /// Fills the password form and clicks `button`. "Create account" opens the registration
    /// form first, which takes the password twice.
    fn fill_password_form(&mut self, user: &str, password: &str, button: &str) {
        if button == "Create account" {
            self.click(button);
            self.type_into("Confirm password", password);
        }
        self.type_into("Username", user);
        self.type_into("Password", password);
        self.click(button);
    }
}
