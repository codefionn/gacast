//! The 64 emoji of emoji verification, in the order of the Matrix spec: the English name the
//! spec gives and the emoji itself.
//!
//! The other side sends both. The table says which names have a translation in the catalog,
//! and it has the emoji for a name that came without one.

/// Name and emoji, in the order of the spec.
pub const EMOJI: &[(&str, &str)] = &[
    ("Dog", "\u{1F436}"),
    ("Cat", "\u{1F431}"),
    ("Lion", "\u{1F981}"),
    ("Horse", "\u{1F40E}"),
    ("Unicorn", "\u{1F984}"),
    ("Pig", "\u{1F437}"),
    ("Elephant", "\u{1F418}"),
    ("Rabbit", "\u{1F430}"),
    ("Panda", "\u{1F43C}"),
    ("Rooster", "\u{1F413}"),
    ("Penguin", "\u{1F427}"),
    ("Turtle", "\u{1F422}"),
    ("Fish", "\u{1F41F}"),
    ("Octopus", "\u{1F419}"),
    ("Butterfly", "\u{1F98B}"),
    ("Flower", "\u{1F337}"),
    ("Tree", "\u{1F333}"),
    ("Cactus", "\u{1F335}"),
    ("Mushroom", "\u{1F344}"),
    ("Globe", "\u{1F30F}"),
    ("Moon", "\u{1F319}"),
    ("Cloud", "\u{2601}\u{FE0F}"),
    ("Fire", "\u{1F525}"),
    ("Banana", "\u{1F34C}"),
    ("Apple", "\u{1F34E}"),
    ("Strawberry", "\u{1F353}"),
    ("Corn", "\u{1F33D}"),
    ("Pizza", "\u{1F355}"),
    ("Cake", "\u{1F382}"),
    ("Heart", "\u{2764}\u{FE0F}"),
    ("Smiley", "\u{1F600}"),
    ("Robot", "\u{1F916}"),
    ("Hat", "\u{1F3A9}"),
    ("Glasses", "\u{1F453}"),
    ("Spanner", "\u{1F527}"),
    ("Santa", "\u{1F385}"),
    ("Thumbs Up", "\u{1F44D}"),
    ("Umbrella", "\u{2602}\u{FE0F}"),
    ("Hourglass", "\u{231B}"),
    ("Clock", "\u{23F0}"),
    ("Gift", "\u{1F381}"),
    ("Light Bulb", "\u{1F4A1}"),
    ("Book", "\u{1F4D5}"),
    ("Pencil", "\u{270F}\u{FE0F}"),
    ("Paperclip", "\u{1F4CE}"),
    ("Scissors", "\u{2702}\u{FE0F}"),
    ("Lock", "\u{1F512}"),
    ("Key", "\u{1F511}"),
    ("Hammer", "\u{1F528}"),
    ("Telephone", "\u{260E}\u{FE0F}"),
    ("Flag", "\u{1F3C1}"),
    ("Train", "\u{1F682}"),
    ("Bicycle", "\u{1F6B2}"),
    ("Aeroplane", "\u{2708}\u{FE0F}"),
    ("Rocket", "\u{1F680}"),
    ("Trophy", "\u{1F3C6}"),
    ("Ball", "\u{26BD}"),
    ("Guitar", "\u{1F3B8}"),
    ("Trumpet", "\u{1F3BA}"),
    ("Bell", "\u{1F514}"),
    ("Anchor", "\u{2693}"),
    ("Headphones", "\u{1F3A7}"),
    ("Folder", "\u{1F4C1}"),
    ("Pin", "\u{1F4CC}"),
];

/// Whether the spec has an emoji called `name`.
#[must_use]
pub fn listed(name: &str) -> bool {
    EMOJI.iter().any(|(n, _)| *n == name)
}

/// The emoji called `name`, when the spec has one.
#[must_use]
pub fn symbol(name: &str) -> Option<&'static str> {
    EMOJI.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
}

#[cfg(test)]
mod tests {
    use super::{EMOJI, symbol};

    #[test]
    fn every_name_and_every_emoji_is_listed_once() {
        let mut names: Vec<_> = EMOJI.iter().map(|e| e.0).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), EMOJI.len());
        let mut symbols: Vec<_> = EMOJI.iter().map(|e| e.1).collect();
        symbols.sort_unstable();
        symbols.dedup();
        assert_eq!(symbols.len(), EMOJI.len());
        assert_eq!(EMOJI.len(), 64);
    }

    #[test]
    fn a_name_finds_its_emoji() {
        assert_eq!(symbol("Dog"), Some("\u{1F436}"));
        assert_eq!(symbol("Wolf"), None);
    }
}
