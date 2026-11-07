//! Sign-in methods a server offers.

use crate::message::Message;

/// An identity provider behind `m.login.sso`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityProvider {
    pub id: String,
    pub name: String,
}

/// One way to sign in to a server, as found by discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginMethod {
    /// The server's authorization server (OAuth 2.0 / OIDC) handles sign-in.
    OAuth {
        issuer: String,
        /// The authorization server accepts `prompt=create`.
        can_register: bool,
    },
    /// Username and password.
    Password,
    /// The server lets people create an account through its own API (user-interactive
    /// auth). It never comes next to an authorization server, which registers people
    /// itself.
    Register(Signup),
    Sso {
        providers: Vec<IdentityProvider>,
    },
    /// The device authorization grant: sign in with a code typed on another
    /// device.
    DeviceGrant,
    /// Sign in by scanning a QR code with a signed-in device, or by showing
    /// one for it to scan (MSC4108). Needs an authorization server.
    Qr,
}

/// What discovery learned about a server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerFacts {
    /// `(issuer, can_register, device_grant)` when the server has an
    /// authorization server.
    pub oauth: Option<(String, bool, bool)>,
    pub password: bool,
    pub sso: Vec<IdentityProvider>,
    /// The server supports QR login (MSC4108). Only offered next to an
    /// authorization server.
    pub qr: bool,
    /// How the server lets people register, if it does.
    pub signup: Option<Signup>,
}

/// Turns discovery results into the methods to offer. A server with an
/// authorization server owns passwords, registration and SSO itself, so none
/// of those are offered next to it.
pub fn offered_methods(facts: ServerFacts) -> Vec<LoginMethod> {
    if let Some((issuer, can_register, device_grant)) = facts.oauth {
        let mut out = vec![LoginMethod::OAuth {
            issuer,
            can_register,
        }];
        if device_grant {
            out.push(LoginMethod::DeviceGrant);
        }
        if facts.qr {
            out.push(LoginMethod::Qr);
        }
        return out;
    }
    let mut out = Vec::new();
    if !facts.sso.is_empty() {
        out.push(LoginMethod::Sso {
            providers: facts.sso,
        });
    }
    if facts.password {
        out.push(LoginMethod::Password);
    }
    if let Some(signup) = facts.signup
        && !signup.flows.is_empty()
    {
        out.push(LoginMethod::Register(signup));
    }
    out
}

/// The registration a server offers, if `methods` has one.
pub fn signup_of(methods: &[LoginMethod]) -> Option<&Signup> {
    methods.iter().find_map(|m| match m {
        LoginMethod::Register(signup) => Some(signup),
        _ => None,
    })
}

/// One stage of a registration flow, as the server's user-interactive auth names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SignupStage {
    /// `m.login.dummy`: nothing for the user to do.
    Dummy,
    /// `m.login.registration_token`: an invite code the server's admins hand out.
    Token,
    /// `m.login.terms`: the user accepts the server's policies.
    Terms,
    /// `m.login.email.identity`: the user opens a link the server mails to them.
    Email,
    /// Any other stage, such as `m.login.recaptcha`. The user completes it on the server's
    /// fallback page in the browser.
    Browser(String),
}

impl SignupStage {
    pub const DUMMY: &'static str = "m.login.dummy";
    pub const TOKEN: &'static str = "m.login.registration_token";
    pub const TERMS: &'static str = "m.login.terms";
    pub const EMAIL: &'static str = "m.login.email.identity";

    /// The stage the server calls `name`.
    pub fn from_name(name: &str) -> Self {
        match name {
            Self::DUMMY => Self::Dummy,
            // The unstable name from MSC3231, which older servers still send.
            Self::TOKEN | "org.matrix.msc3231.login.registration_token" => Self::Token,
            Self::TERMS => Self::Terms,
            Self::EMAIL => Self::Email,
            other => Self::Browser(other.to_owned()),
        }
    }

    /// The name the server uses for the stage.
    pub fn name(&self) -> &str {
        match self {
            Self::Dummy => Self::DUMMY,
            Self::Token => Self::TOKEN,
            Self::Terms => Self::TERMS,
            Self::Email => Self::EMAIL,
            Self::Browser(name) => name,
        }
    }
}

/// A policy the user accepts at `m.login.terms`: its name and where to read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub name: String,
    pub url: String,
}

/// How much a registration needs one kind of input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// No flow has the stage.
    Never,
    /// Some flows have it, others do not.
    Optional,
    /// Every flow has it.
    Always,
}

/// What the user filled in on the registration form, as far as choosing a flow goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SignupInput {
    pub token: bool,
    pub email: bool,
    pub terms: bool,
}

