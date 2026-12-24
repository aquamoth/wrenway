//! Which versions of Wrenway the router takes from the project's releases, and whether it takes them,
//! and the plugins' new versions, by itself (`docs/design/upgrades.md`).

use serde::{Deserialize, Serialize};

use super::Done;

/// What people set for the router's versions: which releases it follows, and whether it updates itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct FirmwareSpec {
    /// Which releases the router follows.
    #[serde(default)]
    pub ring: Ring,
    /// Whether the router and its plugins update by themselves, at night. On until the owner turns it
    /// off.
    #[serde(default = "on")]
    pub automatic: bool,
}

fn on() -> bool {
    true
}

impl Default for FirmwareSpec {
    fn default() -> Self {
        FirmwareSpec { ring: Ring::default(), automatic: on() }
    }
}

/// Which of the project's releases a router follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ring {
    /// The releases.
    #[default]
    Stable,
    /// The nightly builds.
    Nightly,
    /// The build of each change to Wrenway, as it is made.
    Canary,
}

impl Ring {
    /// The ring the release `version` belongs to, by its suffix as the project's releases are named
    /// (`docs/development/release.md`): `0.2.0`, `0.2.7-nightly.20300107`, `0.2.7-canary`. `None` for
    /// any other: a release candidate, or a build of someone's own.
    pub fn of(version: &str) -> Option<Ring> {
        let version = version.split('+').next().unwrap_or_default();
        let (numbers, suffix) = match version.split_once('-') {
            Some((numbers, suffix)) => (numbers, Some(suffix)),
            None => (version, None),
        };
        let numbered = numbers.split('.').count() == 3 && numbers.split('.').all(|n| n.parse::<u64>().is_ok());
        match suffix.map(|suffix| suffix.split('.').next().unwrap_or_default()) {
            _ if !numbered => None,
            None => Some(Ring::Stable),
            Some("nightly") => Some(Ring::Nightly),
            Some("canary") => Some(Ring::Canary),
            Some(_) => None,
        }
    }

    /// Its name, as a sentence has it.
    pub fn name(self) -> &'static str {
        match self {
            Ring::Stable => "stable",
            Ring::Nightly => "nightly",
            Ring::Canary => "canary",
        }
    }
}

impl FirmwareSpec {
    /// Whether nobody changed anything: then the document leaves it out.
    pub(super) fn is_default(&self) -> bool {
        *self == FirmwareSpec::default()
    }

    /// What changed from `before` to this spec, as a revision's summary says it.
    pub fn summary_since(&self, before: &FirmwareSpec) -> String {
        let mut done = Vec::new();
        if self.ring != before.ring {
            let ring = self.ring.name();
            done.push(Done {
                first: format!("Changed the releases the router follows to {ring}"),
                then: format!("changed the releases it follows to {ring}"),
            });
        }
        if self.automatic != before.automatic {
            let word = if self.automatic { "on" } else { "off" };
            done.push(Done {
                first: format!("Turned {word} automatic updates"),
                then: format!("turned {word} automatic updates"),
            });
        }
        Done::summary(&done).unwrap_or_else(|| "Changed nothing on the router's updates".into())
    }
}

/// A change to it, as a client writes it. A field left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FirmwareSpecPatch {
    /// Which releases the router follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ring: Option<Ring>,
    /// Whether the router and its plugins update by themselves, at night.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatic: Option<bool>,
}

impl FirmwareSpecPatch {
    /// `spec` with this change made.
    pub fn apply_to(&self, spec: &FirmwareSpec) -> FirmwareSpec {
        FirmwareSpec { ring: self.ring.unwrap_or(spec.ring), automatic: self.automatic.unwrap_or(spec.automatic) }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::state::State;

    #[test]
    fn a_state_from_before_it_follows_the_releases_and_updates_itself() {
        let written = serde_json::to_value(State::default()).unwrap();
        assert_eq!(written.get("firmware"), None);

        let read: State = serde_json::from_value(written).unwrap();
        assert_eq!(read.firmware, FirmwareSpec { ring: Ring::Stable, automatic: true });
    }

    #[test]
    fn what_someone_set_is_kept() {
        let firmware = FirmwareSpec { ring: Ring::Canary, automatic: false };
        let written = serde_json::to_value(State { firmware: firmware.clone(), ..State::default() }).unwrap();

        assert_eq!(written["firmware"], json!({ "ring": "canary", "automatic": false }));
        assert_eq!(serde_json::from_value::<State>(written).unwrap().firmware, firmware);
    }

    #[test]
    fn a_versions_ring_is_told_by_its_suffix() {
        for (version, ring) in [
            ("0.2.0", Some(Ring::Stable)),
            ("0.2.7-nightly.20300107", Some(Ring::Nightly)),
            ("0.2.7-canary", Some(Ring::Canary)),
            ("0.2.0-rc", None),
            ("0.2.7-dev.1+a1b2c3d", None),
            ("plugins", None),
            ("", None),
        ] {
            assert_eq!(Ring::of(version), ring, "{version}");
        }
    }

    #[test]
    fn a_change_says_what_it_did() {
        let before = FirmwareSpec::default();
        let patch = FirmwareSpecPatch { ring: Some(Ring::Nightly), automatic: Some(false) };
        let after = patch.apply_to(&before);

        assert_eq!(
            after.summary_since(&before),
            "Changed the releases the router follows to nightly and turned off automatic updates"
        );
        assert_eq!(FirmwareSpecPatch::default().apply_to(&after), after);
        assert_eq!(before.summary_since(&FirmwareSpec { automatic: false, ..before }), "Turned on automatic updates");
    }
}
