//! Typed messages: text that core, the adapters and the app produce for the user.
//!
//! Those layers never build a sentence. They name a message by its id and hand over the
//! arguments. The UI looks the id up in the language of the window (`gacast-ui/locales`) and
//! fills the placeholders. Text that comes from outside (a server's error body, an OS error)
//! is never translated: it travels as a text argument inside a translated sentence.

use std::fmt;

/// One argument of a [`Message`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arg {
    /// Text that is shown as it is: a name, or the raw text of an external error.
    Text(String),
    /// A number. A message with a `count` argument is a plural: the UI picks `<id>.one` for 1
    /// and `<id>.other` for every other count.
    Count(u64),
    /// Another message, translated where this one is.
    Message(Box<Message>),
}

impl From<String> for Arg {
    fn from(text: String) -> Self {
        Arg::Text(text)
    }
}

impl From<&str> for Arg {
    fn from(text: &str) -> Self {
        Arg::Text(text.to_owned())
    }
}

impl From<&String> for Arg {
    fn from(text: &String) -> Self {
        Arg::Text(text.clone())
    }
}

impl From<u64> for Arg {
    fn from(count: u64) -> Self {
        Arg::Count(count)
    }
}

impl From<u32> for Arg {
    fn from(count: u32) -> Self {
        Arg::Count(u64::from(count))
    }
}

impl From<usize> for Arg {
    fn from(count: usize) -> Self {
        Arg::Count(count as u64)
    }
}

impl From<Message> for Arg {
    fn from(message: Message) -> Self {
        Arg::Message(Box::new(message))
    }
}

/// A message id with its named arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    id: &'static str,
    args: Vec<(&'static str, Arg)>,
}

impl Message {
    /// The message `id` of the message files, with no arguments yet.
    #[must_use]
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            args: Vec::new(),
        }
    }

    /// The message `id` with the raw text of an external error as its `error` argument.
    #[must_use]
    pub fn with_error(id: &'static str, error: impl fmt::Display) -> Self {
        Self::new(id).with("error", error.to_string())
    }

    /// Adds the argument `name`.
    #[must_use]
    pub fn with(mut self, name: &'static str, value: impl Into<Arg>) -> Self {
        self.args.push((name, value.into()));
        self
    }

    /// The id of the message files.
    #[must_use]
    pub fn id(&self) -> &'static str {
        self.id
    }

    /// The arguments, in the order they were added.
    #[must_use]
    pub fn args(&self) -> &[(&'static str, Arg)] {
        &self.args
    }

    /// The argument `name`.
    #[must_use]
    pub fn arg(&self, name: &str) -> Option<&Arg> {
        self.args.iter().find(|(n, _)| *n == name).map(|(_, a)| a)
    }

    /// The text of the argument `name`, if it is text.
    #[must_use]
    pub fn text_arg(&self, name: &str) -> Option<&str> {
        match self.arg(name) {
            Some(Arg::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// Whether `id` is this message's id.
    #[must_use]
    pub fn is(&self, id: &str) -> bool {
        self.id == id
    }
}

/// A literal names a message by its id, with no arguments. It is not text: a sentence here is
/// a bug, and `tests/messages.rs` in gacast-ui checks that every id exists in both files.
impl From<&'static str> for Message {
    fn from(id: &'static str) -> Self {
        Message::new(id)
    }
}

/// A message with no arguments equals its id. For tests.
impl PartialEq<&str> for Message {
    fn eq(&self, other: &&str) -> bool {
        self.args.is_empty() && self.id == *other
    }
}

impl Message {
    /// The id and the arguments, for logs and test failures. Never a sentence, and not
    /// `Display`, so a message cannot slip into formatted text untranslated.
    #[must_use]
    pub fn describe(&self) -> String {
        if self.args.is_empty() {
            return self.id.to_owned();
        }
        let args: Vec<String> = self
            .args
            .iter()
            .map(|(name, arg)| match arg {
                Arg::Text(text) => format!("{name}={text}"),
                Arg::Count(count) => format!("{name}={count}"),
                Arg::Message(message) => format!("{name}={}", message.describe()),
            })
            .collect();
        format!("{}({})", self.id, args.join(", "))
    }
}
