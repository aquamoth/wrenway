//! The household's Wi-Fi: the one network everyone joins, by its name and its password.
//!
//! A built-in radio or a trusted access point brings the Wi-Fi in,
//! with a suggestion ([`WifiSpec::suggested`]) worked out once by the core and
//! saved, so every browser and every reload shows the same one until the owner changes it. The
//! router can't change an access point set up by hand: the owner sets the same name and password on
//! each, by hand.

use serde::{Deserialize, Serialize};

use super::Done;
use crate::{random, refusal::Refusal};

/// The household's Wi-Fi as people set it: what every device sees in its list of networks, and the
/// password it joins with. The password is a secret the owner must be able to read and share, so it
/// is kept as it is, and any signed-in session reads it; it is never logged (its `Debug` hides it).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct WifiSpec {
    /// The name every device sees in its list of Wi-Fi networks: 1 to 32 bytes, so 32 plain
    /// characters, fewer with accents or emoji.
    #[schema(example = "Copper Den")]
    pub name: String,
    /// The password every device joins with: 8 to 63 characters, each a letter without an accent, a
    /// digit, a space or a punctuation mark (printable ASCII), as WPA2 and WPA3 take it.
    #[schema(example = "otter-maple-canyon-ember-4172")]
    pub password: String,
    /// The country the box is in, by its ISO 3166-1 code, such as `NZ`: the box's own radio follows
    /// its rules, and serves on 5 GHz where it can. Null until the owner says which; the radio stays on
    /// 2.4 GHz until then. Access points the router adopted keep what they have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = "NZ")]
    pub country: Option<String>,
    /// Whether the box's screen shows the Wi-Fi as a QR code that joins it, with its name. On until
    /// the owner turns it off. The access points the router adopted have nothing of it.
    #[serde(default = "on")]
    pub on_screen: bool,
    /// Whether the box's own radio serves the Wi-Fi, on a box with one. On until the owner turns it off.
    /// The access points serve it either way.
    #[serde(default = "on")]
    pub on_router: bool,
}

fn on() -> bool {
    true
}

impl std::fmt::Debug for WifiSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WifiSpec")
            .field("name", &self.name)
            .field("password", &"…")
            .field("country", &self.country)
            .field("on_screen", &self.on_screen)
            .field("on_router", &self.on_router)
            .finish()
    }
}

/// The most bytes a Wi-Fi name can have: an SSID is at most 32 octets.
pub const MAX_WIFI_NAME: usize = 32;
/// The fewest characters a Wi-Fi password can have, as WPA2 takes a passphrase.
pub const MIN_WIFI_PASSWORD: usize = 8;
/// The most characters a Wi-Fi password can have, as WPA2 takes a passphrase.
pub const MAX_WIFI_PASSWORD: usize = 63;

