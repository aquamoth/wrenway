//! What an adoption driver declares about itself and the models it handles.
//!
//! Pure, serialisable data: the core uses it for discovery, hand-setup facts, adoption eligibility,
//! household Wi-Fi feature reporting, and (later) the signed plugin index and `Adoption1` Varlink
//! registration.

use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};

use crate::DeviceKind;

/// Everything a driver declares about itself and the models it adopts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverManifest {
    /// Stable identifier of this driver family (e.g. `"gs108t"`, `"gs1900"`, `"openwrt"`).
    pub id: String,
    /// The models this driver handles, matched in order (first match wins).
    pub models: Vec<ModelSpec>,
    /// The admin username the kept password signs in as on the device's own settings page, if it
    /// uses one (`Some("admin")`, `Some("root")`, or `None` for password-only interfaces).
    pub admin_user: Option<String>,
    /// Maximum admin password length accepted by this family, when shorter than the core's default
    /// (16 characters).
    pub password_max_length: Option<usize>,
    /// Fixed factory or DHCP fallback address to probe through the HAL, if any.
    pub factory_probe: Option<FactoryProbe>,
    /// Whether to probe a device heard on a served LAN address when SNMP gives no answer (for
    /// models with SNMP disabled at the factory, or with no SNMP agent at all).
    pub lan_probe: Option<LanProbe>,
    /// Whether the device is read, checked, and watched over this driver's own channel rather than
    /// over SNMP.
    pub reads_own_channel: bool,
    /// Whether a pinned credential (such as a TLS certificate or SSH host key fingerprint) is
    /// required before sending passwords or Wi-Fi settings after adoption.
    pub requires_pin: bool,
    /// Whether adoption is offered provisionally without a pre-adopt survey (and before port roles
    /// are known), verifying firmware, factory state, and wiring during [`crate::Session::inspect`]
    /// before the first write.
    pub provisional_offer: bool,
    /// Whether the model recognised by this driver should be preserved when SNMP later answers
    /// with a less specific description (for example, omitting a hardware revision).
    pub preserves_recognised_model: bool,
}

impl DriverManifest {
    /// A minimal manifest with only `id` and `models` set and every optional capability off.
    pub fn new(id: impl Into<String>, models: Vec<ModelSpec>) -> Self {
        Self {
            id: id.into(),
            models,
            admin_user: None,
            password_max_length: None,
            factory_probe: None,
            lan_probe: None,
            reads_own_channel: false,
            requires_pin: false,
            provisional_offer: false,
            preserves_recognised_model: false,
        }
    }
}

/// One model, or family of sibling models, that a driver handles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSpec {
    /// How a device's reported model string matches this entry (case-insensitive, trimmed).
    pub pattern: ModelPattern,
    /// Whether this entry is a switch or an access point.
    pub kind: DeviceKind,
    /// Firmware versions tested on a real unit of this model, as the version token up to the first
    /// whitespace or `|`. Empty for an untested sibling model (a sibling running the same firmware
    /// line that has not yet been tested on a real unit).
    pub confirmed_firmware: Vec<String>,
    /// Whether this model is known to lack wired MAC authentication (MAB).
    pub mac_authentication: MacAuthSupport,
    /// For an access point: which household Wi-Fi features this model can deliver. `None` for a
    /// switch.
    pub wifi: Option<WifiCapabilities>,
    /// If this model's local LLDP port ID is the printed port number `1..=N`, `Some(N)`.
    pub lldp_numeric_ports: Option<u32>,
}

impl ModelSpec {
    /// A confirmed model entry with the firmware versions proven on a real unit.
    pub fn confirmed(pattern: ModelPattern, kind: DeviceKind, firmware: &[&str]) -> Self {
        Self {
            pattern,
            kind,
            confirmed_firmware: firmware.iter().map(|v| (*v).to_string()).collect(),
            mac_authentication: MacAuthSupport::Unknown,
            wifi: None,
            lldp_numeric_ports: None,
        }
    }

    /// An untested sibling model entry (no firmware version confirmed on a real unit yet).
    pub fn untested_sibling(pattern: ModelPattern, kind: DeviceKind) -> Self {
        Self {
            pattern,
            kind,
            confirmed_firmware: Vec::new(),
            mac_authentication: MacAuthSupport::Unknown,
            wifi: None,
            lldp_numeric_ports: None,
        }
    }

    /// Whether `model` (trimmed, case-insensitive) matches this entry's pattern.
    pub fn matches(&self, model: &str) -> bool {
        self.pattern.matches(model)
    }

    /// Whether this entry and `firmware` (if read) represent a confirmed model at a confirmed
    /// firmware version, a confirmed model at an untested firmware version, or an untested sibling
    /// model.
    pub fn support(&self, firmware: Option<&str>) -> ModelSupport {
        if self.confirmed_firmware.is_empty() {
            return ModelSupport::UntestedModel;
        }
        let Some(firmware) = firmware else {
            return ModelSupport::UntestedFirmware;
        };
        let version = firmware_token(firmware);
        if self.confirmed_firmware.iter().any(|tested| tested == version) {
            ModelSupport::Confirmed
        } else {
            ModelSupport::UntestedFirmware
        }
    }
}

/// The version token at the start of a firmware string, up to the first whitespace or `|`:
/// `V2.90(AAZI.3)` for `V2.90(AAZI.3) | 10/05/2026`, `25.12.6` for `25.12.6 (r33311-981c978eff)`.
pub fn firmware_token(firmware: &str) -> &str {
    firmware.split(|c: char| c.is_whitespace() || c == '|').next().unwrap_or_default()
}

