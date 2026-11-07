//! The first-run setup wizard as the screens see it.
//!
//! The wizard walks through Language, Appearance and Sign in, then Done. It is per device, not
//! per account: switching or signing out leaves it alone. Core moves the step and refuses what
//! cannot work. The app stores the step on every change and the marker on finish.

/// A step of the wizard, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupStep {
    Language,
    Appearance,
    SignIn,
    Done,
}

impl SetupStep {
    /// The number of steps, for "Step 2 of 4".
    pub const COUNT: usize = 4;

    /// The name stored under `setup.step`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Language => "language",
            Self::Appearance => "appearance",
            Self::SignIn => "sign-in",
            Self::Done => "done",
        }
    }

    /// The step a stored name stands for.
    pub fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "language" => Self::Language,
            "appearance" => Self::Appearance,
            "sign-in" => Self::SignIn,
            "done" => Self::Done,
            _ => return None,
        })
    }

    /// The place in the order, from 1.
    pub fn number(self) -> usize {
        self as usize + 1
    }

    fn next(self) -> Option<Self> {
        match self {
            Self::Language => Some(Self::Appearance),
            Self::Appearance => Some(Self::SignIn),
            Self::SignIn => Some(Self::Done),
            Self::Done => None,
        }
    }

    fn back(self) -> Option<Self> {
        match self {
            Self::Language => None,
            Self::Appearance => Some(Self::Language),
            Self::SignIn => Some(Self::Appearance),
            Self::Done => Some(Self::SignIn),
        }
    }
}

/// The wizard while it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    pub step: SetupStep,
    /// Opened from Settings: it can be closed, and its steps are not stored.
    pub again: bool,
}

impl Setup {
    /// The step after this one. Sign in needs an account to go on (Sign in later is the skip).
    pub(crate) fn next(&mut self, signed_in: bool) -> bool {
        if self.step == SetupStep::SignIn && !signed_in {
            return false;
        }
        self.go(self.step.next())
    }

    pub(crate) fn back(&mut self) -> bool {
        self.go(self.step.back())
    }

    /// Skips the Sign in step without an account.
    pub(crate) fn sign_in_later(&mut self) -> bool {
        self.step == SetupStep::SignIn && self.go(Some(SetupStep::Done))
    }

    /// An account signed in: the Sign in step is done.
    pub(crate) fn signed_in(&mut self) -> bool {
        self.step == SetupStep::SignIn && self.go(Some(SetupStep::Done))
    }

    fn go(&mut self, to: Option<SetupStep>) -> bool {
        match to {
            Some(step) => {
                self.step = step;
                true
            }
            None => false,
        }
    }
}
