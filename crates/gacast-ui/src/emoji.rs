//! The emoji the picker offers: a few hundred common ones in groups, each with the English
//! words the search matches. The words are data for the search, not text the window shows:
//! a cell shows the emoji itself, which is also its accessible name.

/// One emoji of the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Emoji {
    /// The emoji as it is typed into a message or sent as a reaction.
    pub glyph: &'static str,
    /// Words the search matches, separated by spaces.
    pub words: &'static str,
}

/// A named run of emoji.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    /// The last part of the catalog id of the group's title: `emoji.group.<id>`.
    pub id: &'static str,
    pub emoji: &'static [Emoji],
}

/// The reactions offered first on a message.
pub const QUICK: [&str; 6] = ["👍", "❤️", "😂", "🎉", "😮", "😢"];

/// Every group, in the order the picker shows them.
pub const GROUPS: &[Group] = &[
    Group {
        id: "smileys",
        emoji: &[
            Emoji {
                glyph: "😀",
                words: "grinning smile happy",
            },
            Emoji {
                glyph: "😃",
                words: "smiley smile happy",
            },
            Emoji {
                glyph: "😄",
                words: "smile happy laugh",
            },
            Emoji {
                glyph: "😁",
                words: "beaming grin smile",
            },
            Emoji {
                glyph: "😆",
                words: "laughing laugh haha",
            },
            Emoji {
                glyph: "😅",
                words: "sweat smile relief",
            },
            Emoji {
                glyph: "🤣",
                words: "rofl rolling laugh",
            },
            Emoji {
                glyph: "😂",
                words: "joy tears laugh",
            },
            Emoji {
                glyph: "🙂",
                words: "slight smile",
            },
            Emoji {
                glyph: "🙃",
                words: "upside down",
            },
            Emoji {
                glyph: "😉",
                words: "wink",
            },
            Emoji {
                glyph: "😊",
                words: "blush smile",
            },
            Emoji {
                glyph: "😇",
                words: "angel innocent halo",
            },
            Emoji {
                glyph: "🥰",
                words: "hearts love smile",
            },
            Emoji {
                glyph: "😍",
                words: "heart eyes love",
            },
            Emoji {
                glyph: "🤩",
                words: "star struck wow",
            },
            Emoji {
                glyph: "😘",
                words: "kiss blow",
            },
            Emoji {
                glyph: "😋",
                words: "yum tasty",
            },
            Emoji {
                glyph: "😛",
                words: "tongue",
            },
            Emoji {
                glyph: "😜",
                words: "wink tongue",
            },
            Emoji {
                glyph: "🤪",
                words: "zany crazy",
            },
            Emoji {
                glyph: "🤗",
                words: "hug hugging",
            },
            Emoji {
                glyph: "🤭",
                words: "oops giggle",
            },
            Emoji {
                glyph: "🤫",
                words: "shush quiet",
            },
            Emoji {
                glyph: "🤔",
                words: "thinking think hmm",
            },
            Emoji {
                glyph: "🤐",
                words: "zipper mouth secret",
            },
            Emoji {
                glyph: "😐",
                words: "neutral",
            },
            Emoji {
                glyph: "😑",
                words: "expressionless",
            },
            Emoji {
                glyph: "😶",
                words: "no mouth silent",
            },
            Emoji {
                glyph: "😏",
                words: "smirk",
            },
            Emoji {
                glyph: "😒",
                words: "unamused",
            },
            Emoji {
                glyph: "🙄",
                words: "eye roll",
            },
            Emoji {
                glyph: "😬",
                words: "grimace",
            },
            Emoji {
                glyph: "😌",
                words: "relieved",
            },
            Emoji {
                glyph: "😔",
                words: "pensive sad",
            },
            Emoji {
                glyph: "😪",
                words: "sleepy",
            },
            Emoji {
                glyph: "😴",
                words: "sleeping sleep zzz",
            },
            Emoji {
                glyph: "😷",
                words: "mask sick",
            },
            Emoji {
                glyph: "🤒",
                words: "thermometer sick fever",
            },
            Emoji {
                glyph: "🤕",
                words: "bandage hurt",
            },
            Emoji {
                glyph: "🤢",
                words: "nauseated sick",
            },
            Emoji {
                glyph: "🤮",
                words: "vomit sick",
            },
            Emoji {
                glyph: "🥵",
                words: "hot",
            },
            Emoji {
                glyph: "🥶",
                words: "cold freezing",
            },
            Emoji {
                glyph: "😵",
                words: "dizzy",
            },
            Emoji {
                glyph: "🤯",
                words: "mind blown exploding",
            },
            Emoji {
                glyph: "🤠",
                words: "cowboy",
            },
            Emoji {
                glyph: "🥳",
                words: "party celebrate",
            },
            Emoji {
                glyph: "😎",
                words: "cool sunglasses",
            },
            Emoji {
                glyph: "🤓",
                words: "nerd glasses",
            },
            Emoji {
                glyph: "🧐",
                words: "monocle",
            },
            Emoji {
                glyph: "😕",
                words: "confused",
            },
            Emoji {
                glyph: "😟",
                words: "worried",
            },
            Emoji {
                glyph: "🙁",
                words: "frown sad",
            },
            Emoji {
                glyph: "😮",
                words: "open mouth wow",
            },
            Emoji {
                glyph: "😯",
                words: "hushed surprised",
            },
            Emoji {
                glyph: "😲",
                words: "astonished shocked",
            },
            Emoji {
                glyph: "😳",
                words: "flushed",
            },
            Emoji {
                glyph: "🥺",
                words: "pleading please",
            },
            Emoji {
                glyph: "😦",
                words: "frowning",
            },
            Emoji {
                glyph: "😨",
                words: "fearful scared",
            },
            Emoji {
                glyph: "😰",
                words: "anxious sweat",
            },
            Emoji {
                glyph: "😥",
                words: "sad relieved",
            },
            Emoji {
                glyph: "😢",
                words: "cry sad tear",
            },
            Emoji {
                glyph: "😭",
                words: "sob crying",
            },
            Emoji {
                glyph: "😱",
                words: "scream",
            },
            Emoji {
                glyph: "😖",
                words: "confounded",
            },
            Emoji {
                glyph: "😣",
                words: "persevere",
            },
            Emoji {
                glyph: "😞",
                words: "disappointed",
            },
            Emoji {
                glyph: "😓",
                words: "downcast sweat",
            },
            Emoji {
                glyph: "😩",
                words: "weary",
            },
            Emoji {
                glyph: "😫",
                words: "tired",
            },
            Emoji {
                glyph: "🥱",
                words: "yawn tired",
            },
            Emoji {
                glyph: "😤",
                words: "triumph huff",
            },
            Emoji {
                glyph: "😡",
                words: "rage angry",
            },
            Emoji {
                glyph: "😠",
                words: "angry mad",
            },
            Emoji {
                glyph: "🤬",
                words: "cursing swear",
            },
            Emoji {
                glyph: "😈",
                words: "devil smile",
            },
            Emoji {
                glyph: "💀",
                words: "skull dead",
            },
            Emoji {
                glyph: "💩",
                words: "poop",
            },
            Emoji {
                glyph: "🤡",
                words: "clown",
            },
            Emoji {
                glyph: "👻",
                words: "ghost",
            },
            Emoji {
                glyph: "👽",
                words: "alien",
            },
            Emoji {
                glyph: "🤖",
                words: "robot bot",
            },
        ],
    },
    Group {
        id: "people",
        emoji: &[
            Emoji {
                glyph: "👋",
                words: "wave hello bye",
            },
            Emoji {
                glyph: "🤚",
                words: "raised back hand",
            },
            Emoji {
                glyph: "✋",
                words: "hand stop high five",
            },
            Emoji {
                glyph: "🖖",
                words: "vulcan spock",
            },
            Emoji {
                glyph: "👌",
                words: "ok okay",
            },
            Emoji {
                glyph: "🤏",
                words: "pinch small",
            },
            Emoji {
                glyph: "✌️",
                words: "victory peace",
            },
            Emoji {
                glyph: "🤞",
                words: "fingers crossed luck",
            },
            Emoji {
                glyph: "🤟",
                words: "love you",
            },
            Emoji {
                glyph: "🤘",
                words: "rock horns",
            },
            Emoji {
                glyph: "🤙",
                words: "call me",
            },
            Emoji {
                glyph: "👈",
                words: "point left",
            },
            Emoji {
                glyph: "👉",
                words: "point right",
            },
            Emoji {
                glyph: "👆",
                words: "point up",
            },
            Emoji {
                glyph: "👇",
                words: "point down",
            },
            Emoji {
                glyph: "👍",
                words: "thumbs up yes like +1",
            },
            Emoji {
                glyph: "👎",
                words: "thumbs down no dislike -1",
            },
            Emoji {
                glyph: "✊",
                words: "fist",
            },
            Emoji {
                glyph: "👊",
                words: "punch fist bump",
            },
            Emoji {
                glyph: "👏",
                words: "clap applause",
            },
            Emoji {
                glyph: "🙌",
                words: "raised hands hooray",
            },
            Emoji {
                glyph: "👐",
                words: "open hands",
            },
            Emoji {
                glyph: "🤝",
                words: "handshake deal",
            },
            Emoji {
                glyph: "🙏",
                words: "pray thanks please",
            },
            Emoji {
                glyph: "✍️",
                words: "writing",
            },
            Emoji {
                glyph: "💪",
                words: "muscle strong",
            },
            Emoji {
                glyph: "👀",
                words: "eyes look",
            },
            Emoji {
                glyph: "👁️",
                words: "eye",
            },
            Emoji {
                glyph: "🧠",
                words: "brain",
            },
            Emoji {
                glyph: "👶",
                words: "baby",
            },
            Emoji {
                glyph: "🧑",
                words: "person",
            },
            Emoji {
                glyph: "👨",
                words: "man",
            },
            Emoji {
                glyph: "👩",
                words: "woman",
            },
            Emoji {
                glyph: "🧓",
                words: "older person",
            },
            Emoji {
                glyph: "🤷",
                words: "shrug",
            },
            Emoji {
                glyph: "🤦",
                words: "facepalm",
            },
            Emoji {
                glyph: "🙋",
                words: "raising hand",
            },
            Emoji {
                glyph: "🙅",
                words: "no gesture",
            },
            Emoji {
                glyph: "🙆",
                words: "ok gesture",
            },
            Emoji {
                glyph: "💁",
                words: "info tipping hand",
            },
            Emoji {
                glyph: "🧑‍💻",
                words: "technologist coder developer",
            },
            Emoji {
                glyph: "🕵️",
                words: "detective",
            },
            Emoji {
                glyph: "🧑‍🚀",
                words: "astronaut",
            },
            Emoji {
                glyph: "🥷",
                words: "ninja",
            },
            Emoji {
                glyph: "👑",
                words: "crown",
            },
        ],
    },
    Group {
        id: "nature",
        emoji: &[
            Emoji {
                glyph: "🐶",
                words: "dog",
            },
            Emoji {
                glyph: "🐱",
                words: "cat",
            },
            Emoji {
                glyph: "🐭",
                words: "mouse",
            },
            Emoji {
                glyph: "🐹",
                words: "hamster",
            },
            Emoji {
                glyph: "🐰",
                words: "rabbit bunny",
            },
            Emoji {
                glyph: "🦊",
                words: "fox",
            },
            Emoji {
                glyph: "🐻",
                words: "bear",
            },
            Emoji {
                glyph: "🐼",
                words: "panda",
            },
            Emoji {
                glyph: "🐨",
                words: "koala",
            },
            Emoji {
                glyph: "🐯",
                words: "tiger",
            },
            Emoji {
                glyph: "🦁",
                words: "lion",
            },
            Emoji {
                glyph: "🐮",
                words: "cow",
            },
            Emoji {
                glyph: "🐷",
                words: "pig",
            },
            Emoji {
                glyph: "🐸",
                words: "frog",
            },
            Emoji {
                glyph: "🐵",
                words: "monkey",
            },
            Emoji {
                glyph: "🙈",
                words: "see no evil monkey",
            },
            Emoji {
                glyph: "🙉",
                words: "hear no evil monkey",
            },
            Emoji {
                glyph: "🙊",
                words: "speak no evil monkey",
            },
            Emoji {
                glyph: "🐔",
                words: "chicken",
            },
            Emoji {
                glyph: "🐧",
                words: "penguin",
            },
            Emoji {
                glyph: "🐦",
                words: "bird",
            },
            Emoji {
                glyph: "🦆",
                words: "duck",
            },
            Emoji {
                glyph: "🦉",
                words: "owl",
            },
            Emoji {
                glyph: "🐴",
                words: "horse",
            },
            Emoji {
                glyph: "🦄",
                words: "unicorn",
            },
            Emoji {
                glyph: "🐝",
                words: "bee",
            },
            Emoji {
                glyph: "🦋",
                words: "butterfly",
            },
            Emoji {
                glyph: "🐌",
                words: "snail",
            },
            Emoji {
                glyph: "🐞",
                words: "ladybug bug",
            },
            Emoji {
                glyph: "🐢",
                words: "turtle",
            },
            Emoji {
                glyph: "🐍",
                words: "snake",
            },
            Emoji {
                glyph: "🐙",
                words: "octopus",
            },
            Emoji {
                glyph: "🐬",
                words: "dolphin",
            },
            Emoji {
                glyph: "🐳",
                words: "whale",
            },
            Emoji {
                glyph: "🦀",
                words: "crab rust",
            },
            Emoji {
                glyph: "🌵",
                words: "cactus",
            },
            Emoji {
                glyph: "🌲",
                words: "evergreen tree",
            },
            Emoji {
                glyph: "🌳",
                words: "tree",
            },
            Emoji {
                glyph: "🌴",
                words: "palm",
            },
            Emoji {
                glyph: "🌱",
                words: "seedling sprout",
            },
            Emoji {
                glyph: "🍀",
                words: "clover luck",
            },
            Emoji {
                glyph: "🌸",
                words: "blossom flower",
            },
            Emoji {
                glyph: "🌹",
                words: "rose flower",
            },
            Emoji {
                glyph: "🌻",
                words: "sunflower",
            },
            Emoji {
                glyph: "🌍",
                words: "earth globe world",
            },
            Emoji {
                glyph: "🌙",
                words: "moon",
            },
            Emoji {
                glyph: "⭐",
                words: "star",
            },
            Emoji {
                glyph: "🌟",
                words: "glowing star",
            },
            Emoji {
                glyph: "✨",
                words: "sparkles",
            },
            Emoji {
                glyph: "⚡",
                words: "lightning zap",
            },
            Emoji {
                glyph: "🔥",
                words: "fire hot lit",
            },
            Emoji {
                glyph: "🌈",
                words: "rainbow",
            },
            Emoji {
                glyph: "☀️",
                words: "sun",
            },
            Emoji {
                glyph: "⛅",
                words: "cloud sun",
            },
            Emoji {
                glyph: "☁️",
                words: "cloud",
            },
            Emoji {
                glyph: "🌧️",
                words: "rain",
            },
            Emoji {
                glyph: "❄️",
                words: "snow snowflake",
            },
            Emoji {
                glyph: "💧",
                words: "droplet water",
            },
            Emoji {
                glyph: "🌊",
                words: "wave ocean",
            },
        ],
    },
    Group {
        id: "food",
        emoji: &[
            Emoji {
                glyph: "🍎",
                words: "apple",
            },
            Emoji {
                glyph: "🍌",
                words: "banana",
            },
            Emoji {
                glyph: "🍇",
                words: "grapes",
            },
            Emoji {
                glyph: "🍓",
                words: "strawberry",
            },
            Emoji {
                glyph: "🍒",
                words: "cherries",
            },
            Emoji {
                glyph: "🍑",
                words: "peach",
            },
            Emoji {
                glyph: "🍍",
                words: "pineapple",
            },
            Emoji {
                glyph: "🥑",
                words: "avocado",
            },
            Emoji {
                glyph: "🍅",
                words: "tomato",
            },
            Emoji {
                glyph: "🥕",
                words: "carrot",
            },
            Emoji {
                glyph: "🌽",
                words: "corn",
            },
            Emoji {
                glyph: "🥔",
                words: "potato",
            },
            Emoji {
                glyph: "🍞",
                words: "bread",
            },
            Emoji {
                glyph: "🥐",
                words: "croissant",
            },
            Emoji {
                glyph: "🧀",
                words: "cheese",
            },
            Emoji {
                glyph: "🍳",
                words: "egg cooking",
            },
            Emoji {
                glyph: "🥓",
                words: "bacon",
            },
            Emoji {
                glyph: "🍔",
                words: "burger hamburger",
            },
            Emoji {
                glyph: "🍟",
                words: "fries",
            },
            Emoji {
                glyph: "🍕",
                words: "pizza",
            },
            Emoji {
                glyph: "🌭",
                words: "hot dog",
            },
            Emoji {
                glyph: "🌮",
                words: "taco",
            },
            Emoji {
                glyph: "🍣",
                words: "sushi",
            },
            Emoji {
                glyph: "🍜",
                words: "ramen noodles",
            },
            Emoji {
                glyph: "🍝",
                words: "spaghetti pasta",
            },
            Emoji {
                glyph: "🍦",
                words: "ice cream",
            },
            Emoji {
                glyph: "🍩",
                words: "donut",
            },
            Emoji {
                glyph: "🍪",
                words: "cookie",
            },
            Emoji {
                glyph: "🎂",
                words: "birthday cake",
            },
            Emoji {
                glyph: "🍰",
                words: "cake",
            },
            Emoji {
                glyph: "🍫",
                words: "chocolate",
            },
            Emoji {
                glyph: "🍿",
                words: "popcorn",
            },
            Emoji {
                glyph: "☕",
                words: "coffee",
            },
            Emoji {
                glyph: "🍵",
                words: "tea",
            },
            Emoji {
                glyph: "🥤",
                words: "cup soda",
            },
            Emoji {
                glyph: "🍺",
                words: "beer",
            },
            Emoji {
                glyph: "🍻",
                words: "cheers beers",
            },
            Emoji {
                glyph: "🥂",
                words: "clink toast",
            },
            Emoji {
                glyph: "🍷",
                words: "wine",
            },
            Emoji {
                glyph: "🍸",
                words: "cocktail",
            },
        ],
    },
    Group {
        id: "activities",
        emoji: &[
            Emoji {
                glyph: "⚽",
                words: "soccer football",
            },
            Emoji {
                glyph: "🏀",
                words: "basketball",
            },
            Emoji {
                glyph: "🏈",
                words: "american football",
            },
            Emoji {
                glyph: "⚾",
                words: "baseball",
            },
            Emoji {
                glyph: "🎾",
                words: "tennis",
            },
            Emoji {
                glyph: "🏐",
                words: "volleyball",
            },
            Emoji {
                glyph: "🎱",
                words: "pool billiards",
            },
            Emoji {
                glyph: "🏓",
                words: "ping pong",
            },
            Emoji {
                glyph: "🎯",
                words: "dart target bullseye",
            },
            Emoji {
                glyph: "🎮",
                words: "game controller video",
            },
            Emoji {
                glyph: "🎲",
                words: "dice",
            },
            Emoji {
                glyph: "🧩",
                words: "puzzle",
            },
            Emoji {
                glyph: "♟️",
                words: "chess pawn",
            },
            Emoji {
                glyph: "🎨",
                words: "art palette",
            },
            Emoji {
                glyph: "🎬",
                words: "clapper movie",
            },
            Emoji {
                glyph: "🎤",
                words: "microphone sing",
            },
            Emoji {
                glyph: "🎧",
                words: "headphones",
            },
            Emoji {
                glyph: "🎵",
                words: "music note",
            },
            Emoji {
                glyph: "🎶",
                words: "music notes",
            },
            Emoji {
                glyph: "🎸",
                words: "guitar",
            },
            Emoji {
                glyph: "🎹",
                words: "piano keyboard",
            },
            Emoji {
                glyph: "🥁",
                words: "drum",
            },
            Emoji {
                glyph: "🏆",
                words: "trophy win",
            },
            Emoji {
                glyph: "🥇",
                words: "gold medal first",
            },
            Emoji {
                glyph: "🎉",
                words: "tada party popper celebrate",
            },
            Emoji {
                glyph: "🎊",
                words: "confetti",
            },
            Emoji {
                glyph: "🎁",
                words: "gift present",
            },
            Emoji {
                glyph: "🎈",
                words: "balloon",
            },
        ],
    },
    Group {
        id: "travel",
        emoji: &[
            Emoji {
                glyph: "🚗",
                words: "car",
            },
            Emoji {
                glyph: "🚕",
                words: "taxi",
            },
            Emoji {
                glyph: "🚌",
                words: "bus",
            },
            Emoji {
                glyph: "🚲",
                words: "bike bicycle",
            },
            Emoji {
                glyph: "🚂",
                words: "train locomotive",
            },
            Emoji {
                glyph: "✈️",
                words: "airplane plane",
            },
            Emoji {
                glyph: "🚀",
                words: "rocket launch ship",
            },
            Emoji {
                glyph: "🛸",
                words: "ufo",
            },
            Emoji {
                glyph: "⛵",
                words: "sailboat",
            },
            Emoji {
                glyph: "🚢",
                words: "ship",
            },
            Emoji {
                glyph: "🏠",
                words: "house home",
            },
            Emoji {
                glyph: "🏢",
                words: "office building",
            },
            Emoji {
                glyph: "🏥",
                words: "hospital",
            },
            Emoji {
                glyph: "🏫",
                words: "school",
            },
            Emoji {
                glyph: "🗽",
                words: "liberty",
            },
            Emoji {
                glyph: "🗼",
                words: "tower",
            },
            Emoji {
                glyph: "🏔️",
                words: "mountain",
            },
            Emoji {
                glyph: "🏖️",
                words: "beach",
            },
            Emoji {
                glyph: "🗺️",
                words: "map",
            },
            Emoji {
                glyph: "🧭",
                words: "compass",
            },
        ],
    },
    Group {
        id: "objects",
        emoji: &[
            Emoji {
                glyph: "⌚",
                words: "watch",
            },
            Emoji {
                glyph: "📱",
                words: "phone mobile",
            },
            Emoji {
                glyph: "💻",
                words: "laptop computer",
            },
            Emoji {
                glyph: "⌨️",
                words: "keyboard",
            },
            Emoji {
                glyph: "🖥️",
                words: "desktop computer",
            },
            Emoji {
                glyph: "🖨️",
                words: "printer",
            },
            Emoji {
                glyph: "💾",
                words: "floppy save",
            },
            Emoji {
                glyph: "📷",
                words: "camera",
            },
            Emoji {
                glyph: "🎥",
                words: "movie camera",
            },
            Emoji {
                glyph: "📺",
                words: "tv television",
            },
            Emoji {
                glyph: "🔋",
                words: "battery",
            },
            Emoji {
                glyph: "🔌",
                words: "plug",
            },
            Emoji {
                glyph: "💡",
                words: "bulb idea light",
            },
            Emoji {
                glyph: "🔦",
                words: "flashlight",
            },
            Emoji {
                glyph: "📚",
                words: "books",
            },
            Emoji {
                glyph: "📖",
                words: "book open",
            },
            Emoji {
                glyph: "📝",
                words: "memo note",
            },
            Emoji {
                glyph: "✏️",
                words: "pencil",
            },
            Emoji {
                glyph: "📌",
                words: "pin pushpin",
            },
            Emoji {
                glyph: "📎",
                words: "paperclip attach",
            },
            Emoji {
                glyph: "🔗",
                words: "link",
            },
            Emoji {
                glyph: "✂️",
                words: "scissors",
            },
            Emoji {
                glyph: "🔒",
                words: "lock locked",
            },
            Emoji {
                glyph: "🔓",
                words: "unlock",
            },
            Emoji {
                glyph: "🔑",
                words: "key",
            },
            Emoji {
                glyph: "🔨",
                words: "hammer",
            },
            Emoji {
                glyph: "🛠️",
                words: "tools",
            },
            Emoji {
                glyph: "⚙️",
                words: "gear settings",
            },
            Emoji {
                glyph: "🧪",
                words: "test tube",
            },
            Emoji {
                glyph: "🔬",
                words: "microscope",
            },
            Emoji {
                glyph: "💊",
                words: "pill",
            },
            Emoji {
                glyph: "📦",
                words: "package box",
            },
            Emoji {
                glyph: "📫",
                words: "mailbox",
            },
            Emoji {
                glyph: "📅",
                words: "calendar",
            },
            Emoji {
                glyph: "📈",
                words: "chart up",
            },
            Emoji {
                glyph: "📉",
                words: "chart down",
            },
            Emoji {
                glyph: "🗑️",
                words: "trash bin",
            },
            Emoji {
                glyph: "⏰",
                words: "alarm clock",
            },
            Emoji {
                glyph: "⏳",
                words: "hourglass",
            },
            Emoji {
                glyph: "💰",
                words: "money bag",
            },
            Emoji {
                glyph: "💳",
                words: "credit card",
            },
            Emoji {
                glyph: "🔔",
                words: "bell notification",
            },
            Emoji {
                glyph: "📣",
                words: "megaphone",
            },
        ],
    },
    Group {
        id: "symbols",
        emoji: &[
            Emoji {
                glyph: "❤️",
                words: "heart love red",
            },
            Emoji {
                glyph: "🧡",
                words: "orange heart",
            },
            Emoji {
                glyph: "💛",
                words: "yellow heart",
            },
            Emoji {
                glyph: "💚",
                words: "green heart",
            },
            Emoji {
                glyph: "💙",
                words: "blue heart",
            },
            Emoji {
                glyph: "💜",
                words: "purple heart",
            },
            Emoji {
                glyph: "🖤",
                words: "black heart",
            },
            Emoji {
                glyph: "🤍",
                words: "white heart",
            },
            Emoji {
                glyph: "💔",
                words: "broken heart",
            },
            Emoji {
                glyph: "💕",
                words: "two hearts",
            },
            Emoji {
                glyph: "💖",
                words: "sparkling heart",
            },
            Emoji {
                glyph: "💯",
                words: "hundred",
            },
            Emoji {
                glyph: "💢",
                words: "anger",
            },
            Emoji {
                glyph: "💥",
                words: "boom collision",
            },
            Emoji {
                glyph: "💫",
                words: "dizzy star",
            },
            Emoji {
                glyph: "💦",
                words: "sweat drops",
            },
            Emoji {
                glyph: "💤",
                words: "zzz sleep",
            },
            Emoji {
                glyph: "✅",
                words: "check done yes",
            },
            Emoji {
                glyph: "☑️",
                words: "ballot check",
            },
            Emoji {
                glyph: "✔️",
                words: "check mark",
            },
            Emoji {
                glyph: "❌",
                words: "cross no x",
            },
            Emoji {
                glyph: "❎",
                words: "cross button",
            },
            Emoji {
                glyph: "➕",
                words: "plus",
            },
            Emoji {
                glyph: "➖",
                words: "minus",
            },
            Emoji {
                glyph: "❓",
                words: "question",
            },
            Emoji {
                glyph: "❗",
                words: "exclamation",
            },
            Emoji {
                glyph: "‼️",
                words: "double exclamation",
            },
            Emoji {
                glyph: "⚠️",
                words: "warning",
            },
            Emoji {
                glyph: "🚫",
                words: "prohibited no",
            },
            Emoji {
                glyph: "⛔",
                words: "no entry",
            },
            Emoji {
                glyph: "🔴",
                words: "red circle",
            },
            Emoji {
                glyph: "🟠",
                words: "orange circle",
            },
            Emoji {
                glyph: "🟡",
                words: "yellow circle",
            },
            Emoji {
                glyph: "🟢",
                words: "green circle",
            },
            Emoji {
                glyph: "🔵",
                words: "blue circle",
            },
            Emoji {
                glyph: "🟣",
                words: "purple circle",
            },
            Emoji {
                glyph: "⚫",
                words: "black circle",
            },
            Emoji {
                glyph: "⚪",
                words: "white circle",
            },
            Emoji {
                glyph: "⬆️",
                words: "up arrow",
            },
            Emoji {
                glyph: "⬇️",
                words: "down arrow",
            },
            Emoji {
                glyph: "⬅️",
                words: "left arrow",
            },
            Emoji {
                glyph: "➡️",
                words: "right arrow",
            },
            Emoji {
                glyph: "🔄",
                words: "refresh arrows",
            },
            Emoji {
                glyph: "♻️",
                words: "recycle",
            },
            Emoji {
                glyph: "🆗",
                words: "ok",
            },
            Emoji {
                glyph: "🆕",
                words: "new",
            },
            Emoji {
                glyph: "🆒",
                words: "cool",
            },
            Emoji {
                glyph: "🔝",
                words: "top",
            },
        ],
    },
];

