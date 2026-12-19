//! The anomalies the owner accepted (#151): where the network doesn't carry out the appliance's plan
//! ([`crate::plan`]) because of a limitation the household may live with, the owner may accept it,
//! which closes it. That is intent, so it is in a revision; which anomalies there are stays the
//! appliance's to work out. A fault can't be accepted: it clears itself once the appliance no longer
//! sees it (#159).

use serde::{Deserialize, Serialize};

use super::ItemPort;

/// What kind of anomaly it is: what in the plan isn't carried out. Each kind is on an item, or on one
/// of its ports. A kind is a limitation the owner may choose to live with, which names what accepting
/// it keeps ([`AnomalyKind::keep`]), or a fault, which can't be accepted and clears itself once fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnomalyKind {
    /// A reported switch or access point that doesn't put devices on their group's VLAN: a device
    /// connected on it while it had never asked the appliance's RADIUS server, so its devices are on
    /// the LAN untagged, kept apart by their group subnets only. On the item. A limitation.
    NoGroupVlan,
    /// Several devices share one port of a reported switch (an inferred switch is on it), so the
    /// switch can't put each on its group's VLAN. On the port. A limitation.
    SharedPort,
    /// A cable runs slower than both its ends can (a worn cable, or a bad port): on the port it leaves,
    /// nearer the appliance, of the box or of a reported switch. A fault.
    SlowCable,
    /// A port of a reported switch whose VLAN settings, read back over SNMP, aren't what its
    /// hand-setup steps say for its role. On the port. A fault.
    VlanSettings,
    /// A port of a reported switch still carries a switch or an access point in the Black hole, its
    /// link up; or a reported access point still has one on its Wi-Fi, an extender (#180). On the
    /// port, or on the access point. A fault: it clears once the port is down, or the access point no
    /// longer lists it among its Wi-Fi clients.
    BlackHoleLink,
    /// The box drops what comes in tagged on one of its ports, since the port doesn't carry the
    /// VLAN (#192): on the switch or access point that sends it, or that the device sending it is
    /// behind; else on the box's port. A fault: it clears once the HAL no longer hears it.
    DroppedVlan,
    /// A reported switch or access point whose management answers the box on the LAN untagged, though
    /// its steps move it onto the Infrastructure network's VLAN (#199). On the item. A fault: it
    /// clears once the box hears it on that VLAN.
    ManagementVlan,
    /// The box's own radio refused the household's Wi-Fi (#273): it doesn't come up. On the
    /// appliance. A fault: it clears once the radio takes it.
    WifiRefused,
}

impl AnomalyKind {
    /// How an id writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            AnomalyKind::NoGroupVlan => "no_group_vlan",
            AnomalyKind::SharedPort => "shared_port",
            AnomalyKind::SlowCable => "slow_cable",
            AnomalyKind::VlanSettings => "vlan_settings",
            AnomalyKind::BlackHoleLink => "black_hole_link",
            AnomalyKind::DroppedVlan => "dropped_vlan",
            AnomalyKind::ManagementVlan => "management_vlan",
            AnomalyKind::WifiRefused => "wifi_refused",
        }
    }

    /// For a limitation the owner may choose to live with, what accepting it keeps, as its button
    /// says; `None` for a fault, which can't be accepted.
    pub fn keep(self) -> Option<&'static str> {
        match self {
            AnomalyKind::NoGroupVlan => Some("Keep apart by address only"),
            AnomalyKind::SharedPort => Some("Leave them on one port"),
            AnomalyKind::SlowCable
            | AnomalyKind::VlanSettings
            | AnomalyKind::BlackHoleLink
            | AnomalyKind::DroppedVlan
            | AnomalyKind::ManagementVlan
            | AnomalyKind::WifiRefused => None,
        }
    }
}

/// Which anomaly it is: its kind, and the item or port it is on. It stays the same while the anomaly
/// is there, and comes back the same should it come again, so an accepted one stays closed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnomalyKey {
    pub kind: AnomalyKind,
    /// The item it is on, with no port, or the port of the item.
    pub on: ItemPort,
}

impl AnomalyKey {
    /// Its id, as clients name it: its kind and what it is on, `shared_port:1:3` (port 3 of item 1),
    /// `no_group_vlan:1` (item 1).
    pub fn id(&self) -> String {
        match self.on.port {
            Some(port) => format!("{}:{}:{port}", self.kind.as_str(), self.on.item),
            None => format!("{}:{}", self.kind.as_str(), self.on.item),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::InfrastructureId;

    #[test]
    fn an_anomalys_id_is_its_kind_and_the_item_or_port_it_is_on() {
        let on = |port| ItemPort { item: InfrastructureId("1".into()), port };

        assert_eq!(AnomalyKey { kind: AnomalyKind::SharedPort, on: on(Some(3)) }.id(), "shared_port:1:3");
        assert_eq!(AnomalyKey { kind: AnomalyKind::NoGroupVlan, on: on(None) }.id(), "no_group_vlan:1");
    }
}
