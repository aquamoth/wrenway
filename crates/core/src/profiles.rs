//! What the appliance knows of a switch's or an access point's model beyond what it tells over SNMP
//! (pure): a small table of known models, by the model it describes itself as (`sysDescr`'s first
//! line, `status.model`).
//!
//! It holds what no standard MIB tells:
//!
//! - whether a model can do MAC authentication (MAB): it has no MIB of its own, and the 802.1X MIB
//!   (IEEE8021-PAE-MIB), which a switch may publish all the same, can't tell it apart (#193). A model
//!   known to lack it gets no MAB, RADIUS or RADIUS Disconnect step, and its ports stay on the LAN
//!   untagged ([`crate::plan`]); any other model's steps ask for MAB only if the switch can do it;
//! - whether the appliance can adopt it (#205), and with which driver ([`crate::adoption`]), on which
//!   firmware versions adoption was tested.
//!
//! This is the seed of the device profiles (#198): a known model is one more entry in [`PROFILES`].

use crate::resources::MacAuthentication;

/// A known model, or family of models, and what it can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    /// The start of the model it describes itself as, compared without regard to case: `GS1900`
    /// for the `GS1900-10HP`, the `GS1900-24E` and the rest of the family.
    pub model: &'static str,
    /// Whether it can do MAC authentication (MAB) against a RADIUS server.
    pub mac_authentication: bool,
    /// How the appliance adopts it, if it can.
    pub adoption: Option<Adoption>,
}

/// How the appliance adopts a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Adoption {
    /// The driver that speaks to it.
    pub driver: Driver,
    /// The firmware versions adoption was tested with, as the switch tells its version, up to the
    /// first space: `V2.90(AAZI.3)` for `V2.90(AAZI.3) | 10/05/2026`. Any other isn't offered, since
    /// what the driver relies on (its web UI's pages above all) may differ there.
    pub tested_firmware: &'static [&'static str],
    /// How the owner brings it back to its factory settings, for people: shown when it isn't at them,
    /// since adoption needs them.
    pub factory_reset: &'static str,
}

/// The adoption drivers there are ([`crate::adoption::Drivers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Driver {
    /// Zyxel's GS1900 family ([`crate::adoption::gs1900`]).
    Gs1900,
}

/// Every known model, the first that matches wins.
pub const PROFILES: &[Profile] = &[
    // Zyxel's GS1900 family (factory firmware): 802.1X on its ports, but no MAC authentication, as
    // found on the box (#193). Adoption was tested on a GS1900-10HP on V2.90(AAZI.3)
    // (`research/gs1900-adoption`).
    Profile {
        model: "GS1900",
        mac_authentication: false,
        adoption: Some(Adoption {
            driver: Driver::Gs1900,
            tested_firmware: &["V2.90(AAZI.3)"],
            // Its User's Guide, §3.4: RESTORE on hardware revision B1 (the bench's), RESET on A1; held
            // 3 to 6 seconds it brings back the last saved settings instead. Back at its factory
            // settings about two minutes later, as on the bench.
            factory_reset: "Hold its RESTORE button (RESET on older units) for about 10 seconds, until the SYS \
                light blinks, then let go. It starts again at its factory settings, which takes about two minutes.",
        }),
    },
];

/// The profile of the model a switch or an access point describes itself as, if it is known.
pub fn of(model: Option<&str>) -> Option<&'static Profile> {
    let model = model?.trim();
    PROFILES.iter().find(|p| model.get(..p.model.len()).is_some_and(|start| start.eq_ignore_ascii_case(p.model)))
}

/// Whether the model a switch or an access point describes itself as can do MAC authentication, as
/// far as the appliance knows: [`MacAuthentication::Unsupported`] for a known model that can't, and
/// [`MacAuthentication::Unknown`] for any other.
pub fn mac_authentication(model: Option<&str>) -> MacAuthentication {
    match of(model) {
        Some(Profile { mac_authentication: false, .. }) => MacAuthentication::Unsupported,
        _ => MacAuthentication::Unknown,
    }
}

/// How the appliance adopts the model a switch describes itself as, if it can.
pub fn adoption(model: Option<&str>) -> Option<Adoption> {
    of(model)?.adoption
}

impl Adoption {
    /// Whether adoption was tested with `firmware`, as the switch tells it (`V2.90(AAZI.3) |
    /// 10/05/2026`): its version is its text up to the first space or `|`.
    pub fn tested(&self, firmware: &str) -> bool {
        let version = firmware.split(|c: char| c.is_whitespace() || c == '|').next().unwrap_or_default();
        self.tested_firmware.contains(&version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gs1900_is_known_to_lack_mac_authentication_whatever_its_size_or_case() {
        for model in ["GS1900-10HP", "GS1900-24E", "gs1900-8", " GS1900-48 "] {
            assert_eq!(mac_authentication(Some(model)), MacAuthentication::Unsupported, "{model}");
        }
    }

    #[test]
    fn any_other_model_or_none_is_unknown() {
        for model in [Some("Example GS-8"), Some("GS190"), Some(""), None] {
            assert_eq!(mac_authentication(model), MacAuthentication::Unknown, "{model:?}");
            assert_eq!(of(model), None);
            assert_eq!(adoption(model), None);
        }
    }

    #[test]
    fn a_gs1900_is_adopted_by_its_driver_on_tested_firmware_alone() {
        let adoption = adoption(Some("GS1900-10HP")).expect("adoptable");

        assert_eq!(adoption.driver, Driver::Gs1900);
        assert!(adoption.tested("V2.90(AAZI.3) | 10/05/2026"));
        assert!(adoption.tested("V2.90(AAZI.3)"));
        assert!(!adoption.tested("V2.80(AAZI.0) | 01/02/2024"), "an older one");
        assert!(!adoption.tested("V2.90(AAHH.3) | 10/05/2026"), "another model's build");
        assert!(!adoption.tested(""));
    }
}
