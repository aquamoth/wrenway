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
    /// The user the admin password the appliance gives it signs in as, on its own settings page.
    pub user: &'static str,
    /// A fixed factory or DHCP fallback address to probe through the HAL (#213).
    /// A switch that also asks for a lease can be recognised there too.
    pub found_at: Option<std::net::Ipv4Addr>,
}

/// The adoption drivers there are ([`crate::adoption::Drivers`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Driver {
    /// Netgear's eight-port GS108T v1, with the original web UI.
    Gs108t,
    /// Zyxel's GS1900 family ([`crate::adoption::gs1900`]).
    Gs1900,
    /// OpenWrt's switch build ([`crate::adoption::openwrt`], #209, #213).
    OpenWrt,
}

/// OpenWrt discovery assigns the model from the first-boot layout. Both use the same
/// driver and supported release. Only the AP may provide per-station VLAN assignment.
pub const OPENWRT_AP: &str = "OpenWrt access point";
pub const OPENWRT: &str = "OpenWrt";

/// Only the first generation speaks this web protocol. Later revisions are different switches.
pub const GS108T: &str = "GS108T v1";

/// Every known model, the first that matches wins.
pub const PROFILES: &[Profile] = &[
    Profile {
        model: GS108T,
        mac_authentication: false,
        adoption: Some(Adoption {
            driver: Driver::Gs108t,
            tested_firmware: &["3.0.4.7"],
            user: "",
            found_at: Some(wrenway_hal::GS108T_FALLBACK),
        }),
    },
    // Zyxel's GS1900 family (factory firmware): 802.1X on its ports, but no MAC authentication, as
    // found on the box (#193). Adoption was tested on a GS1900-10HP on V2.90(AAZI.3)
    // (`research/gs1900-adoption`).
    Profile {
        model: "GS1900",
        mac_authentication: false,
        adoption: Some(Adoption {
            driver: Driver::Gs1900,
            tested_firmware: &["V2.90(AAZI.3)"],
            user: "admin",
            found_at: None,
        }),
    },
    // OpenWrt's switch build, found at its first-boot address (#213): its driver sets up no MAC
    // authentication (#209), so its ports stay on the LAN untagged. Adoption was tested on 25.12.6, in
    // the lab.
    Profile {
        model: OPENWRT,
        mac_authentication: false,
        adoption: Some(Adoption {
            driver: Driver::OpenWrt,
            tested_firmware: &["25.12.6"],
            user: "root",
            found_at: Some(std::net::Ipv4Addr::new(192, 168, 1, 1)),
        }),
    },
];

/// The profile of the model a switch or an access point describes itself as, if it is known.
pub fn of(model: Option<&str>) -> Option<&'static Profile> {
    let model = model?.trim();
    PROFILES.iter().find(|p| {
        if p.model == GS108T {
            model.eq_ignore_ascii_case(GS108T)
        } else {
            model.get(..p.model.len()).is_some_and(|start| start.eq_ignore_ascii_case(p.model))
        }
    })
}

/// Whether the model a switch or an access point describes itself as can do MAC authentication, as
/// far as the appliance knows: [`MacAuthentication::Unsupported`] for a known model that can't, and
/// [`MacAuthentication::Unknown`] for any other.
pub fn mac_authentication(model: Option<&str>) -> MacAuthentication {
    // The OpenWrt switch profile also supplies the AP's adoption driver. Its
    // wired port limitations tell us nothing about the installed wpad build.
    if model == Some(OPENWRT_AP) {
        return MacAuthentication::Unknown;
    }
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

    #[test]
    fn an_openwrt_switch_is_adopted_by_its_driver_on_tested_releases_alone_as_root_and_gets_no_mab() {
        let adoption = adoption(Some(OPENWRT)).expect("adoptable");

        assert_eq!(adoption.driver, Driver::OpenWrt);
        assert_eq!(adoption.user, "root");
        assert!(adoption.tested("25.12.6 (r33311-981c978eff)"), "as its board tells it");
        assert!(!adoption.tested("24.10.4 (r28959-29397011cc)"), "an older release");
        assert_eq!(mac_authentication(Some(OPENWRT)), MacAuthentication::Unsupported);
        assert_eq!(mac_authentication(Some(OPENWRT_AP)), MacAuthentication::Unknown);
        assert_eq!(adoption.driver, super::adoption(Some(OPENWRT_AP)).unwrap().driver);
    }
}
