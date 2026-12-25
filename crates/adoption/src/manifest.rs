//! What an adoption driver declares about itself and the models it handles.
//!
//! Pure, serialisable data: the core uses it for discovery, hand-setup facts, adoption eligibility
//! and steps, household Wi-Fi feature reporting, and (later) the signed plugin index and
//! `Adoption1` Varlink registration.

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
    /// Fixed factory or DHCP fallback addresses (and TCP ports) to probe through the HAL.
    #[serde(default)]
    pub factory_probes: Vec<FactoryProbe>,
    /// Whether to probe a device heard on a served LAN address when SNMP gives no answer (for
    /// models with SNMP disabled at the factory, or with no SNMP agent at all).
    #[serde(default)]
    pub probes_lan: bool,
    /// Whether a pinned identity key (such as a TLS certificate or SSH host key fingerprint) is
    /// required before sending passwords or Wi-Fi settings after adoption.
    #[serde(default)]
    pub requires_pin: bool,
    /// Whether Adopt asks the owner for the password on the device's label, which differs on each
    /// unit and is used once, to sign in at the start of its adoption
    /// ([`crate::AdoptionPlan::label_password`]).
    #[serde(default)]
    pub asks_label_password: bool,
}

impl DriverManifest {
    /// A minimal manifest with only `id` and `models` set and every optional capability off.
    pub fn new(id: impl Into<String>, models: Vec<ModelSpec>) -> Self {
        Self {
            id: id.into(),
            models,
            admin_user: None,
            password_max_length: None,
            factory_probes: Vec::new(),
            probes_lan: false,
            requires_pin: false,
            asks_label_password: false,
        }
    }
}

/// One step in a driver's adoption sequence, declared in plain words for the UI and logs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepSpec {
    /// Stable identifier within the driver (e.g. `"inspect"`, `"password"`, `"save"`).
    pub id: String,
    /// Plain-English description shown to the owner (avoid technical jargon such as SNMP, VLAN or
    /// LLDP).
    pub label: String,
    /// Whether this step can change settings on the device. Failures before the first mutating
    /// step require no undo or recovery.
    pub mutates: bool,
    /// Whether this step runs before (`Configure`) or after (`Commit`) the router confirms the
    /// device answers on the Infrastructure network.
    pub phase: StepPhase,
    /// Whether Try again can read it back on the device, as done or not ([`crate::Session::done`]),
    /// and skip it when it is (#258).
    #[serde(default)]
    pub reads_back: bool,
    /// Whether running it again on a device it may have run on already is safe. Try again runs again
    /// a step that may have run and can't be read back only when it is; otherwise it stops there.
    #[serde(default)]
    pub repeats: bool,
    /// Whether it sends the router's admin password to the device. From before it runs, the device
    /// may have it, and the owner is shown it until it is adopted (#309).
    #[serde(default)]
    pub sets_password: bool,
}

impl StepSpec {
    fn new(id: impl Into<String>, label: impl Into<String>, mutates: bool, phase: StepPhase) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            mutates,
            phase,
            reads_back: false,
            repeats: false,
            sets_password: false,
        }
    }

    /// A read-only inspection step before the first change.
    pub fn inspect(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(id, label, false, StepPhase::Configure)
    }

    /// A mutating configuration step run before the device reconnects on the Infrastructure network.
    pub fn configure(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(id, label, true, StepPhase::Configure)
    }

    /// A finalising step (such as saving settings) run after the device reconnects on the
    /// Infrastructure network.
    pub fn commit(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(id, label, true, StepPhase::Commit)
    }

    /// This step, which Try again reads back on the device ([`StepSpec::reads_back`]).
    pub fn reads_back(self) -> Self {
        Self { reads_back: true, ..self }
    }

    /// This step, which is safe to run again ([`StepSpec::repeats`]).
    pub fn repeats(self) -> Self {
        Self { repeats: true, ..self }
    }

    /// This step, which sends the router's admin password ([`StepSpec::sets_password`]).
    pub fn sets_password(self) -> Self {
        Self { sets_password: true, ..self }
    }
}

/// Whether a driver step runs before or after the router confirms the device answers on the
/// Infrastructure network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepPhase {
    /// Runs before the router waits for the device to reconnect on the Infrastructure network.
    Configure,
    /// Runs after the router confirms the device answers at its new management address.
    Commit,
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
    /// The adoption steps this driver takes for this model, in order, in plain words.
    #[serde(default)]
    pub steps: Vec<StepSpec>,
    /// Whether this model is known to lack wired MAC authentication (MAB).
    pub mac_authentication: MacAuthSupport,
    /// For an access point: which household Wi-Fi features this model can deliver. `None` for a
    /// switch.
    pub wifi: Option<WifiCapabilities>,
    /// If this model's local LLDP port ID is the printed port number `1..=N`, `Some(N)`.
    pub lldp_numeric_ports: Option<u32>,
    /// Whether, once adopted, its driver keeps its ports and VLANs as the plan has them (#259).
    #[serde(default)]
    pub ports: PortsSupport,
    /// Where its management is once adopted (#291).
    #[serde(default)]
    pub managed_on: ManagedOn,
    /// Whether, once adopted, its driver sets each port's PoE on or off as the owner has it (#237),
    /// with its ports ([`crate::PortsPlan::poe_off`]). Only for a model whose ports follow the plan.
    #[serde(default)]
    pub poe: bool,
    /// Whether, once adopted, its driver has it serve a speed test ([`crate::Driver::serve_speed_test`],
    /// #417). Only for a model that forwards at the speed it can itself send and receive at: on any
    /// other the test would tell how fast its processor is, not its cable.
    #[serde(default)]
    pub speed_test: bool,
}

