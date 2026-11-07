//! The global display name and avatar of the active account, as the Account page changes them.

/// The longest display name, in characters, core sends. The spec leaves the limit to the
/// server; Synapse refuses more than 256.
pub const MAX_DISPLAY_NAME: usize = 256;

/// Why a display name cannot be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    /// Nothing but whitespace.
    Empty,
    /// Longer than [`MAX_DISPLAY_NAME`] characters.
    TooLong,
}

/// The first problem with `name` as a display name, after trimming, or `None` when it fits.
#[must_use]
pub fn display_name_problem(name: &str) -> Option<NameProblem> {
    let name = name.trim();
    if name.is_empty() {
        Some(NameProblem::Empty)
    } else if name.chars().count() > MAX_DISPLAY_NAME {
        Some(NameProblem::TooLong)
    } else {
        None
    }
}