impl WifiSpec {
    /// A new suggestion: a name of two plain words that is easy to say and to find in a list, such as
    /// `Copper Den`, and a password of four short words and a number, such as
    /// `otter-maple-canyon-ember-4172`: lowercase letters, digits and dashes only, so it is typed on a
    /// phone or a TV remote without hunting for a key.
    ///
    /// The password's words are each one of 512 and its number one of 9000, all drawn from the
    /// operating system's cryptographic random generator: 4 × 9 + log2(9000) ≈ 49 bits. Someone who
    /// records a device joining can guess at it offline, at the speed WPA2's key derivation allows:
    /// on one fast graphics card, trying half of them takes a few years. It is 32 characters at most,
    /// which fit the field on a narrow phone.
    pub fn suggested() -> WifiSpec {
        let pick = |words: &[&'static str]| words[random::below(words.len())];
        let name = format!("{} {}", pick(NAME_FIRST), pick(NAME_SECOND));
        let words: Vec<&str> = (0..4).map(|_| pick(WORDS)).collect();
        let password = format!("{}-{}", words.join("-"), 1000 + random::below(9000));
        WifiSpec { name, password, country: None, on_screen: true, on_router: true }
    }

    /// What the access points the router adopted are set to of this Wi-Fi: its name and its password.
    /// The country, the screen and the box's own radio are the box's own alone: a change of any changes
    /// nothing on them.
    pub fn for_access_points(&self) -> WifiSpec {
        WifiSpec { country: None, on_screen: true, on_router: true, ..self.clone() }
    }

    /// What changed from `before` to this spec, as a revision's summary says it. It never says the
    /// password.
    pub fn summary_since(&self, before: &WifiSpec) -> String {
        let mut done = Vec::new();
        if self.name != before.name {
            done.push(Done::renamed("the Wi-Fi", &self.name));
        }
        if self.password != before.password {
            done.push(Done { first: "Changed the Wi-Fi password".into(), then: "changed its password".into() });
        }
        if self.country != before.country
            && let Some(country) = &self.country
        {
            let country = super::country_name(country);
            done.push(Done {
                first: format!("Set the country to {country}"),
                then: format!("set its country to {country}"),
            });
        }
        if self.on_screen != before.on_screen {
            done.push(match self.on_screen {
                true => Done { first: "Showed the Wi-Fi on the screen".into(), then: "showed it on the screen".into() },
                false => Done { first: "Took the Wi-Fi off the screen".into(), then: "took it off the screen".into() },
            });
        }
        if self.on_router != before.on_router {
            done.push(match self.on_router {
                true => {
                    Done { first: "Turned on the router's own Wi-Fi".into(), then: "turned it on in the router".into() }
                }
                false => Done {
                    first: "Turned off the router's own Wi-Fi".into(),
                    then: "turned it off in the router".into(),
                },
            });
        }
        Done::summary(&done).unwrap_or_else(|| "Changed nothing on the Wi-Fi".into())
    }
}

/// A change to the Wi-Fi, as a client writes it. A field left out stays as it is.
// Serialized too, since a changeset's preview hands its operations back as they were sent.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WifiSpecPatch {
    /// A new name: 1 to 32 bytes, without leading or trailing spaces, line breaks or tabs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = "Copper Den")]
    pub name: Option<String>,
    /// A new password: 8 to 63 printable ASCII characters, kept exactly as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// The country the box is in: an ISO 3166-1 code, such as `NZ`. Once set, it is changed, not
    /// cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = "NZ")]
    pub country: Option<String>,
    /// Whether the box's screen shows the Wi-Fi as a QR code that joins it, with its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_screen: Option<bool>,
    /// Whether the box's own radio serves the Wi-Fi. Turning it off reverts unless a device still
    /// reaches the router without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_router: Option<bool>,
}

impl std::fmt::Debug for WifiSpecPatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let password = self.password.as_ref().map(|_| "…");
        f.debug_struct("WifiSpecPatch")
            .field("name", &self.name)
            .field("password", &password)
            .field("country", &self.country)
            .field("on_screen", &self.on_screen)
            .field("on_router", &self.on_router)
            .finish()
    }
}

impl WifiSpecPatch {
    /// `spec` with this change made, or why it can't be: a name of 1 to [`MAX_WIFI_NAME`] bytes
    /// with no line break, tab or other control character (422 `invalid_wifi_name`), and a password of [`MIN_WIFI_PASSWORD`] to [`MAX_WIFI_PASSWORD`]
    /// printable ASCII characters (422 `invalid_wifi_password`), and a country the appliance knows (422
    /// `unknown_country`). A name is trimmed; a password is kept as it is, since a space in it is part
    /// of it.
    pub fn apply_to(&self, spec: &WifiSpec) -> Result<WifiSpec, Refusal> {
        let mut changed = spec.clone();
        if let Some(name) = &self.name {
            let name = name.trim();
            if name.is_empty() || name.len() > MAX_WIFI_NAME {
                return Err(Refusal::invalid(
                    "invalid_wifi_name",
                    format!("The Wi-Fi name needs 1 to {MAX_WIFI_NAME} characters, fewer with accents or emoji."),
                ));
            }
            // An access point's CLI takes its name as the rest of a line, which nothing else can end.
            if name.chars().any(char::is_control) {
                return Err(Refusal::invalid("invalid_wifi_name", "The Wi-Fi name can't have a line break or a tab."));
            }
            changed.name = name.to_string();
        }
        if let Some(password) = &self.password {
            let printable = password.chars().all(|c| matches!(c, ' '..='~'));
            if !printable || !(MIN_WIFI_PASSWORD..=MAX_WIFI_PASSWORD).contains(&password.len()) {
                return Err(Refusal::invalid(
                    "invalid_wifi_password",
                    format!(
                        "The Wi-Fi password needs {MIN_WIFI_PASSWORD} to {MAX_WIFI_PASSWORD} characters: letters \
                         without accents, digits, spaces and punctuation."
                    ),
                ));
            }
            changed.password = password.clone();
        }
        if let Some(country) = &self.country {
            super::check_country(country)?;
            changed.country = Some(country.clone());
        }
        if let Some(on_screen) = self.on_screen {
            changed.on_screen = on_screen;
        }
        if let Some(on_router) = self.on_router {
            changed.on_router = on_router;
        }
        Ok(changed)
    }
}