/// Where an adopted model's management is (#291).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagedOn {
    /// On the Infrastructure network's VLAN, tagged: its adoption moves it there, and the router
    /// waits for it there before its commit steps.
    #[default]
    InfrastructureVlan,
    /// On the LAN untagged, where it is at its factory settings: its adoption never moves it, and the
    /// router waits for it there. For a model whose firmware has a single management VLAN, where
    /// tagging it would drop what comes back untagged to its Wi-Fi.
    Lan,
}

/// Whether an adopted model's ports and VLANs follow the plan (#259).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortsSupport {
    /// Its driver sets them to the plan ([`crate::Driver::configure_ports`]) whenever the plan
    /// changes, and puts back a hand edit.
    Follows,
    /// It has one port, its way to the router: there is nothing to set.
    OnePort,
    /// Its driver doesn't set them once it is adopted: a change is made by hand, by its steps.
    #[default]
    ByHand,
}

impl ModelSpec {
    /// A confirmed model entry with the firmware versions proven on a real unit.
    pub fn confirmed(pattern: ModelPattern, kind: DeviceKind, firmware: &[&str]) -> Self {
        Self {
            pattern,
            kind,
            confirmed_firmware: firmware.iter().map(|v| (*v).to_string()).collect(),
            steps: Vec::new(),
            mac_authentication: MacAuthSupport::Unknown,
            wifi: None,
            lldp_numeric_ports: None,
            ports: PortsSupport::ByHand,
            managed_on: ManagedOn::InfrastructureVlan,
            poe: false,
            speed_test: false,
        }
    }

    /// An untested sibling model entry (no firmware version confirmed on a real unit yet).
    pub fn untested_sibling(pattern: ModelPattern, kind: DeviceKind) -> Self {
        Self {
            pattern,
            kind,
            confirmed_firmware: Vec::new(),
            steps: Vec::new(),
            mac_authentication: MacAuthSupport::Unknown,
            wifi: None,
            lldp_numeric_ports: None,
            ports: PortsSupport::ByHand,
            managed_on: ManagedOn::InfrastructureVlan,
            poe: false,
            speed_test: false,
        }
    }

    /// Whether `model` (trimmed, case-insensitive) matches this entry's pattern.
    pub fn matches(&self, model: &str) -> bool {
        self.pattern.matches(model)
    }

    /// Whether this entry and `firmware` (if read) represent a confirmed model at a confirmed
    /// firmware version, a confirmed model at an untested firmware version, or an untested sibling
    /// model. When `deferred` is true and no firmware could be read before sign-in, a confirmed
    /// model is offered without a firmware warning (its pages/commands are still checked before
    /// the first write); an untested sibling model still reports [`ModelSupport::UntestedModel`].
    pub fn support(&self, firmware: Option<&str>, deferred: bool) -> ModelSupport {
        if self.confirmed_firmware.is_empty() {
            return ModelSupport::UntestedModel;
        }
        let Some(firmware) = firmware else {
            return if deferred { ModelSupport::Confirmed } else { ModelSupport::UntestedFirmware };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_support_distinguishes_confirmed_untested_firmware_and_untested_siblings() {
        let confirmed = ModelSpec::confirmed(ModelPattern::exact("Example-10"), DeviceKind::Switch, &["V2.90(AAZI.3)"]);
        assert_eq!(confirmed.support(Some("V2.90(AAZI.3) | 10/05/2026"), false), ModelSupport::Confirmed);
        assert_eq!(confirmed.support(Some("V2.90(AAZI.3)"), false), ModelSupport::Confirmed);
        assert_eq!(confirmed.support(Some("V2.80(AAZI.0) | 01/02/2024"), false), ModelSupport::UntestedFirmware);
        assert_eq!(confirmed.support(None, false), ModelSupport::UntestedFirmware);
        assert_eq!(confirmed.support(None, true), ModelSupport::Confirmed);

        let sibling = ModelSpec::untested_sibling(ModelPattern::prefix("Example-"), DeviceKind::Switch);
        assert!(sibling.matches("example-24"));
        assert_eq!(sibling.support(Some("V2.90(AAZI.3)"), false), ModelSupport::UntestedModel);
        assert_eq!(sibling.support(None, false), ModelSupport::UntestedModel);
        assert_eq!(sibling.support(None, true), ModelSupport::UntestedModel);
    }

    #[test]
    fn manifest_round_trips_as_json() {
        let mut ap = ModelSpec::confirmed(ModelPattern::exact("Example AP"), DeviceKind::AccessPoint, &["1.0.0"]);
        ap.mac_authentication = MacAuthSupport::Unsupported;
        ap.steps = vec![
            StepSpec::inspect("inspect", "Check settings").repeats(),
            StepSpec::configure("password", "Set admin password").reads_back(),
            StepSpec::configure("management", "Move to management network"),
            StepSpec::commit("save", "Save settings").reads_back().repeats(),
        ];
        ap.wifi = Some(WifiCapabilities {
            group_vlans: FeatureSupport::Unsupported,
            fast_handover: FeatureSupport::DependsOnDevice,
            restores_hand_edits: true,
            reads_clients: false,
        });
        let manifest = DriverManifest {
            admin_user: Some("admin".into()),
            factory_probes: vec![FactoryProbe { address: Ipv4Addr::new(192, 0, 2, 1), port: 22 }],
            probes_lan: true,
            requires_pin: true,
            asks_label_password: true,
            ..DriverManifest::new("example-ap", vec![ap])
        };
        let encoded = serde_json::to_string(&manifest).unwrap();
        let decoded: DriverManifest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, manifest);
    }
}
