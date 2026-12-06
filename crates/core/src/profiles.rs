//! What the appliance knows of a switch's or an access point's model beyond what it tells over SNMP
//! (pure): a small table of known models, by the model it describes itself as (`sysDescr`'s first
//! line, `status.model`).
//!
//! It holds what no standard MIB tells. So far that is whether a model can do MAC authentication
//! (MAB): it has no MIB of its own, and the 802.1X MIB (IEEE8021-PAE-MIB), which a switch may publish
//! all the same, can't tell it apart (#193). A model known to lack it gets no MAB, RADIUS or RADIUS
//! Disconnect step, and its ports stay on the LAN untagged ([`crate::plan`]); any other model's
//! steps ask for MAB only if the switch can do it.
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
}

/// Every known model, the first that matches wins.
pub const PROFILES: &[Profile] = &[
    // Zyxel's GS1900 family (factory firmware): 802.1X on its ports, but no MAC authentication, as
    // found on the box (#193).
    Profile { model: "GS1900", mac_authentication: false },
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
        }
    }
}
