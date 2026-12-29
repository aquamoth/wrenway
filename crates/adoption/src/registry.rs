//! The registered adoption drivers ([`Registry`]) and the pure catalog of their declared model
//! profiles ([`Catalog`]).
//!
//! The core holds no table of models of its own: every model fact (MAC authentication support,
//! LLDP port-ID rules, confirmed vs untested models, adoption steps, Wi-Fi capabilities, probes)
//! comes from the manifests registered here.

use std::{sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};

use crate::{
    DeviceKind, Driver,
    manifest::{DriverManifest, FactoryProbe, FeatureSupport, MacAuthSupport, ModelSpec, WifiCapabilities},
};

/// How long the appliance waits by default for an adopted device to answer on the Infrastructure
/// VLAN once its management moved there.
pub const DEFAULT_REACHED_WITHIN: Duration = Duration::from_secs(90);

/// Pure, serialisable catalog of all registered drivers' manifests.
///
/// Used by the core's pure derivation and annotation logic (and directly constructible in pure
/// unit tests without mocking an async [`Driver`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    manifests: Vec<DriverManifest>,
}

impl Catalog {
    /// An empty catalog that knows no model.
    pub const fn empty() -> Self {
        Self { manifests: Vec::new() }
    }

    /// A catalog built from `manifests`, in order.
    pub fn from_manifests(manifests: Vec<DriverManifest>) -> Self {
        Self { manifests }
    }

    pub fn push(&mut self, manifest: DriverManifest) {
        self.manifests.push(manifest);
    }

    pub fn manifests(&self) -> &[DriverManifest] {
        &self.manifests
    }

    pub fn is_empty(&self) -> bool {
        self.manifests.is_empty()
    }

    /// The first driver manifest and model spec matching `model` (trimmed, case-insensitive).
    pub fn lookup(&self, model: Option<&str>) -> Option<(&DriverManifest, &ModelSpec)> {
        let model = model?.trim();
        for manifest in &self.manifests {
            if let Some(spec) = manifest.models.iter().find(|spec| spec.matches(model)) {
                return Some((manifest, spec));
            }
        }
        None
    }

    /// The first driver manifest and model spec matching `model`, if its kind is `kind`.
    /// Matching by model first ensures a more specific entry (such as an exact access-point
    /// model) is not bypassed to fall through to a broader prefix entry of another kind.
    pub fn lookup_for_kind(&self, kind: DeviceKind, model: Option<&str>) -> Option<(&DriverManifest, &ModelSpec)> {
        self.lookup(model).filter(|(_, spec)| spec.kind == kind)
    }

    /// Whether `model` is known to lack MAC authentication (MAB) or per-group Wi-Fi VLANs.
    pub fn mac_authentication(&self, model: Option<&str>) -> MacAuthSupport {
        self.lookup(model).map_or(MacAuthSupport::Unknown, |(_, spec)| {
            if spec.mac_authentication == MacAuthSupport::Unsupported
                || spec.wifi.as_ref().is_some_and(|w| w.group_vlans == FeatureSupport::Unsupported)
            {
                MacAuthSupport::Unsupported
            } else {
                MacAuthSupport::Unknown
            }
        })
    }

    /// If `model`'s local LLDP port ID is the printed port number `1..=N`, `Some(N)`.
    pub fn lldp_numeric_ports(&self, model: Option<&str>) -> Option<u32> {
        self.lookup(model)?.1.lldp_numeric_ports
    }

    /// Whether the adopted units of `model` follow the plan (#259).
    pub fn ports_support(&self, model: Option<&str>) -> crate::PortsSupport {
        self.lookup(model).map_or(crate::PortsSupport::ByHand, |(_, spec)| spec.ports)
    }

    /// Whether the driver of `model` sets its adopted units' PoE per port (#237): it follows the plan
    /// and says it sets PoE.
    pub fn sets_poe(&self, model: Option<&str>) -> bool {
        self.lookup(model).is_some_and(|(_, spec)| spec.ports == crate::PortsSupport::Follows && spec.poe)
    }

