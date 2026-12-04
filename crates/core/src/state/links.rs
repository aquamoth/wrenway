//! The links people set (#149): the owner confirms a link the appliance worked out, or sets one by
//! hand where it got one wrong or couldn't see it. Both are intent, so they are in a revision; how
//! the network is cabled stays the appliance's to work out ([`crate::wiring`]), with these as one
//! more input.

use serde::{Deserialize, Serialize};

use super::InfrastructureId;

/// A port on an item of infrastructure: an end of a link, or a device's attachment point.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ItemPort {
    /// The item, by its id: `appliance` for the appliance itself.
    #[schema(value_type = String, example = "appliance")]
    pub item: InfrastructureId,
    /// The port on it, by the number printed on it (a switch's bridge port number, which small
    /// switches print); absent where the appliance can't tell which (an inferred switch's, a switch
    /// that hasn't answered over SNMP, or an access point's Wi-Fi).
    #[serde(default)]
    pub port: Option<u32>,
}

/// A link's two ends: the one nearer the appliance first, then the other.
pub type Ends = [ItemPort; 2];

/// What the owner said about the links.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LinkIntent {
    /// The links the appliance worked out that the owner confirmed, by their ends. A confirmation
    /// counts while the appliance works out a link with exactly these ends; should it work out
    /// another there (a cable moved), that one is unconfirmed until the owner confirms it too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub confirmed: Vec<Ends>,
    /// The links the owner set by hand, by their ends. Each wins over what the appliance works out:
    /// it takes the place of any link on either of its ports, and of any other link to its farther
    /// end's item, which has one way up. It stays, whatever a new reading says, until the owner sets
    /// another there or rolls back. No two of them share a port or a farther end's item.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_hand: Vec<Ends>,
}

impl LinkIntent {
    pub fn is_empty(&self) -> bool {
        self.confirmed.is_empty() && self.by_hand.is_empty()
    }
}

/// Whether a link with ends `a` can't be there together with one with ends `b`: they share a port
/// (a port has one link), or lead to the same item from its nearer end (an item hangs off one link).
pub fn clash(a: &Ends, b: &Ends) -> bool {
    let shares_a_port = a.iter().any(|x| x.port.is_some() && b.iter().any(|y| x == y));
    shares_a_port || a[1].item == b[1].item
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(item: &str, port: Option<u32>) -> ItemPort {
        ItemPort { item: InfrastructureId(item.into()), port }
    }

    #[test]
    fn two_links_clash_on_a_shared_port_or_a_shared_farther_item() {
        let hall_on_3 = [at("appliance", Some(3)), at("1", Some(8))];

        assert!(clash(&hall_on_3, &[at("appliance", Some(3)), at("2", Some(1))]), "the box's port 3");
        assert!(clash(&hall_on_3, &[at("2", Some(4)), at("1", Some(8))]), "the hall switch's port 8");
        assert!(clash(&hall_on_3, &[at("appliance", Some(2)), at("1", Some(7))]), "the hall switch hangs off one");
        assert!(!clash(&hall_on_3, &[at("1", Some(2)), at("2", Some(1))]), "the desk switch on the hall switch");
        assert!(!clash(&[at("1", Some(2)), at("3", None)], &[at("1", Some(4)), at("2", None)]), "no port is no port");
    }
}
