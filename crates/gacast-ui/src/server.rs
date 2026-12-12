//! What a sidebar icon shows and says, decided apart from how it is drawn.

use gacast_core::{Space, space_initials};

/// What fills the round icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Face {
    /// The space avatar, already masked to the rounded square of a space.
    Avatar {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    /// The first two letters of the name, from `gacast_core::space_initials`.
    Initials(String),
    /// A signed-in account: its initials on a disc in the person's own avatar color, picked
    /// by `seed` (the user id), as the Accounts card on Home has it.
    Person { initials: String, seed: String },
    /// A Material icon, for the entries that are not servers.
    Symbol(Symbol),
}

/// The Material icons the rail uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Symbol {
    /// The home server entry.
    Home,
    /// Direct messages.
    Chat,
    /// Explore.
    Explore,
    /// Add.
    Add,
    /// The servers the sidebar leaves out as empty servers.
    Servers,
}

/// A server icon: accessible name, hover tooltip and face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerIcon {
    /// The accessible name, the full space name.
    pub name: String,
    /// The hover text. Always equal to [`ServerIcon::name`].
    pub tooltip: String,
    pub face: Face,
}

/// The corner radius of a space's icon, as a part of its edge. Spaces are rounded squares and
/// people are circles, so the rail tells the two apart at a glance.
pub const SPACE_CORNER: f32 = 0.28;

/// The corner radius of a person's picture, as a part of its edge: a circle.
pub const PERSON_CORNER: f32 = 0.5;

/// The fewest pixels across a space's picture is cut at: the rail icon at its largest size,
/// so the round corners stay smooth in every layout.
pub(crate) const RAIL_PICTURE: f32 = 96.0;

/// What a space with an empty name is called.
pub const UNNAMED_SPACE: &str = "Unnamed space";

impl ServerIcon {
    pub fn from_space(space: &Space) -> Self {
        let name = if space.name.trim().is_empty() {
            UNNAMED_SPACE.to_owned()
        } else {
            space.name.clone()
        };
        let thumb = space
            .avatar
            .as_ref()
            .and_then(|a| a.thumbnail.as_ref())
            .filter(|t| {
                t.width > 0
                    && t.height > 0
                    && t.rgba.len() as u64 == u64::from(t.width) * u64::from(t.height) * 4
            });
        let face = match thumb {
            Some(t) => {
                // A small thumbnail is scaled up before its corners are cut: cut at its own
                // few pixels and drawn larger, the corners stood in steps.
                let (rgba, width, height) = crate::pictures::rounded(
                    &t.rgba,
                    (t.width, t.height),
                    (RAIL_PICTURE, RAIL_PICTURE),
                    RAIL_PICTURE * SPACE_CORNER,
                );
                Face::Avatar {
                    width,
                    height,
                    rgba,
                }
            }
            None => Face::Initials(space_initials(&space.name)),
        };
        Self {
            tooltip: name.clone(),
            name,
            face,
        }
    }
}
