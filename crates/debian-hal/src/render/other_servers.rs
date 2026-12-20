//! Other DHCP servers blocked (pure, #312): from Activate on, when the DHCP area says so
//! (`block_other_servers`), the box's DHCP server is the only one on its LAN. Every DHCPv4 server's
//! answer (UDP from port 67 to port 68) and every IPv6 router advertisement (ICMPv6 type 134) that
//! comes in on a served port or on the box's own radio is dropped there, in the `netdev` table's
//! `ingress_<port>` chain of the black hole ([`super::black_hole`]), after its rules. So it reaches
//! nothing: not the box, and not a device behind another port, since the bridge never sees it. The
//! box's own answers go out, which no ingress hook sees.
//!
//! **A frame tagged with a VLAN** is dropped too: the kernel takes the tag off before any ingress
//! hook runs (a NIC that offloads it does so itself), so the rule sees the IP packet inside, on the
//! untagged LAN and on every group VLAN alike. A frame tagged twice isn't looked into.
//!
//! What is dropped is logged first, as the black hole logs, at most [`LOG_PER_MINUTE`] a minute per
//! port and kind, with the prefix [`LOG_PREFIX`].
//!
//! The probe's socket, which reads the offers on each served port, sees a frame before the ingress
//! hook does, so the HAL still hears another router there, and reports it ([`crate::probe`]).

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{
    black_hole,
    nftables::{DHCP_CLIENT, DHCP_SERVER, Table, drop, is, payload},
};

/// The prefix of each line it logs.
pub const LOG_PREFIX: &str = "wrenway other server: ";

/// How many of the frames it drops each port logs, at most, of each kind: [`LOG_PER_MINUTE`] a
/// minute after a burst of [`LOG_BURST`].
pub const LOG_PER_MINUTE: u32 = 10;
pub const LOG_BURST: u32 = 5;

/// Adds the rules that drop other DHCP servers' answers and router advertisements to the ingress
/// chain of each interface in `hooked` in `netdev`, the black hole's table: the served ports plugged
/// in now and the box's own radio. A cut port, which carries nothing, is in none of them.
pub fn block(netdev: &mut Table, hooked: &BTreeSet<String>) {
    for chain in netdev.chains.iter_mut().filter(|c| hooked.iter().any(|i| c.name == black_hole::ingress(i))) {
        chain.rules.extend(rules());
    }
}

/// The rules, in order: each kind logged, then dropped.
fn rules() -> Vec<Vec<Value>> {
    let answer =
        || vec![is(payload("udp", "sport"), json!(DHCP_SERVER)), is(payload("udp", "dport"), json!(DHCP_CLIENT))];
    let advertisement = || vec![is(payload("icmpv6", "type"), json!("nd-router-advert"))];
    [answer, advertisement]
        .iter()
        .flat_map(|kind| [[kind(), logged()].concat(), [kind(), vec![drop()]].concat()])
        .collect()
}

fn logged() -> Vec<Value> {
    vec![
        json!({"limit": {"rate": LOG_PER_MINUTE, "per": "minute", "burst": LOG_BURST}}),
        json!({"log": {"prefix": LOG_PREFIX}}),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::nftables::{Chain, Family};

    fn netdev(desired: &crate::render::Desired) -> Table {
        let firewall = crate::render::render(desired, &crate::render::tests::ports()).unwrap().firewall.unwrap();
        firewall.tables.into_iter().find(|t| t.family == Family::Netdev).expect("the netdev table")
    }

    fn chain<'a>(table: &'a Table, name: &str) -> &'a Chain {
        table.chains.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no chain {name}"))
    }

    fn blocking(radio: &[&str], cut: &[u32]) -> crate::render::Desired {
        let mut desired = crate::render::tests::desired(Some(1), &[1, 2, 3]);
        desired.dhcp.block_other_servers = true;
        desired.radio = radio.iter().map(|r| r.to_string()).collect();
        desired.reachability = Some(wrenway_hal::Reachability {
            black_hole_ports: cut.to_vec(),
            ..crate::render::nftables::tests::reachability()
        });
        desired
    }

    #[test]
    fn each_served_port_and_the_radio_log_and_drop_another_dhcp_servers_answers_and_router_advertisements() {
        let netdev = netdev(&blocking(&["wlan0"], &[]));

        let answer = || vec![is(payload("udp", "sport"), json!(67)), is(payload("udp", "dport"), json!(68))];
        let advertisement = || vec![is(payload("icmpv6", "type"), json!("nd-router-advert"))];
        let logged = vec![
            json!({"limit": {"rate": 10, "per": "minute", "burst": 5}}),
            json!({"log": {"prefix": "wrenway other server: "}}),
        ];
        for interface in ["wp2", "wp3", "wlan0"] {
            let rules = &chain(&netdev, &format!("ingress_{interface}")).rules;
            assert_eq!(
                rules[2..],
                [
                    [answer(), logged.clone()].concat(),
                    [answer(), vec![drop()]].concat(),
                    [advertisement(), logged.clone()].concat(),
                    [advertisement(), vec![drop()]].concat(),
                ],
                "after the black hole's, on {interface}"
            );
        }
        assert!(
            !netdev.chains.iter().any(|c| c.name.ends_with("wp1")),
            "port 1 is the WAN, where the box's own client asks"
        );
    }

    #[test]
    fn nothing_is_blocked_on_the_way_out_or_until_the_dhcp_area_says_so() {
        let blocked = netdev(&blocking(&[], &[]));
        let mut before = blocking(&[], &[]);
        before.dhcp.block_other_servers = false;

        assert_eq!(
            chain(&blocked, "egress_wp2").rules.len(),
            1,
            "the black hole's alone: the box's own answers go out"
        );
        assert_eq!(chain(&netdev(&before), "ingress_wp2").rules.len(), 2, "the black hole's alone, before Activate");
    }

    #[test]
    fn a_cut_port_still_drops_everything_and_nothing_more() {
        let netdev = netdev(&blocking(&[], &[3]));

        assert_eq!(chain(&netdev, "ingress_wp3").rules.len(), 2);
        assert_eq!(chain(&netdev, "ingress_wp2").rules.len(), 6);
    }
}