/// The emoji of the table whose glyph is `glyph`.
#[must_use]
pub fn find(glyph: &str) -> Option<Emoji> {
    GROUPS
        .iter()
        .flat_map(|group| group.emoji.iter())
        .find(|emoji| emoji.glyph == glyph)
        .copied()
}

/// The emoji whose words match `query`, in table order. Every word of the query has to start
/// a word of the emoji, so `thu up` finds the thumbs up. An empty query matches all of them.
#[must_use]
pub fn search(query: &str) -> Vec<Emoji> {
    let wanted: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    GROUPS
        .iter()
        .flat_map(|group| group.emoji.iter().copied())
        .filter(|emoji| {
            wanted.iter().all(|part| {
                emoji.glyph == part.as_str()
                    || emoji
                        .words
                        .split(' ')
                        .any(|word| word.starts_with(part.as_str()))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_emoji_is_listed_once_and_has_words() {
        let mut seen = std::collections::HashSet::new();
        for group in GROUPS {
            assert!(!group.emoji.is_empty(), "{}", group.id);
            for emoji in group.emoji {
                assert!(seen.insert(emoji.glyph), "{} is listed twice", emoji.glyph);
                assert!(!emoji.words.trim().is_empty(), "{}", emoji.glyph);
            }
        }
        for quick in QUICK {
            assert!(seen.contains(quick), "{quick} is not in the table");
        }
    }

    #[test]
    fn search_matches_word_starts_and_needs_every_part() {
        let found = |query: &str| -> Vec<&str> { search(query).iter().map(|e| e.glyph).collect() };
        assert!(found("thumbs up").contains(&"👍"));
        assert!(found("thu u").contains(&"👍"));
        assert!(!found("thumbs up").contains(&"👎"));
        assert!(found("HEART").contains(&"❤️"));
        assert!(found("zzzz").is_empty());
        let all: usize = GROUPS.iter().map(|g| g.emoji.len()).sum();
        assert_eq!(found("  ").len(), all);
    }
}