    /// Whether the adopted units of `model` serve a speed test (#417).
    pub fn serves_speed_test(&self, model: Option<&str>) -> bool {
        self.lookup(model).is_some_and(|(_, spec)| spec.speed_test)
    }

    /// Whether the adopted units of `model` tell what a device on their Wi-Fi hears (#421).
    pub fn hears(&self, model: Option<&str>) -> bool {
        self.lookup(model).is_some_and(|(_, spec)| spec.hears)
    }

    /// Where the adopted units of `model` are managed (#291): on the Infrastructure network's VLAN
    /// unless its driver says otherwise.
    pub fn managed_on(&self, model: Option<&str>) -> crate::ManagedOn {
        self.lookup(model).map_or(crate::ManagedOn::InfrastructureVlan, |(_, spec)| spec.managed_on)
    }

    /// The manifest and household Wi-Fi capabilities of `model`, if it is an adoptable access
    /// point.
    pub fn wifi_capabilities(&self, model: Option<&str>) -> Option<(&DriverManifest, &WifiCapabilities)> {
        let (manifest, spec) = self.lookup_for_kind(DeviceKind::AccessPoint, model)?;
        Some((manifest, spec.wifi.as_ref()?))
    }
}

/// The adoption drivers registered with the core, together with their cached [`Catalog`].
pub struct Registry {
    catalog: Catalog,
    drivers: Vec<Arc<dyn Driver>>,
    reached_within: Duration,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    /// An empty registry that adopts nothing.
    pub fn new() -> Self {
        Self { catalog: Catalog::empty(), drivers: Vec::new(), reached_within: DEFAULT_REACHED_WITHIN }
    }

    /// Registers `driver`, caching its [`DriverManifest`]. Order matters: earlier entries win when
    /// two patterns could both match.
    pub fn register(&mut self, driver: Arc<dyn Driver>) {
        self.catalog.push(driver.manifest());
        self.drivers.push(driver);
    }

    /// Builder form of [`Registry::register`].
    pub fn with_driver(mut self, driver: Arc<dyn Driver>) -> Self {
        self.register(driver);
        self
    }

