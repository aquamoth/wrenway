//! The interface layout from the box observations in #189, #190 and #207. This first
//! profile replays the rows common to discovery and wiring. Live link state and learned addresses come
//! from the simulator so plugging and unplugging still changes the same agent.

use std::{collections::BTreeMap, sync::LazyLock};
use wrenway_snmp::{Agent, Kind, Oid, Port, Value, mib};

#[derive(serde::Deserialize)]
struct Interfaces {
    services: i64,
    factory_links: Vec<Option<u32>>,
    configured_links: Vec<Option<u32>>,
    port_address_offsets: Vec<u32>,
    factory_aggregates: BTreeMap<u32, bool>,
    configured_aggregates: BTreeMap<u32, bool>,
}

static GS1900: LazyLock<Interfaces> =
    LazyLock::new(|| serde_json::from_str(include_str!("../profiles/gs1900-10hp.json")).unwrap());

pub(crate) fn recorded(management: [u8; 6], configured: bool) -> Agent {
    let layout = &*GS1900;
    let links = if configured { &layout.configured_links } else { &layout.factory_links };
    let ports: Vec<_> = links.iter().copied().map(|speed_mbps| Port { speed_mbps, ..Port::default() }).collect();
    gs1900(management, "GS1900-10HP", &ports, configured)
}

pub(crate) fn gs1900(management: [u8; 6], model: &str, ports: &[Port], configured: bool) -> Agent {
    let agent = Agent::wired(Kind::Switch, management, "GS1900", model, ports);
    let layout = &*GS1900;
    // Other models and tests with fewer ports keep their own wiring.
    if model != "GS1900-10HP" || ports.len() != layout.port_address_offsets.len() {
        return agent;
    }

    agent.set_value(Oid::new(mib::SYS_SERVICES), Value::Integer(layout.services));
    let row = |column: &[u32], index| Oid::new(column).child(&[index]);
    let [a, b, c, d, e, f] = management;
    let base = u64::from_be_bytes([0, 0, a, b, c, d, e, f]);
    for (index, offset) in (1..).zip(layout.port_address_offsets.iter().copied()) {
        let address = (base + u64::from(offset)).to_be_bytes();
        agent.set_value(row(mib::IF_PHYS_ADDRESS, index), Value::Bytes(address[2..].to_vec()));
    }
    let aggregates = if configured { &layout.configured_aggregates } else { &layout.factory_aggregates };
    for (&index, &addressed) in aggregates {
        // Preserve only the presence of a nonzero address on an inactive aggregate.
        let [a, b, c, d] = index.to_be_bytes();
        let address = if addressed { vec![2, 1, a, b, c, d] } else { vec![0; 6] };
        agent.set_value(row(mib::IF_TYPE, index), Value::Integer(mib::LAG));
        agent.set_value(row(mib::IF_PHYS_ADDRESS, index), Value::Bytes(address));
        agent.set_value(row(mib::IF_OPER_STATUS, index), Value::Integer(6)); // notPresent
        agent.set_value(row(mib::IF_HIGH_SPEED, index), Value::Gauge(0));
        agent.set_value(row(mib::DOT1D_BASE_PORT_IF_INDEX, index), Value::Integer(i64::from(index)));
    }
    agent
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::Ipv4Addr, time::Duration};
    use wrenway_snmp::{Client, PUBLIC};

    #[tokio::test]
    async fn both_walks_omit_management_and_only_the_configured_one_addresses_an_aggregate() {
        let management = [2, 0, 0, 0, 0, 250];

        for configured in [false, true] {
            let agent = recorded(management, configured);
            let socket = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
            let at = socket.local_addr().unwrap();
            tokio::spawn(agent.serve(socket));
            let client = Client::connect(at, PUBLIC, Duration::from_secs(2)).await.unwrap();
            let column = Oid::new(mib::IF_PHYS_ADDRESS);
            let rows = client.walk(&column, 32).await.unwrap();
            assert_eq!(rows.len(), 18);
            assert!(rows.iter().all(|(_, value)| *value != Value::Bytes(management.to_vec())));
            assert_eq!(rows[9], (column.child(&[10]), Value::Bytes(vec![2, 0, 0, 0, 1, 4])));
            assert_eq!(rows[11].0, column.child(&[1001]));
            assert_eq!(rows[11].1 != Value::Bytes(vec![0; 6]), configured);
        }
    }
}