/// How a reported model string is matched (case-insensitive, trimmed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "match", content = "value", rename_all = "snake_case")]
pub enum ModelPattern {
    /// Exact match (e.g. `"GS108T v1"`, `"GS1900-10HP"`, `"OpenWrt access point"`).
    Exact(String),
    /// Prefix match (e.g. `"GS1900"` for untested siblings `"GS1900-24E"`, `"GS1900-8"`).
    Prefix(String),
}

impl ModelPattern {
    pub fn exact(value: impl Into<String>) -> Self {
        Self::Exact(value.into())
    }

    pub fn prefix(value: impl Into<String>) -> Self {
        Self::Prefix(value.into())
    }

    pub fn matches(&self, model: &str) -> bool {
        let model = model.trim();
        match self {
            ModelPattern::Exact(expected) => model.eq_ignore_ascii_case(expected),
            ModelPattern::Prefix(prefix) => {
                model.get(..prefix.len()).is_some_and(|start| start.eq_ignore_ascii_case(prefix))
            }
        }
    }
}

/// Whether a matched model and its firmware were tested on a real unit (see `CONTEXT.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSupport {
    /// Confirmed model at a confirmed firmware version: offered without a warning.
    Confirmed,
    /// Confirmed model running a firmware version not yet tested on a real unit.
    UntestedFirmware,
    /// Untested sibling model (not yet tested on a real unit at any firmware version).
    UntestedModel,
}

/// Whether a model is known to support wired MAC authentication (MAB).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacAuthSupport {
    /// Unknown: hand-setup steps ask for MAB if the device supports it.
    #[default]
    Unknown,
    /// Known to lack wired MAC authentication.
    Unsupported,
}

/// Which household Wi-Fi features an access point model can deliver, so the core can show the
/// owner what is missing for a model without assuming RADIUS, SNMP, or UCI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WifiCapabilities {
    /// Per-device group VLAN assignment (for example through RADIUS dynamic VLANs). When
    /// [`FeatureSupport::Unsupported`], devices still get their group subnets, with weaker
    /// separation.
    pub group_vlans: FeatureSupport,
    /// Fast handover between access points (802.11r).
    pub fast_handover: FeatureSupport,
    /// Whether periodic reconciliation detects and restores hand edits on the access point.
    pub restores_hand_edits: bool,
    /// Whether the driver can read connected Wi-Fi clients and their signal strength.
    pub reads_clients: bool,
}

/// Whether a model can deliver one household Wi-Fi feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureSupport {
    /// Always delivered by this model.
    Supported,
    /// Depends on the unit's installed packages or build; reported per unit in
    /// [`crate::WifiApplied`].
    DependsOnDevice,
    /// Not possible on this model's firmware: shown to the owner as missing.
    Unsupported,
}

/// A fixed factory or DHCP fallback address to probe through the HAL, and the TCP port on the
/// device that the HAL relay connects to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FactoryProbe {
    pub address: Ipv4Addr,
    pub port: u16,
}

/// Configuration for probing a device heard on a served LAN address when SNMP gives no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanProbe {
    /// Whether loopback addresses are also probed (enabled in development/tests when non-standard
    /// device ports are configured; false on real hardware).
    pub allow_loopback: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_support_distinguishes_confirmed_untested_firmware_and_untested_siblings() {
        let confirmed = ModelSpec::confirmed(ModelPattern::exact("Example-10"), DeviceKind::Switch, &["V2.90(AAZI.3)"]);
        assert_eq!(confirmed.support(Some("V2.90(AAZI.3) | 10/05/2026")), ModelSupport::Confirmed);
        assert_eq!(confirmed.support(Some("V2.90(AAZI.3)")), ModelSupport::Confirmed);
        assert_eq!(confirmed.support(Some("V2.80(AAZI.0) | 01/02/2024")), ModelSupport::UntestedFirmware);
        assert_eq!(confirmed.support(None), ModelSupport::UntestedFirmware);

        let sibling = ModelSpec::untested_sibling(ModelPattern::prefix("Example-"), DeviceKind::Switch);
        assert!(sibling.matches("example-24"));
        assert_eq!(sibling.support(Some("V2.90(AAZI.3)")), ModelSupport::UntestedModel);
        assert_eq!(sibling.support(None), ModelSupport::UntestedModel);
    }

    #[test]
    fn manifest_round_trips_as_json() {
        let mut ap = ModelSpec::confirmed(ModelPattern::exact("Example AP"), DeviceKind::AccessPoint, &["1.0.0"]);
        ap.mac_authentication = MacAuthSupport::Unsupported;
        ap.wifi = Some(WifiCapabilities {
            group_vlans: FeatureSupport::Unsupported,
            fast_handover: FeatureSupport::DependsOnDevice,
            restores_hand_edits: true,
            reads_clients: false,
        });
        let manifest = DriverManifest {
            admin_user: Some("admin".into()),
            factory_probe: Some(FactoryProbe { address: Ipv4Addr::new(192, 0, 2, 1), port: 22 }),
            lan_probe: Some(LanProbe { allow_loopback: false }),
            ..DriverManifest::new("example-ap", vec![ap])
        };
        let encoded = serde_json::to_string(&manifest).unwrap();
        let decoded: DriverManifest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, manifest);
    }
}
