use std::fmt;

/// An id string did not start with the expected sigil.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdError {
    pub expected: char,
    pub got: String,
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "id must start with '{}', got {:?}",
            self.expected, self.got
        )
    }
}

impl std::error::Error for IdError {}

macro_rules! id_type {
    ($(#[$m:meta])* $name:ident, $sigil:literal) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Checks the leading sigil and a non-empty body.
            pub fn new(s: impl Into<String>) -> Result<Self, IdError> {
                let s = s.into();
                if s.len() > 1 && s.starts_with($sigil) {
                    Ok(Self(s))
                } else {
                    Err(IdError { expected: $sigil, got: s })
                }
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = IdError;
            fn try_from(s: String) -> Result<Self, IdError> {
                Self::new(s)
            }
        }

        impl TryFrom<&str> for $name {
            type Error = IdError;
            fn try_from(s: &str) -> Result<Self, IdError> {
                Self::new(s)
            }
        }
    };
}

id_type!(
    /// A Matrix user id, `@name:server`.
    UserId, '@'
);
id_type!(
    /// A Matrix room or space id, `!id:server`.
    RoomId, '!'
);
id_type!(
    /// A Matrix event id, `$id`.
    EventId, '$'
);
id_type!(
    /// The user id of a signed-in account.
    AccountId, '@'
);

impl From<UserId> for AccountId {
    fn from(u: UserId) -> Self {
        Self(u.0)
    }
}

impl From<AccountId> for UserId {
    fn from(a: AccountId) -> Self {
        Self(a.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_right_sigil() {
        assert_eq!(UserId::new("@a:x").unwrap().as_str(), "@a:x");
        assert!(RoomId::new("!r:x").is_ok());
        assert!(EventId::new("$e").is_ok());
        assert!(AccountId::new("@a:x").is_ok());
    }

    #[test]
    fn rejects_wrong_or_empty() {
        assert!(UserId::new("a:x").is_err());
        assert!(RoomId::new("@a:x").is_err());
        assert!(EventId::new("!x").is_err());
        assert!(UserId::new("@").is_err());
        assert!(RoomId::new("").is_err());
        let e = RoomId::try_from("nope").unwrap_err();
        assert_eq!(e.expected, '!');
    }

    #[test]
    fn account_user_conversion() {
        let u = UserId::new("@a:x").unwrap();
        let a: AccountId = u.clone().into();
        assert_eq!(UserId::from(a), u);
    }
}
