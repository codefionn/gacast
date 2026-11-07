//! The reactions the app offers first and knows by name.
//!
//! A reaction is drawn as its key, the emoji itself. The ones listed here also have a name in
//! the catalog, which is what a screen reader says and what the tooltip shows. A reaction with
//! any other key is named by its key.

/// One reaction the app has a name for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
    /// The emoji as it is sent: the `key` of the reaction.
    pub key: &'static str,
    /// The last part of the catalog id of its name: `reaction.emoji.<id>`.
    pub id: &'static str,
}

/// The reactions the picker offers, in its order.
pub const FREQUENT: &[Known] = &[
    Known {
        key: "👍",
        id: "thumbs_up",
    },
    Known {
        key: "👎",
        id: "thumbs_down",
    },
    Known {
        key: "❤️",
        id: "heart",
    },
    Known {
        key: "😂",
        id: "laugh",
    },
    Known {
        key: "😢",
        id: "sad",
    },
    Known {
        key: "🎉",
        id: "party",
    },
    Known {
        key: "👀",
        id: "eyes",
    },
    Known {
        key: "✅",
        id: "check",
    },
    Known {
        key: "🔥",
        id: "fire",
    },
];

/// The emoji presentation mark some clients send after a symbol and some leave out.
const EMOJI_MARK: char = '\u{FE0F}';

/// The known reaction with this key. A key with or without the emoji presentation mark is the
/// same reaction.
#[must_use]
pub fn known(key: &str) -> Option<&'static Known> {
    let plain = |s: &str| s.chars().filter(|c| *c != EMOJI_MARK).collect::<String>();
    let wanted = plain(key);
    FREQUENT.iter().find(|k| plain(k.key) == wanted)
}

/// How many letters the key of a reaction has when it is words and not an emoji: some
/// clients let people react with a few typed letters. `None` for an emoji.
#[must_use]
pub fn letters(key: &str) -> Option<usize> {
    let typed = |c: char| c.is_alphanumeric() || c.is_ascii_punctuation() || c == ' ';
    (!key.is_empty() && key.chars().all(typed)).then(|| key.chars().count())
}

#[cfg(test)]
mod tests {
    use super::{FREQUENT, known};

    #[test]
    fn a_key_matches_with_and_without_the_presentation_mark() {
        assert_eq!(known("❤").map(|k| k.id), Some("heart"));
        assert_eq!(known("❤\u{FE0F}").map(|k| k.id), Some("heart"));
        assert_eq!(known("👍").map(|k| k.id), Some("thumbs_up"));
        assert!(known("gg").is_none());
    }

    #[test]
    fn every_known_reaction_has_its_own_key_and_name() {
        for (n, a) in FREQUENT.iter().enumerate() {
            for b in &FREQUENT[n + 1..] {
                assert_ne!(a.key, b.key);
                assert_ne!(a.id, b.id);
            }
        }
    }
}