/// The first word of a suggested Wi-Fi name: plain, friendly words, none of them a name or a brand.
const NAME_FIRST: &[&str] = &[
    "Amber", "Autumn", "Breezy", "Bright", "Calm", "Cedar", "Clever", "Cobalt", "Copper", "Crimson", "Dusky", "Ember",
    "Gentle", "Golden", "Hazel", "Hidden", "Indigo", "Jolly", "Lucky", "Maple", "Merry", "Misty", "Mossy", "Quiet",
    "Rosy", "Rusty", "Silver", "Snug", "Sunny", "Velvet", "Willow", "Windy",
];

/// The second word of a suggested Wi-Fi name: a place or a creature of the countryside.
const NAME_SECOND: &[&str] = &[
    "Badger", "Brook", "Burrow", "Cabin", "Cottage", "Cove", "Den", "Falcon", "Fox", "Garden", "Grove", "Harbor",
    "Haven", "Heron", "Hollow", "Lantern", "Lodge", "Loft", "Meadow", "Nest", "Orchard", "Otter", "Owl", "Pine",
    "Pond", "Ridge", "River", "Robin", "Sparrow", "Tower", "Valley", "Warren",
];

/// 512 common, plain English words of 3 to 6 letters: the same list the web UI suggests the admin
/// password from (`web/src/setup/password/suggest.ts`), so both suggestions read alike.
const WORDS: &[&str] = &[
    "acorn", "acre", "adobe", "agate", "alder", "almond", "amber", "anchor", "anvil", "apple", "apron", "aqua",
    "arbor", "arch", "arrow", "aspen", "atlas", "attic", "autumn", "bacon", "badge", "badger", "bagel", "ball",
    "banana", "banjo", "banner", "bark", "barley", "barrel", "basil", "basket", "baton", "bay", "beach", "beacon",
    "bean", "bear", "beaver", "bee", "beetle", "bell", "bench", "berry", "birch", "bison", "blimp", "bloom", "blue",
    "bluff", "boat", "bobcat", "bonnet", "book", "boot", "bottle", "bowl", "branch", "brass", "bread", "breeze",
    "brick", "bridge", "bronze", "brook", "brush", "bucket", "buckle", "bugle", "butter", "button", "cabin", "cable",
    "cactus", "cake", "calf", "camel", "camera", "candle", "candy", "canoe", "canvas", "canyon", "card", "carrot",
    "cat", "cave", "cedar", "cello", "chain", "chair", "chalk", "cheese", "cherry", "chess", "cider", "clay", "cliff",
    "cloak", "clock", "cloud", "clover", "coast", "cobalt", "cocoa", "coin", "comb", "comet", "cookie", "coral",
    "corn", "cotton", "cougar", "cove", "crab", "cradle", "crane", "crayon", "cream", "creek", "crepe", "crow",
    "crown", "cumin", "cymbal", "daisy", "dawn", "deer", "delta", "denim", "desert", "desk", "dew", "dingo", "domino",
    "donkey", "door", "dove", "dragon", "drawer", "drum", "duck", "dune", "dusk", "eagle", "easel", "echo", "elbow",
    "elk", "elm", "ember", "fable", "falcon", "fawn", "fence", "fern", "ferret", "ferry", "fiddle", "field", "fig",
    "finch", "fjord", "flag", "flame", "flask", "flint", "flour", "flute", "fog", "forest", "fork", "fossil", "fox",
    "frame", "frog", "frost", "fudge", "funnel", "galaxy", "garden", "garnet", "gate", "gecko", "gerbil", "geyser",
    "ginger", "glade", "glass", "glen", "globe", "glove", "goat", "gold", "gong", "goose", "gorge", "grape", "grass",
    "gravel", "green", "grove", "guitar", "gull", "hammer", "harbor", "hare", "harp", "hat", "hawk", "hazel", "hedge",
    "helmet", "heron", "hill", "hippo", "honey", "horn", "hornet", "horse", "hound", "husky", "igloo", "iguana",
    "indigo", "iris", "iron", "island", "isle", "ivory", "jacket", "jade", "jaguar", "jam", "jay", "jelly", "jewel",
    "jigsaw", "jungle", "kayak", "kazoo", "kernel", "kettle", "key", "kite", "kitten", "kiwi", "koala", "ladder",
    "lagoon", "lake", "lamb", "lamp", "larch", "lark", "lava", "leaf", "lemon", "lemur", "lentil", "lilac", "lily",
    "lime", "linen", "lion", "lizard", "llama", "locket", "lotus", "lunar", "lute", "lynx", "magnet", "magpie",
    "mango", "maple", "marble", "maroon", "marsh", "mask", "mauve", "meadow", "medal", "melon", "mesa", "meteor",
    "mink", "mint", "mirror", "mist", "mitten", "mocha", "monkey", "moon", "moose", "moss", "moth", "mouse", "muffin",
    "napkin", "navy", "nectar", "nickel", "noodle", "nutmeg", "oak", "oar", "oasis", "oat", "oboe", "ocean", "olive",
    "onion", "onyx", "opal", "orange", "orbit", "orca", "orchid", "organ", "oriole", "osprey", "otter", "oven", "owl",
    "oyster", "paddle", "panda", "papaya", "paper", "parrot", "pasta", "pastry", "peach", "peak", "pear", "pearl",
    "pebble", "pecan", "pencil", "pepper", "petal", "piano", "pickle", "pigeon", "pillow", "pine", "pink", "pizza",
    "planet", "plate", "plow", "plum", "pocket", "pollen", "pond", "pony", "poodle", "pool", "poppy", "puffin",
    "pulley", "puma", "puzzle", "quail", "quartz", "quill", "quilt", "rabbit", "radio", "radish", "rain", "rake",
    "raven", "reef", "rhino", "ribbon", "rice", "ridge", "ring", "river", "robin", "rock", "rocket", "root", "rope",
    "rose", "ruler", "rust", "saddle", "sage", "sail", "salad", "salmon", "sand", "satin", "scale", "scarf", "scroll",
    "sea", "seal", "seed", "shark", "sheep", "shelf", "shell", "shore", "shovel", "shrimp", "sierra", "silk", "silver",
    "sketch", "sky", "slate", "sled", "slope", "sloth", "snail", "snake", "snow", "sock", "sofa", "soil", "soup",
    "spice", "spool", "spoon", "spring", "spruce", "squash", "squid", "stamp", "star", "steel", "stone", "stool",
    "stork", "storm", "straw", "stream", "string", "sugar", "summit", "sun", "sunset", "surf", "swan", "table", "taco",
    "tango", "tapir", "tea", "teal", "tent", "thorn", "tide", "tiger", "tile", "timber", "toad", "toast", "toffee",
    "topaz", "torch", "towel", "trail", "tree", "trout", "trunk", "tuba", "tulip", "tuna", "tundra", "turnip",
    "turtle", "umbra", "valley", "vase", "velvet", "vine", "viola", "violet", "violin", "waffle", "wagon", "walnut",
    "walrus", "wand", "watch", "wave", "whale", "wheat", "wheel", "willow", "wind", "window", "winter", "wolf",
    "wombat", "wood", "wool", "wren", "yak", "yarrow", "yogurt", "zebra", "zenith", "zephyr", "zinc", "zinnia",
    "zipper",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn wifi() -> WifiSpec {
        WifiSpec {
            name: "Copper Den".into(),
            password: "otter-maple-canyon-ember-4172".into(),
            country: None,
            on_screen: true,
            on_router: true,
        }
    }

    fn patch(name: Option<&str>, password: Option<&str>) -> WifiSpecPatch {
        WifiSpecPatch {
            name: name.map(Into::into),
            password: password.map(Into::into),
            country: None,
            on_screen: None,
            on_router: None,
        }
    }

    #[test]
    fn the_word_lists_hold_distinct_plain_words() {
        let mut words = WORDS.to_vec();
        words.sort_unstable();
        words.dedup();
        assert_eq!(words.len(), 512);
        assert!(WORDS.iter().all(|w| (3..=6).contains(&w.len()) && w.chars().all(|c| c.is_ascii_lowercase())));
        assert_eq!((NAME_FIRST.len(), NAME_SECOND.len()), (32, 32));
    }

    #[test]
    fn a_suggestion_is_two_plain_words_and_four_words_with_a_number_and_each_is_taken_as_it_is() {
        let suggested = WifiSpec::suggested();

        let (first, second) = suggested.name.split_once(' ').unwrap();
        assert!(NAME_FIRST.contains(&first) && NAME_SECOND.contains(&second), "{}", suggested.name);
        let parts: Vec<&str> = suggested.password.split('-').collect();
        assert_eq!(parts.len(), 5, "{}", suggested.password);
        assert!(parts[..4].iter().all(|word| WORDS.contains(word)));
        assert!((1000..=9999).contains(&parts[4].parse::<u32>().unwrap()));
        assert!(suggested.password.len() <= 32, "fits a narrow phone's field");
        let whole = patch(Some(&suggested.name), Some(&suggested.password));
        assert_eq!(whole.apply_to(&wifi()), Ok(suggested.clone()));
    }

    #[test]
    fn each_suggestion_is_drawn_afresh() {
        assert_ne!(WifiSpec::suggested().password, WifiSpec::suggested().password);
    }

    #[test]
    fn a_new_name_is_trimmed_and_one_that_is_empty_or_longer_than_32_bytes_is_refused() {
        assert_eq!(patch(Some("  Attic Loft "), None).apply_to(&wifi()).unwrap().name, "Attic Loft");
        assert_eq!(patch(Some(&"x".repeat(32)), None).apply_to(&wifi()).unwrap().name.len(), 32);

        // Sixteen two-byte letters are 32 bytes; seventeen are too many.
        assert!(patch(Some(&"é".repeat(16)), None).apply_to(&wifi()).is_ok());
        for name in ["", "   ", &"x".repeat(33), &"é".repeat(17)] {
            let refusal = patch(Some(name), None).apply_to(&wifi()).unwrap_err();
            assert_eq!(refusal.code(), "invalid_wifi_name");
            assert_eq!(refusal.message(), "The Wi-Fi name needs 1 to 32 characters, fewer with accents or emoji.");
        }
        for name in ["Attic\nLoft", "Attic\tLoft", "Attic\u{7f}"] {
            let refusal = patch(Some(name), None).apply_to(&wifi()).unwrap_err();
            assert_eq!(refusal.code(), "invalid_wifi_name");
            assert_eq!(refusal.message(), "The Wi-Fi name can't have a line break or a tab.");
        }
    }

    #[test]
    fn a_new_password_is_kept_as_written_and_needs_8_to_63_printable_ascii_characters() {
        assert_eq!(patch(None, Some(" a b c d ")).apply_to(&wifi()).unwrap().password, " a b c d ");
        assert!(patch(None, Some(&"x".repeat(63))).apply_to(&wifi()).is_ok());

        for password in ["seven77", &"x".repeat(64), "pässword-long", "tab\tinside", "emoji-🙂-here"] {
            let refusal = patch(None, Some(password)).apply_to(&wifi()).unwrap_err();
            assert_eq!(refusal.code(), "invalid_wifi_password", "{password:?}");
            assert_eq!(
                refusal.message(),
                "The Wi-Fi password needs 8 to 63 characters: letters without accents, digits, spaces and \
                 punctuation."
            );
        }
    }

    #[test]
    fn a_field_left_out_stays_as_it_is() {
        assert_eq!(patch(None, None).apply_to(&wifi()), Ok(wifi()));
        assert_eq!(patch(None, Some("new-password-1234")).apply_to(&wifi()).unwrap().name, "Copper Den");
    }

    #[test]
    fn a_revision_says_what_changed_and_never_the_password() {
        let renamed = WifiSpec { name: "Attic Loft".into(), ..wifi() };
        let rekeyed = WifiSpec { password: "secret-words-here-9999".into(), ..wifi() };
        let both = WifiSpec { name: "Attic Loft".into(), ..rekeyed.clone() };

        assert_eq!(renamed.summary_since(&wifi()), "Renamed the Wi-Fi to \"Attic Loft\"");
        assert_eq!(rekeyed.summary_since(&wifi()), "Changed the Wi-Fi password");
        assert_eq!(both.summary_since(&wifi()), "Renamed the Wi-Fi to \"Attic Loft\" and changed its password");
        assert!(!both.summary_since(&wifi()).contains("secret"));
    }

    #[test]
    fn a_country_the_appliance_knows_is_set_and_changed_and_one_it_doesnt_is_refused() {
        let country = |code: &str| WifiSpecPatch { country: Some(code.into()), ..WifiSpecPatch::default() };
        let set = country("CL").apply_to(&wifi()).unwrap();
        assert_eq!(set, WifiSpec { country: Some("CL".into()), ..wifi() });
        assert_eq!(country("KE").apply_to(&set).unwrap().country.as_deref(), Some("KE"));
        assert_eq!(patch(Some("Attic Loft"), None).apply_to(&set).unwrap().country.as_deref(), Some("CL"), "kept");
        for code in ["cl", "XX", "CHL"] {
            assert_eq!(country(code).apply_to(&wifi()).unwrap_err().code(), "unknown_country", "{code}");
        }
    }

    #[test]
    fn a_revision_names_the_country_set() {
        let set = WifiSpec { country: Some("NZ".into()), ..wifi() };
        let both = WifiSpec { name: "Attic Loft".into(), ..set.clone() };
        assert_eq!(set.summary_since(&wifi()), "Set the country to New Zealand");
        assert_eq!(
            both.summary_since(&wifi()),
            "Renamed the Wi-Fi to \"Attic Loft\" and set its country to New Zealand"
        );
    }

    #[test]
    fn the_access_points_are_set_to_the_name_and_the_password_alone() {
        let set = WifiSpec { country: Some("NZ".into()), ..wifi() };
        assert_eq!(set.for_access_points(), wifi());
        assert_eq!(WifiSpec { on_screen: false, ..set }.for_access_points(), wifi(), "nor the screen");
        assert_eq!(wifi().for_access_points(), wifi());
    }

    #[test]
    fn a_document_saved_before_the_country_reads_with_none_and_none_is_left_out() {
        let saved: WifiSpec = serde_json::from_str(r#"{"name":"Copper Den","password":"long enough words"}"#).unwrap();
        assert_eq!(saved.country, None);
        assert!(saved.on_screen, "on the screen until the owner turns it off");
        assert!(!serde_json::to_string(&saved).unwrap().contains("country"));
    }

    #[test]
    fn the_routers_own_wifi_is_turned_off_and_on_alone_and_a_revision_says_so() {
        let router = |on: bool| WifiSpecPatch { on_router: Some(on), ..WifiSpecPatch::default() };
        let off = router(false).apply_to(&wifi()).unwrap();
        assert_eq!(off, WifiSpec { on_router: false, ..wifi() });
        assert!(!patch(Some("Attic Loft"), None).apply_to(&off).unwrap().on_router, "kept");
        assert_eq!(off.for_access_points(), wifi(), "the access points serve it all the same");
        assert_eq!(off.summary_since(&wifi()), "Turned off the router's own Wi-Fi");
        assert_eq!(wifi().summary_since(&off), "Turned on the router's own Wi-Fi");

        let saved: WifiSpec = serde_json::from_str(r#"{"name":"Copper Den","password":"long enough words"}"#).unwrap();
        assert!(saved.on_router, "on until the owner turns it off");
    }

    #[test]
    fn the_screen_is_turned_off_and_on_alone_and_a_revision_says_so() {
        let screen = |on: bool| WifiSpecPatch { on_screen: Some(on), ..WifiSpecPatch::default() };
        let off = screen(false).apply_to(&wifi()).unwrap();
        assert_eq!(off, WifiSpec { on_screen: false, ..wifi() });
        assert!(!patch(Some("Attic Loft"), None).apply_to(&off).unwrap().on_screen, "kept");
        assert!(screen(true).apply_to(&off).unwrap().on_screen);

        assert_eq!(off.summary_since(&wifi()), "Took the Wi-Fi off the screen");
        assert_eq!(wifi().summary_since(&off), "Showed the Wi-Fi on the screen");
    }

    #[test]
    fn debug_output_never_shows_the_password() {
        let text = format!("{:?} {:?}", wifi(), patch(None, Some("otter-maple-canyon-ember-4172")));

        assert!(text.contains("Copper Den"));
        assert!(!text.contains("otter"), "{text}");
    }
}
