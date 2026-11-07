use gacast_core::Message;
use matrix_sdk::ruma::api::error::ErrorKind;

/// Everything that can go wrong in the adapter. It turns into an event string
/// at the boundary, never into a panic.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Sdk(#[from] matrix_sdk::Error),
    #[error("{0}")]
    Http(#[from] matrix_sdk::HttpError),
    #[error("{0}")]
    Crypto(#[from] matrix_sdk::encryption::CryptoStoreError),
    #[error("{0}")]
    Recovery(#[from] matrix_sdk::encryption::recovery::RecoveryError),
    #[error("could not connect: {0}")]
    Build(#[from] matrix_sdk::ClientBuildError),
    #[error("sync failed: {0}")]
    Sync(#[from] matrix_sdk_ui::sync_service::Error),
    #[error("room list failed: {0}")]
    RoomList(#[from] matrix_sdk_ui::room_list_service::Error),
    #[error("timeline failed: {0}")]
    Timeline(#[from] matrix_sdk_ui::timeline::Error),
    #[error("invalid id: {0}")]
    Id(#[from] gacast_core::IdError),
    #[error("storage error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid session data: {0}")]
    Session(#[from] serde_json::Error),
    #[error("{0}")]
    OAuth(#[from] matrix_sdk::authentication::oauth::OAuthError),
    #[error("{0}")]
    OAuthDiscovery(#[from] matrix_sdk::authentication::oauth::error::OAuthDiscoveryError),
    /// The user stopped the browser or device flow. Not shown.
    #[error("sign-in cancelled")]
    Cancelled,
    /// A message of gacast's own. External text rides inside it as an argument.
    #[error("{}", .0.describe())]
    Other(Message),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// An error with a message of the message files: a literal id, or a [`Message`] with
    /// arguments.
    pub(crate) fn other(msg: impl Into<Message>) -> Self {
        Self::Other(msg.into())
    }

    /// An error that has only the raw text of something outside gacast (an SDK or OS error).
    pub(crate) fn external(text: impl std::fmt::Display) -> Self {
        Self::Other(Message::with_error("err.external", text))
    }

    /// Whether the server refused with M_FORBIDDEN (no power, not allowed).
    #[must_use]
    pub fn is_forbidden(&self) -> bool {
        let kind = match self {
            Self::Sdk(e) => e.client_api_error_kind(),
            Self::Http(e) => e.client_api_error_kind(),
            _ => None,
        };
        matches!(kind, Some(ErrorKind::Forbidden))
    }

    /// A message for the user. Known server answers get their own message.
    #[must_use]
    pub fn user_message(&self) -> Message {
        self.message(false)
    }

    /// Like [`Error::user_message`], but a refusal means bad credentials.
    #[must_use]
    pub fn auth_message(&self) -> Message {
        self.message(true)
    }

    fn message(&self, auth: bool) -> Message {
        let kind = match self {
            Self::Cancelled => return Message::new("err.cancelled"),
            Self::Other(message) => return message.clone(),
            Self::Sdk(e) => e.client_api_error_kind(),
            Self::Http(e) => e.client_api_error_kind(),
            _ => None,
        };
        match kind {
            Some(ErrorKind::Forbidden) if auth => Message::new("err.bad_credentials"),
            Some(ErrorKind::Forbidden) => Message::new("err.forbidden"),
            Some(ErrorKind::UserInUse) => Message::new("err.user_in_use"),
            Some(ErrorKind::InvalidUsername) => Message::new("err.invalid_username"),
            Some(ErrorKind::RoomInUse) => Message::new("err.room_in_use"),
            Some(ErrorKind::LimitExceeded(_)) => Message::new("err.rate_limited"),
            _ => match self {
                Self::Build(e) => Message::with_error("err.connect", e),
                Self::Sync(e) => Message::with_error("err.sync", e),
                Self::RoomList(e) => Message::with_error("err.room_list", e),
                Self::Timeline(e) => Message::with_error("err.timeline", e),
                Self::Id(e) => Message::with_error("err.id", e),
                Self::Io(e) => Message::with_error("err.storage", e),
                Self::Session(e) => Message::with_error("err.session_data", e),
                Self::Sdk(e) => Message::with_error("err.external", e),
                Self::Http(e) => Message::with_error("err.external", e),
                Self::Crypto(e) => Message::with_error("err.external", e),
                Self::Recovery(e) => Message::with_error("err.external", e),
                Self::OAuth(e) => Message::with_error("err.external", e),
                Self::OAuthDiscovery(e) => Message::with_error("err.external", e),
                Self::Cancelled | Self::Other(_) => unreachable!("returned above"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use matrix_sdk::ruma::api::{
        client::uiaa::UiaaResponse,
        error::{ErrorBody, ErrorKind, FromHttpResponseError, StandardErrorBody},
    };

    use super::*;

    fn http(status: u16, kind: ErrorKind) -> matrix_sdk::HttpError {
        let body = ErrorBody::Standard(StandardErrorBody::new(kind, "x".into()));
        let e = matrix_sdk::ruma::api::error::Error::new(
            matrix_sdk::reqwest::StatusCode::from_u16(status).unwrap(),
            body,
        );
        matrix_sdk::HttpError::Api(Box::new(FromHttpResponseError::Server(
            UiaaResponse::MatrixError(e),
        )))
    }

    #[test]
    fn m_forbidden_is_forbidden_on_the_http_path() {
        assert!(Error::Http(http(403, ErrorKind::Forbidden)).is_forbidden());
    }

    #[test]
    fn m_forbidden_is_forbidden_on_the_sdk_path() {
        let sdk = matrix_sdk::Error::Http(Box::new(http(403, ErrorKind::Forbidden)));
        assert!(Error::Sdk(sdk).is_forbidden());
    }

    // A 403 status alone, or other kinds, are not the M_FORBIDDEN kind.
    #[test]
    fn other_kinds_and_other_variants_are_not_forbidden() {
        assert!(!Error::Http(http(500, ErrorKind::Unknown)).is_forbidden());
        assert!(!Error::Http(http(400, ErrorKind::Unrecognized)).is_forbidden());
        let sdk = matrix_sdk::Error::Http(Box::new(http(500, ErrorKind::Unknown)));
        assert!(!Error::Sdk(sdk).is_forbidden());
        assert!(!Error::other("M_FORBIDDEN").is_forbidden());
    }
}
