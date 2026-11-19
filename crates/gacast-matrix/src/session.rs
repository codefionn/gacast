use matrix_sdk::authentication::{
    matrix::MatrixSession,
    oauth::{ClientId, OAuthSession, UserSession},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::Result;

/// An opaque, serialized session. The app stores it somewhere protected (the
/// secret store or the sealed account database) and hands it back to
/// [`crate::MatrixHandle::restore`]. It holds the access token, so treat it as
/// a secret: the blob is zeroized when dropped, so a freed blob leaves no
/// token bytes behind in the heap.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionBlob(Zeroizing<String>);

impl std::fmt::Debug for SessionBlob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionBlob(..)")
    }
}

impl SessionBlob {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn from_string(s: String) -> Self {
        Self(Zeroizing::new(s))
    }

    pub fn into_string(mut self) -> String {
        // Zeroizing has no into_inner; take the String out and let the empty
        // husk zeroize itself on drop.
        std::mem::take(&mut self.0)
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    /// The homeserver URL the session was created on. `None` if the blob is
    /// not a session.
    pub fn homeserver(&self) -> Option<String> {
        StoredSession::from_blob(self).ok().map(|s| s.homeserver)
    }

    /// The SDK store directory (below the data dir) this session belongs to.
    /// `None` if the blob is not a session. The app uses it to delete the
    /// store on sign-out.
    pub fn store_name(&self) -> Option<String> {
        StoredSession::from_blob(self).ok().map(|s| s.store)
    }

    /// Counts the blobs one signed-in session made, so the app can tell
    /// which of two blobs for the same account is newer. A blob that is not a
    /// session, or an old one, reads as 0.
    pub fn generation(&self) -> u64 {
        StoredSession::from_blob(self).map_or(0, |s| s.generation)
    }
}

/// What the blob holds.
#[derive(Serialize, Deserialize)]
pub(crate) struct StoredSession {
    pub homeserver: String,
    /// Store directory name below the service data dir.
    pub store: String,
    /// Which authentication API the tokens belong to. Blobs written before
    /// OAuth existed have only a `session` field, which reads as `Matrix`.
    #[serde(flatten)]
    pub auth: StoredAuth,
    /// Whether the server speaks native sliding sync. Stored so a restore
    /// needs no request to find out.
    #[serde(default = "default_native")]
    pub native_sliding_sync: bool,
    /// Grows with every blob the signed-in session makes. A blob built before
    /// a token refresh but delivered after it has a lower number.
    #[serde(default)]
    pub generation: u64,
    /// A `Matrix` session that signed in through an identity provider (`m.login.sso`), so the
    /// account has no password to ask for. Blobs written before this was kept read as a
    /// password sign-in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sso: bool,
}

/// The tokens of a session and the API that issued them.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum StoredAuth {
    /// Signed in through the server's authorization server.
    OAuth { oauth: StoredOAuth },
    /// Password or SSO login through the Matrix client-server API.
    Matrix { session: MatrixSession },
}

/// An OAuth session: the registered client, the issuer that knows it and the
/// user's tokens.
#[derive(Serialize, Deserialize)]
pub(crate) struct StoredOAuth {
    pub client_id: String,
    pub issuer: String,
    #[serde(flatten)]
    pub user: UserSession,
}

impl StoredOAuth {
    pub fn into_session(self) -> OAuthSession {
        OAuthSession {
            client_id: ClientId::new(self.client_id),
            user: self.user,
        }
    }
}

fn default_native() -> bool {
    true
}

impl StoredSession {
    pub fn to_blob(&self) -> Result<SessionBlob> {
        Ok(SessionBlob(Zeroizing::new(serde_json::to_string(self)?)))
    }

    pub fn from_blob(blob: &SessionBlob) -> Result<Self> {
        Ok(serde_json::from_str(&blob.0)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(extra: &str) -> SessionBlob {
        SessionBlob(Zeroizing::new(format!(
            r#"{{"homeserver":"http://h/","store":"s","session":{{"user_id":"@a:h","device_id":"D","access_token":"t"}}{extra}}}"#
        )))
    }

    #[test]
    fn blob_roundtrips_and_never_prints_the_token() {
        let b = blob("");
        assert!(b.as_str().contains("\"access_token\":\"t\""));
        assert_eq!(b.as_bytes(), b.as_str().as_bytes());
        assert!(!format!("{b:?}").contains('t'));
        assert_eq!(format!("{b:?}"), "SessionBlob(..)");
        let s = b.clone().into_string();
        assert!(s.contains("\"access_token\":\"t\""));
        assert_eq!(b, blob(""));
        assert_eq!(b.homeserver().as_deref(), Some("http://h/"));
        assert_eq!(b.store_name().as_deref(), Some("s"));
    }

    #[test]
    fn a_blob_from_before_the_sign_in_was_kept_reads_as_a_password_sign_in() {
        let stored = StoredSession::from_blob(&blob("")).unwrap();
        assert!(!stored.sso);
        // A password session writes no flag either, so its blob is what it was before.
        assert!(!stored.to_blob().unwrap().as_str().contains("sso"));
    }

    #[test]
    fn an_sso_sign_in_survives_the_blob() {
        let stored = StoredSession::from_blob(&blob(r#","sso":true"#)).unwrap();
        assert!(stored.sso);
        let again = StoredSession::from_blob(&stored.to_blob().unwrap()).unwrap();
        assert!(again.sso);
    }
}