/// How a server lets people register: the stages of each flow it accepts, and the
/// policies of its terms stage.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signup {
    pub flows: Vec<Vec<SignupStage>>,
    pub policies: Vec<Policy>,
}

impl Signup {
    /// Whether the flows ask for `stage`.
    pub fn need(&self, stage: &SignupStage) -> Need {
        let with = self.flows.iter().filter(|f| f.contains(stage)).count();
        match with {
            0 => Need::Never,
            n if n == self.flows.len() => Need::Always,
            _ => Need::Optional,
        }
    }

    /// Whether the flow `input` picks has a stage that only the browser can complete.
    pub fn browser(&self, input: SignupInput) -> bool {
        self.pick(input)
            .is_some_and(|f| f.iter().any(|s| matches!(s, SignupStage::Browser(_))))
    }

    /// The flow to run with what the user gave: one whose every stage the user can do.
    /// Flows without a browser step come first, then those that use more of what the user
    /// typed, then the shortest.
    pub fn pick(&self, input: SignupInput) -> Option<&[SignupStage]> {
        let doable = |f: &&Vec<SignupStage>| {
            f.iter().all(|s| match s {
                SignupStage::Token => input.token,
                SignupStage::Email => input.email,
                SignupStage::Terms => input.terms,
                SignupStage::Dummy | SignupStage::Browser(_) => true,
            })
        };
        let unused = |f: &Vec<SignupStage>| {
            usize::from(input.token && !f.contains(&SignupStage::Token))
                + usize::from(input.email && !f.contains(&SignupStage::Email))
        };
        let browser = |f: &Vec<SignupStage>| {
            f.iter()
                .filter(|s| matches!(s, SignupStage::Browser(_)))
                .count()
        };
        self.flows
            .iter()
            .filter(doable)
            .min_by_key(|f| (browser(f), unused(f), f.len()))
            .map(Vec::as_slice)
    }

    /// Why no flow fits `input`, or `None` when one does. Names the one thing whose
    /// absence blocks a flow, in the order the form asks for them.
    pub fn missing(&self, input: SignupInput) -> Option<Message> {
        if self.pick(input).is_some() {
            return None;
        }
        let tries = [
            (
                SignupInput {
                    token: true,
                    ..input
                },
                "signup.need_token",
            ),
            (
                SignupInput {
                    email: true,
                    ..input
                },
                "signup.need_email",
            ),
            (
                SignupInput {
                    terms: true,
                    ..input
                },
                "signup.need_terms",
            ),
        ];
        for (more, id) in tries {
            if more != input && self.pick(more).is_some() {
                return Some(Message::new(id));
            }
        }
        let all = SignupInput {
            token: true,
            email: true,
            terms: true,
        };
        Some(if self.pick(all).is_some() {
            Message::new("signup.need_fields")
        } else {
            Message::new("signup.no_flow")
        })
    }
}

/// Where a registration stands once its first request went out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignupStep {
    /// The form. While `PendingOp::Register` is set, the request is on its way.
    Form,
    /// The server mailed a link to `address`. The registration goes on when the user opened
    /// it.
    CheckEmail { address: String },
    /// The user completes a stage on the server's page at `url` in the browser.
    Browser { url: String },
}

/// True if `methods` has an authorization server.
pub fn has_oauth(methods: &[LoginMethod]) -> bool {
    methods
        .iter()
        .any(|m| matches!(m, LoginMethod::OAuth { .. }))
}

/// Where a QR sign-in stands on the new device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrPhase {
    /// This device shows `qr` for a signed-in device to scan. `qr` is the
    /// MSC4108 payload, not an image.
    ShowingCode {
        qr: Vec<u8>,
    },
    /// The other device scanned the code and shows a two-digit check code.
    /// The user types it here.
    EnterCheckCode,
    /// This device scanned the other device's code and shows `code` for the
    /// user to type there.
    ShowCheckCode {
        code: u8,
    },
    /// The check code matched and the other device asks its user to approve
    /// this sign-in. `code` is what the user types at the approval page.
    ShowUserCode {
        code: String,
    },
    /// The check code matched. The other device finishes the sign-in.
    WaitingForOther,
    Done,
    Failed(Message),
}

/// Where linking a new device stands on this, signed-in, device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkDeviceState {
    /// This device shows `qr` for the new device to scan.
    ShowingCode {
        qr: Vec<u8>,
    },
    /// The new device scanned the code and shows a two-digit check code. The
    /// user types it here.
    EnterCheckCode,
    /// This device scanned the new device's code and shows `code` for the
    /// user to type there.
    ShowCheckCode {
        code: u8,
    },
    /// The check code matched. Waiting for the next step.
    Waiting,
    /// The user approves the new device in the browser at `url`.
    ConfirmInBrowser {
        url: String,
    },
    Done,
    Failed(Message),
}
