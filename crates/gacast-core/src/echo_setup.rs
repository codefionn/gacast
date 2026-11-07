//! The echo setup of Settings, Audio and calls, and the echo profiles it makes.
//!
//! The setup is an advanced step the user starts on its own page: the app plays quiet sine
//! sweeps on the left and the right speaker, measures the echo each one makes in the
//! microphone, sets up echo cancellation for it and checks the result in up to three
//! rounds, improving it after each round that falls short. What comes out is an
//! [`EchoProfile`] for one microphone and one pair of speakers.
//!
//! The account keeps a profile for each microphone and speakers the setup ran on, so a
//! laptop on its own speakers and the same laptop with a headset each have theirs. A
//! choice of "default", or of a device that only stands for the default (on Linux
//! "default", "pipewire" and "pulse"), is the device the system uses by default at the
//! time, by its own name. When the default changes, the profile of the new device applies,
//! and a profile never moves to other devices.
//!
//! Without a profile for the devices in use, echo cancellation runs as it does out of the
//! box.

use crate::Message;
use crate::state::{AppState, Change, Command, Event};

/// Which speakers a measurement played on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Speaker {
    Left,
    Right,
    /// Both together, for speakers with one channel.
    Both,
}

impl Speaker {
    pub fn as_str(self) -> &'static str {
        match self {
            Speaker::Left => "left",
            Speaker::Right => "right",
            Speaker::Both => "both",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "left" => Speaker::Left,
            "right" => Speaker::Right,
            "both" => Speaker::Both,
            _ => return None,
        })
    }
}

/// The echo of one speaker as the setup measured it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeakerEcho {
    pub speaker: Speaker,
    /// The microphone heard this speaker. The numbers below mean nothing when it did not.
    pub heard: bool,
    /// From the speaker playing to the first echo, in ms.
    pub delay_ms: u16,
    /// How loud the echo is against what played, in dB. 0 is as loud.
    pub level_db: i16,
    /// How long the echo rings on until it is 30 dB down, in ms.
    pub tail_ms: u16,
    /// How loud the speaker's distortion is against its echo, in dB.
    pub distortion_db: i16,
}

/// How echo cancellation is set up for one microphone and speakers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EchoTuning {
    /// Where echo cancellation starts looking for the echo, in ms. `None` leaves it to find
    /// it on its own.
    pub delay_ms: Option<u16>,
    /// How long an echo it models, in ms.
    pub length_ms: u16,
    /// The echo path gain it assumes before it has learned the real one, in percent.
    pub echo_gain_percent: u16,
    /// How hard it suppresses what is left: -1 light, 0 normal, 1 strong, 2 strongest.
    pub suppression: i8,
}

/// What a check round changed after it fell short.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EchoChange {
    /// Echo cancellation starts at the delay it found itself.
    Delay,
    /// It models a longer echo.
    Longer,
    /// It suppresses harder.
    Stronger,
}

impl EchoChange {
    pub fn as_str(self) -> &'static str {
        match self {
            EchoChange::Delay => "delay",
            EchoChange::Longer => "longer",
            EchoChange::Stronger => "stronger",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "delay" => EchoChange::Delay,
            "longer" => EchoChange::Longer,
            "stronger" => EchoChange::Stronger,
            _ => return None,
        })
    }
}

/// One check round of the setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EchoRound {
    /// How much echo the tuning in use removed, in dB.
    pub removed_db: i16,
    /// Whether that was good enough.
    pub good: bool,
    /// What changed after the round, if it fell short and a change helped.
    pub change: Option<EchoChange>,
    /// How much the changed tuning removed from the same recording, in dB.
    pub expected_db: Option<i16>,
    /// The echo stayed under the room's noise, so the round could not tell how much was
    /// removed. The echo is then quieter than the room, and there was nothing to improve.
    pub below_noise: bool,
}

/// The echo setup's result for one microphone and one pair of speakers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EchoProfile {
    /// The microphone and the speakers by name. A default device is named as it was then.
    pub input: String,
    pub output: String,
    /// How loud the room was, in dBFS.
    pub noise_dbfs: i16,
    /// Left and right, or both for speakers with one channel.
    pub speakers: Vec<SpeakerEcho>,
    pub tuning: EchoTuning,
    /// The check rounds, at most three. None when no speaker was heard.
    pub rounds: Vec<EchoRound>,
}

impl EchoProfile {
    /// The microphone heard at least one speaker.
    pub fn heard(&self) -> bool {
        self.speakers.iter().any(|s| s.heard)
    }

    /// How much echo the profile removes, in dB: the last check, or what its last change
    /// removed from that check's recording. `None` without a check, or when the echo stayed
    /// under the room's noise.
    pub fn removed_db(&self) -> Option<i16> {
        let last = self.rounds.last().filter(|r| !r.below_noise)?;
        Some(last.expected_db.unwrap_or(last.removed_db))
    }

    fn is_for(&self, input: &str, output: &str) -> bool {
        self.input == input && self.output == output
    }
}

/// A step of a running setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EchoSetupStep {
    /// Listening to the room.
    Quiet,
    /// A sweep on one speaker.
    Speaker(Speaker),
    /// Check round 1 to 3.
    Check(u8),
}

/// The setup as it stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum EchoSetupRun {
    #[default]
    Idle,
    /// Running for these devices. `step` is `None` until the first step starts.
    Running {
        input: String,
        output: String,
        step: Option<EchoSetupStep>,
    },
    /// The last run for these devices failed.
    Failed {
        input: String,
        output: String,
        why: Message,
    },
}