    /// Overrides how long the core waits for an adopted device to answer on the Infrastructure
    /// VLAN (for tests).
    pub fn with_reached_within(mut self, within: Duration) -> Self {
        self.reached_within = within;
        self
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn is_empty(&self) -> bool {
        self.drivers.is_empty()
    }

    pub fn reached_within(&self) -> Duration {
        self.reached_within
    }

    /// Looks up the driver handling `model`, regardless of device kind.
    pub fn driver_for(&self, model: Option<&str>) -> Option<(&DriverManifest, &ModelSpec, Arc<dyn Driver>)> {
        let model = model?.trim();
        for (manifest, driver) in self.catalog.manifests.iter().zip(&self.drivers) {
            if let Some(spec) = manifest.models.iter().find(|spec| spec.matches(model)) {
                return Some((manifest, spec, driver.clone()));
            }
        }
        None
    }

    /// Looks up the driver handling `model`, if its matched model spec has kind `kind`.
    pub fn driver_for_kind(
        &self,
        kind: DeviceKind,
        model: Option<&str>,
    ) -> Option<(&DriverManifest, &ModelSpec, Arc<dyn Driver>)> {
        self.driver_for(model).filter(|(_, spec, _)| spec.kind == kind)
    }

    /// Looks up the driver and Wi-Fi capabilities for an access point of `model`.
    pub fn wifi_driver(&self, model: Option<&str>) -> Option<(&DriverManifest, &WifiCapabilities, Arc<dyn Driver>)> {
        let (manifest, spec, driver) = self.driver_for_kind(DeviceKind::AccessPoint, model)?;
        let wifi = spec.wifi.as_ref()?;
        Some((manifest, wifi, driver))
    }

    /// Looks up the driver of `model` when its adopted units follow the plan (#259,
    /// [`crate::PortsSupport::Follows`]).
    pub fn ports_driver(&self, model: Option<&str>) -> Option<(&DriverManifest, Arc<dyn Driver>)> {
        let (manifest, spec, driver) = self.driver_for(model)?;
        (spec.ports == crate::PortsSupport::Follows).then_some((manifest, driver))
    }

    /// Looks up the driver of `model` when its adopted units serve a speed test (#417).
    pub fn speed_driver(&self, model: Option<&str>) -> Option<(&DriverManifest, Arc<dyn Driver>)> {
        let (manifest, spec, driver) = self.driver_for(model)?;
        spec.speed_test.then_some((manifest, driver))
    }

    /// Looks up the driver of `model` when its adopted units tell what a device on their Wi-Fi hears (#421).
    pub fn hearing_driver(&self, model: Option<&str>) -> Option<(&DriverManifest, Arc<dyn Driver>)> {
        let (manifest, spec, driver) = self.driver_for(model)?;
        spec.hears.then_some((manifest, driver))
    }

    /// What the first registered driver that knows the DHCP hostname `hostname` takes it for.
    pub fn recognise_hostname(&self, hostname: &str) -> Option<crate::Recognised> {
        self.drivers.iter().find_map(|driver| driver.recognise_hostname(hostname))
    }

    /// Every factory/fallback probe declared by registered drivers.
    pub fn factory_probes(&self) -> impl Iterator<Item = (&DriverManifest, FactoryProbe, Arc<dyn Driver>)> {
        self.catalog.manifests.iter().zip(&self.drivers).flat_map(|(manifest, driver)| {
            manifest.factory_probes.iter().copied().map(move |probe| (manifest, probe, driver.clone()))
        })
    }

    /// Every registered driver that probes a served LAN address when SNMP does not answer.
    pub fn lan_probes(&self) -> impl Iterator<Item = (&DriverManifest, Arc<dyn Driver>)> {
        self.catalog
            .manifests
            .iter()
            .zip(&self.drivers)
            .filter(|(manifest, _)| manifest.probes_lan)
            .map(|(manifest, driver)| (manifest, driver.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{FeatureSupport, ModelPattern};

    #[test]
    fn catalog_matches_exact_before_prefix_and_distinguishes_kinds() {
        let mut ap = ModelSpec::confirmed(ModelPattern::exact("Acme AP"), DeviceKind::AccessPoint, &["1.0"]);
        ap.wifi = Some(WifiCapabilities {
            group_vlans: FeatureSupport::Unsupported,
            fast_handover: FeatureSupport::Unsupported,
            restores_hand_edits: false,
            reads_clients: false,
        });
        let mut switch = ModelSpec::confirmed(ModelPattern::prefix("Acme"), DeviceKind::Switch, &["1.0"]);
        switch.mac_authentication = MacAuthSupport::Unsupported;
        switch.lldp_numeric_ports = Some(8);

        let catalog = Catalog::from_manifests(vec![DriverManifest::new("acme", vec![ap, switch])]);

        assert_eq!(catalog.mac_authentication(Some("Acme AP")), MacAuthSupport::Unsupported);
        assert_eq!(catalog.mac_authentication(Some("Acme Switch")), MacAuthSupport::Unsupported);
        assert_eq!(catalog.lldp_numeric_ports(Some("Acme Switch")), Some(8));
        assert!(catalog.wifi_capabilities(Some("Acme AP")).is_some());
        assert!(catalog.wifi_capabilities(Some("Acme Switch")).is_none());
        assert!(catalog.lookup_for_kind(DeviceKind::AccessPoint, Some("Acme Switch")).is_none());
        assert!(catalog.lookup_for_kind(DeviceKind::Switch, Some("Acme AP")).is_none());
    }
}