/// The echo profiles of the account and the setup.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EchoSetup {
    /// One profile per microphone and speakers, in the order they were made.
    pub profiles: Vec<EchoProfile>,
    /// The devices the system uses by default, by name, as the app last found them.
    pub default_input: Option<String>,
    pub default_output: Option<String>,
    /// Device names that stand for the system's default rather than one device.
    pub default_aliases: Vec<String>,
    pub run: EchoSetupRun,
}

impl EchoSetup {
    /// The profile for `input` and `output`.
    pub fn profile(&self, input: &str, output: &str) -> Option<&EchoProfile> {
        self.profiles.iter().find(|p| p.is_for(input, output))
    }

    /// The device a choice plays on or records from, by name: the choice itself, or for
    /// `None` and the names that stand for the default, the system's default device.
    fn resolve(&self, choice: Option<&String>, default: Option<&String>) -> Option<String> {
        match choice {
            Some(name) if !self.default_aliases.contains(name) => Some(name.clone()),
            // Before the app found the default, an alias is the best name there is.
            _ => default.or(choice).cloned(),
        }
    }
}

impl AppState {
    /// The microphone and speakers in use by name, a default one named as the system's
    /// default is now. `None` while a name is unknown: no device, or the app has not looked.
    pub fn echo_devices(&self) -> Option<(String, String)> {
        let echo = &self.echo;
        let input = echo.resolve(self.audio.input.as_ref(), echo.default_input.as_ref())?;
        let output = echo.resolve(self.audio.output.as_ref(), echo.default_output.as_ref())?;
        Some((input, output))
    }

    /// The profile for the devices in use, if the setup has made one.
    pub fn echo_profile(&self) -> Option<&EchoProfile> {
        let (input, output) = self.echo_devices()?;
        self.echo.profile(&input, &output)
    }

    /// The account's profiles for other devices than the ones in use, in the order they
    /// were made.
    pub fn other_echo_profiles(&self) -> impl Iterator<Item = &EchoProfile> {
        let devices = self.echo_devices();
        self.echo.profiles.iter().filter(move |p| {
            devices
                .as_ref()
                .is_none_or(|(input, output)| !p.is_for(input, output))
        })
    }

    /// The setup runs.
    pub fn echo_setup_running(&self) -> bool {
        matches!(self.echo.run, EchoSetupRun::Running { .. })
    }
}

/// Stops a running setup, as a call or a sign-out does: the app is told to stop.
pub(crate) fn stop(s: &mut AppState) {
    if s.echo_setup_running() {
        s.echo.run = EchoSetupRun::Idle;
        s.forwards.push(Command::CancelEchoSetup);
    }
}

/// The local part of the setup's commands.
pub(crate) fn dispatch(s: &mut AppState, cmd: Command) -> Option<Command> {
    match cmd {
        Command::StartEchoSetup => {
            // A call has the microphone and the speakers.
            if s.active_account.is_none() || s.call_holds_mic() || s.echo_setup_running() {
                return None;
            }
            let (input, output) = s.echo_devices()?;
            // The setup takes the microphone over from the test.
            if std::mem::take(&mut s.mic_test) {
                s.forwards.push(Command::TestMicrophone(false));
            }
            s.echo.run = EchoSetupRun::Running {
                input: input.clone(),
                output: output.clone(),
                step: None,
            };
            Some(Command::RunEchoSetup {
                input,
                output,
                open_input: s.audio.input.clone(),
                open_output: s.audio.output.clone(),
            })
        }
        // Only core makes this one.
        Command::RunEchoSetup { .. } => None,
        Command::CancelEchoSetup => {
            if !s.echo_setup_running() {
                return None;
            }
            s.echo.run = EchoSetupRun::Idle;
            Some(cmd)
        }
        Command::RemoveEchoProfile {
            ref input,
            ref output,
        } => {
            let at = s
                .echo
                .profiles
                .iter()
                .position(|p| p.is_for(input, output))?;
            s.echo.profiles.remove(at);
            Some(cmd)
        }
        _ => None,
    }
}

/// What the setup's events change.
pub(crate) fn apply(s: &mut AppState, event: Event, out: &mut Vec<Change>) {
    let before = s.echo.clone();
    match event {
        Event::EchoProfilesLoaded(profiles) => {
            let mut kept: Vec<EchoProfile> = Vec::new();
            for p in profiles {
                // A later row for the same devices wins.
                kept.retain(|k| !k.is_for(&p.input, &p.output));
                kept.push(p);
            }
            s.echo.profiles = kept;
        }
        Event::DefaultAudioDevices {
            input,
            output,
            aliases,
        } => {
            s.echo.default_input = input;
            s.echo.default_output = output;
            s.echo.default_aliases = aliases;
        }
        Event::EchoSetupProgress(next) => {
            if let EchoSetupRun::Running { step, .. } = &mut s.echo.run {
                *step = Some(next);
            }
        }
        Event::EchoSetupDone(profile) => {
            let ours = matches!(
                &s.echo.run,
                EchoSetupRun::Running { input, output, .. } if profile.is_for(input, output)
            );
            if !ours {
                return;
            }
            s.echo.run = EchoSetupRun::Idle;
            s.echo
                .profiles
                .retain(|p| !p.is_for(&profile.input, &profile.output));
            s.echo.profiles.push(profile);
        }
        Event::EchoSetupFailed(why) => {
            if let EchoSetupRun::Running { input, output, .. } = &s.echo.run {
                s.echo.run = EchoSetupRun::Failed {
                    input: input.clone(),
                    output: output.clone(),
                    why,
                };
            }
        }
        _ => return,
    }
    if s.echo != before {
        out.push(Change::EchoSetup);
    }
}
