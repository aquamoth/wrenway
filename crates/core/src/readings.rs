//! What the appliance reads over SNMP from each switch and access point found, to work out the
//! wiring ([`crate::wiring`]): its ports with their speeds and states, its LLDP neighbours, and its
//! forwarding table. What is read is observed, never set: the engine keeps the latest reading of
//! each in memory ([`crate::observations::Readings`]), and reads each again every few minutes
//! ([`crate::engine::READ_EVERY`]).
//!
//! **Its ports are its bridge ports**, numbered as BRIDGE-MIB numbers them (`dot1dBasePort`), which
//! is the number LLDP-MIB names a port by too (`lldpRemLocalPortNum`) and, on small switches, the
//! number printed on it. `dot1dBasePortIfIndex` says which interface (`ifIndex`) each is, whose
//! `ifOperStatus` and `ifHighSpeed` say whether its link is up and what it runs at. One with no bridge
//! port table has its Ethernet and Wi-Fi interfaces as its ports, by their `ifIndex`. Only a
//! physical port or a radio is a port, by its interface's `ifType`: a link aggregation group
//! (`ieee8023adLag`), which many switches list as a bridge port of its own, a VLAN interface, the
//! CPU and the loopback are none (#190).
//!
//! **What a port and the far end both can do** comes from MAU-MIB, where the switch answers it: the
//! speeds the port advertised while negotiating its link (`ifMauAutoNegCapAdvertisedBits`) and those
//! it heard the far end advertise (`ifMauAutoNegCapReceivedBits`); the fastest in both is what the
//! cable could run at, so one slower is a slow cable ([`crate::plan`]). Many switches don't answer
//! it, and then nobody can tell.
//!
//! **Its forwarding table** is Q-BRIDGE-MIB's (`dot1qTpFdbTable`), as a VLAN-aware switch keeps it,
//! or BRIDGE-MIB's (`dot1dTpFdbTable`) when that one is empty; only `learned` entries count: an
//! address someone behind that port sent from. **Its LLDP neighbours** are `lldpRemTable`'s: the
//! neighbour's chassis id, when it is a hardware address, and its own port, when its port id names
//! one by number.
//!
//! **Its Wi-Fi clients and their signal** are read only from an access point (one with a Wi-Fi
//! radio, `ifType` 71), from the first of [`STATION_TABLES`] that lists any. No standard MIB has
//! them: IEEE 802.11's `dot11` tables have no signal per client and are rarely filled in, and each
//! make keeps its own table, or none (many stock access points answer no SNMP at all, and OpenWrt
//! tells it over ubus instead). The tables read are MikroTik's (MIKROTIK-MIB): RouterOS's wireless
//! registration table (`mtxrWlRtabTable`) and RouterOS 7's `wifi` package's
//! (`mtxrWifiRegistrationTable`), each a client's signal in dBm, indexed by its hardware address
//! and the radio's `ifIndex`. Another make's table is one more entry there. An access point that
//! answers none still has its Wi-Fi clients on its radio by its forwarding table, with no signal
//! ([`crate::wiring`]).
//!
//! **Its VLAN settings**, where it tells them (#153), are Q-BRIDGE-MIB's: each port's `dot1qPvid`,
//! and for each VLAN the ports set up to send it (`dot1qVlanStaticEgressPorts`) and those of them
//! that send it untagged (`dot1qVlanStaticUntaggedPorts`). The static table is what was set by hand,
//! not what MAC authentication put a port on since. Many switches don't answer these (the newer
//! IEEE8021-Q-BRIDGE-MIB isn't read), and one that doesn't is simply not checked against its
//! hand-setup steps ([`crate::plan`]).

pub use wrenway_adoption::{
    reading::{ItemReading, Learned, Neighbour, Octets, PortVlans, PortsReading, ReadPort, Station},
    snmp::{STATION_TABLES, StationTable, read_ports, read_wiring as read},
};

#[cfg(test)]
use wrenway_adoption::snmp::trailing_number;

#[cfg(test)]
mod tests {
    use std::{net::Ipv4Addr, time::Duration};

    use tokio::net::UdpSocket;
    use wrenway_snmp::{Agent, Client, Kind, Neighbour as Heard, Oid, Port, Value, Vlans, mib};

    use super::*;

    const HALL: [u8; 6] = [2, 0, 0, 0, 0, 0x21];
    const DESK: [u8; 6] = [2, 0, 0, 0, 0, 0x22];
    const TABLET: [u8; 6] = [2, 0, 0, 0, 0, 0x01];
    const APPLIANCE: [u8; 6] = [2, 0, 0, 0, 0, 0xfe];

    /// A client of `agent`, answering on a free port of 127.0.0.1.
    async fn serving(agent: Agent) -> Client {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let at = socket.local_addr().unwrap();
        tokio::spawn(agent.serve(socket));
        Client::connect(at, wrenway_snmp::PUBLIC, Duration::from_secs(2)).await.unwrap()
    }

    fn port(speed: Option<u32>, learned: &[[u8; 6]], neighbour: Option<Heard>) -> Port {
        Port { speed_mbps: speed, learned: learned.to_vec(), neighbour, ..Port::default() }
    }

    fn vlans(pvid: u16, tagged: &[u16], untagged: &[u16]) -> Option<Vlans> {
        Some(Vlans { pvid, tagged: tagged.to_vec(), untagged: untagged.to_vec() })
    }

    #[tokio::test]
    async fn a_switch_that_tells_its_vlan_settings_reads_with_each_ports_pvid_and_vlans() {
        // The hall switch with nine ports, so its port lists take two octets: its port 9 a trunk (the
        // LAN untagged, VLANs 10 and 20 tagged); port 1 put on VLAN 20 by hand; the rest as it came.
        let mut ports: Vec<Port> = (1..=9).map(|_| Port { vlans: Some(Vlans::default()), ..Port::default() }).collect();
        ports[8].vlans = vlans(1, &[10, 20], &[1]);
        ports[0].vlans = vlans(20, &[], &[20]);
        let client = serving(Agent::wired(Kind::Switch, HALL, "hall-switch", "Example GS-9", &ports)).await;

        let reading = read(&client).await.unwrap();

        let vlans = reading.vlans.expect("it tells them");
        let set = |pvid: u16, tagged: &[u16], untagged: &[u16]| PortVlans {
            pvid: Some(pvid),
            tagged: tagged.iter().copied().collect(),
            untagged: untagged.iter().copied().collect(),
        };
        assert_eq!(vlans[&9], set(1, &[10, 20], &[1]), "the trunk, in the second octet");
        assert_eq!(vlans[&1], set(20, &[], &[20]));
        assert_eq!(vlans[&2], set(1, &[], &[1]));
        assert_eq!(vlans.len(), 9);
    }

    #[tokio::test]
    async fn a_switch_that_doesnt_tell_its_vlan_settings_has_none_to_check() {
        let client =
            serving(Agent::wired(Kind::Switch, HALL, "hall-switch", "Example GS-4", &[port(None, &[], None)])).await;

        assert_eq!(read(&client).await.unwrap().vlans, None);
    }

    #[tokio::test]
    async fn the_simulators_switch_reads_as_its_ports_speeds_neighbours_and_learned_addresses() {
        // The hall switch, as the hardware simulator answers for it: the appliance on port 1, its
        // uplink; the desk switch on port 2, heard by LLDP; the tablet on port 3; nothing on port 4.
        let desk = Heard { chassis: DESK, port: 1, name: "desk-switch".into() };
        let ports = [
            port(Some(1000), &[APPLIANCE], None),
            port(Some(100), &[DESK], Some(desk)),
            port(Some(1000), &[TABLET], None),
            port(None, &[], None),
        ];
        let client = serving(Agent::wired(Kind::Switch, HALL, "hall-switch", "Example GS-4", &ports)).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(
            reading.ports,
            vec![
                ReadPort { port: 1, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
                ReadPort { port: 2, speed_mbps: Some(100), both_can_mbps: None, wifi: false },
                ReadPort { port: 3, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
                ReadPort { port: 4, speed_mbps: None, both_can_mbps: None, wifi: false },
            ]
        );
        assert_eq!(
            reading.neighbours,
            vec![Neighbour {
                port: 2,
                chassis: Some("02:00:00:00:00:22".into()),
                far_port: Some(1),
                name: Some("desk-switch".into()),
            }]
        );
        let mut learned: Vec<(String, u32)> =
            reading.learned.into_iter().map(|l| (l.hardware_address, l.port)).collect();
        learned.sort();
        assert_eq!(
            learned,
            [("02:00:00:00:00:01".into(), 3), ("02:00:00:00:00:22".into(), 2), ("02:00:00:00:00:fe".into(), 1)],
            "learned entries only: not its own address"
        );
    }

    #[tokio::test]
    async fn a_switch_that_answers_mau_mib_tells_the_fastest_speed_it_and_the_far_end_both_advertise() {
        // The hall switch: the desk switch on port 2 at 100 Mbit/s, although both advertise up to 1
        // Gbit/s; the tablet on port 3, whose NIC advertises up to 100 Mbit/s; port 1 tells nothing of
        // what it advertises, and port 4 heard nothing from a far end.
        let advertising = |speed, can: &[u32], partner: &[u32]| Port {
            advertised_mbps: can.into(),
            partner_mbps: partner.into(),
            ..port(Some(speed), &[], None)
        };
        let ports = [
            port(Some(1000), &[APPLIANCE], None),
            advertising(100, &[10, 100, 1000], &[10, 100, 1000]),
            advertising(100, &[10, 100, 1000], &[10, 100]),
            advertising(1000, &[10, 100, 1000], &[]),
        ];
        let client = serving(Agent::wired(Kind::Switch, HALL, "hall-switch", "Example GS-4", &ports)).await;

        let reading = read(&client).await.unwrap();

        let both_can: Vec<Option<u32>> = reading.ports.iter().map(|p| p.both_can_mbps).collect();
        assert_eq!(both_can, [None, Some(1000), Some(100), None]);
    }

    #[tokio::test]
    async fn an_access_points_radio_is_a_port_of_its_own() {
        let ports = [port(Some(1000), &[APPLIANCE], None), Port { wifi: true, ..port(Some(866), &[TABLET], None) }];
        let client = serving(Agent::wired(Kind::AccessPoint, DESK, "attic-ap", "Example AP-2", &ports)).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(reading.ports[1], ReadPort { port: 2, speed_mbps: Some(866), both_can_mbps: None, wifi: true });
        assert!(reading.learned.contains(&Learned { hardware_address: "02:00:00:00:00:01".into(), port: 2 }));
        assert_eq!(reading.stations, vec![], "it lists no Wi-Fi clients of its own");
    }

    #[tokio::test]
    async fn an_access_point_that_lists_its_wifi_clients_as_routeros_does_reads_with_their_signal() {
        // The attic access point, a RouterOS one: the tablet close by on its radio, the phone far off.
        const PHONE: [u8; 6] = [2, 0, 0, 0, 0, 0x05];
        let radio =
            Port { wifi: true, stations: vec![(TABLET, -48), (PHONE, -77)], ..port(Some(866), &[TABLET, PHONE], None) };
        let ports = [port(Some(1000), &[APPLIANCE], None), radio];
        let client = serving(Agent::wired(Kind::AccessPoint, DESK, "attic-ap", "Example AP-2", &ports)).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(
            reading.stations,
            vec![
                Station { hardware_address: "02:00:00:00:00:01".into(), signal_dbm: -48 },
                Station { hardware_address: "02:00:00:00:00:05".into(), signal_dbm: -77 },
            ]
        );
    }

    #[tokio::test]
    async fn routeros_7s_wifi_package_lists_its_clients_in_a_table_of_its_own() {
        let phone: Vec<u32> = [2, 0, 0, 0, 0, 5].into();
        let agent = Agent::new([
            (Oid::new(mib::IF_TYPE).child(&[1]), Value::Integer(mib::ETHERNET)),
            (Oid::new(mib::IF_TYPE).child(&[2]), Value::Integer(mib::WIFI)),
            (Oid::new(mib::MTXR_WIFI_REGISTRATION_SIGNAL).child(&[&phone[..], &[2]].concat()), Value::Integer(-61)),
        ]);
        let client = serving(agent).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(reading.stations, vec![Station { hardware_address: "02:00:00:00:00:05".into(), signal_dbm: -61 }]);
    }

    #[tokio::test]
    async fn a_switch_is_never_asked_for_wifi_clients() {
        // A switch with no radio that answers a registration table all the same.
        let tablet: Vec<u32> = TABLET.iter().map(|b| u32::from(*b)).collect();
        let agent = Agent::new([
            (Oid::new(mib::IF_TYPE).child(&[1]), Value::Integer(mib::ETHERNET)),
            (Oid::new(mib::MTXR_WL_RTAB_STRENGTH).child(&[&tablet[..], &[1]].concat()), Value::Integer(-40)),
        ]);
        let client = serving(agent).await;

        assert_eq!(read(&client).await.unwrap().stations, vec![]);
    }

    #[tokio::test]
    async fn a_switch_without_q_bridge_mib_or_a_bridge_port_table_reads_from_bridge_mib_and_its_interfaces() {
        // An older switch: BRIDGE-MIB's forwarding table, indexed by the address alone, and no bridge
        // port table, so its interfaces are its ports; its LLDP names ports by name.
        let row = |column: &[u32], index: &[u32]| Oid::new(column).child(index);
        let tablet: Vec<u32> = TABLET.iter().map(|b| u32::from(*b)).collect();
        let own: Vec<u32> = HALL.iter().map(|b| u32::from(*b)).collect();
        let agent = Agent::new([
            (row(mib::IF_TYPE, &[1]), Value::Integer(mib::ETHERNET)),
            (row(mib::IF_TYPE, &[2]), Value::Integer(mib::ETHERNET)),
            (row(mib::IF_TYPE, &[24]), Value::Integer(24)),
            (row(mib::IF_OPER_STATUS, &[1]), Value::Integer(mib::UP)),
            (row(mib::IF_OPER_STATUS, &[2]), Value::Integer(mib::DOWN)),
            (row(mib::IF_HIGH_SPEED, &[1]), Value::Gauge(1000)),
            (row(mib::IF_HIGH_SPEED, &[2]), Value::Gauge(1000)),
            (row(mib::DOT1D_TP_FDB_PORT, &tablet), Value::Integer(1)),
            (row(mib::DOT1D_TP_FDB_STATUS, &tablet), Value::Integer(mib::LEARNED)),
            (row(mib::DOT1D_TP_FDB_PORT, &own), Value::Integer(0)),
            (row(mib::DOT1D_TP_FDB_STATUS, &own), Value::Integer(mib::SELF)),
            (row(mib::LLDP_REM_CHASSIS_ID_SUBTYPE, &[7, 1, 3]), Value::Integer(mib::CHASSIS_MAC)),
            (row(mib::LLDP_REM_CHASSIS_ID, &[7, 1, 3]), Value::Bytes(DESK.to_vec())),
            (row(mib::LLDP_REM_PORT_ID_SUBTYPE, &[7, 1, 3]), Value::Integer(5)),
            (row(mib::LLDP_REM_PORT_ID, &[7, 1, 3]), Value::text("gi8")),
        ]);
        let client = serving(agent).await;

        let reading = read(&client).await.unwrap();

        assert_eq!(
            reading.ports,
            vec![
                ReadPort { port: 1, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
                ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: false },
            ],
            "a port whose link is down runs at no speed, whatever it says"
        );
        assert_eq!(reading.learned, vec![Learned { hardware_address: "02:00:00:00:00:01".into(), port: 1 }]);
        assert_eq!(reading.neighbours[0].far_port, Some(8));
        assert_eq!(reading.neighbours[0].name, None);
    }

    #[tokio::test]
    async fn a_switchs_link_aggregation_groups_are_no_ports() {
        // As a GS1900-class switch answered on the box (#190): ten Gigabit Ethernet ports, interfaces
        // 1 to 10, each a bridge port of the same number; and eight link aggregation groups,
        // interfaces 1000 to 1007, bridge ports too, not present, with no hardware address.
        let row = |column: &[u32], index: u32| Oid::new(column).child(&[index]);
        let mut values = Vec::new();
        for n in 1..=10 {
            values.push((row(mib::IF_TYPE, n), Value::Integer(mib::ETHERNET)));
            values.push((row(mib::IF_PHYS_ADDRESS, n), Value::Bytes(vec![2, 0, 0, 0, 0, 0x30 + n as u8])));
            values.push((row(mib::IF_OPER_STATUS, n), Value::Integer(if n == 10 { mib::UP } else { mib::DOWN })));
            values.push((row(mib::IF_HIGH_SPEED, n), Value::Gauge(1000)));
            values.push((row(mib::DOT1D_BASE_PORT_IF_INDEX, n), Value::Integer(i64::from(n))));
        }
        for n in 1000..=1007 {
            values.push((row(mib::IF_TYPE, n), Value::Integer(mib::LAG)));
            values.push((row(mib::IF_PHYS_ADDRESS, n), Value::Bytes(vec![0; 6])));
            // notPresent.
            values.push((row(mib::IF_OPER_STATUS, n), Value::Integer(6)));
            values.push((row(mib::IF_HIGH_SPEED, n), Value::Gauge(0)));
            values.push((row(mib::DOT1D_BASE_PORT_IF_INDEX, n), Value::Integer(i64::from(n))));
        }
        let client = serving(Agent::new(values)).await;

        let reading = read(&client).await.unwrap();

        let ports: Vec<u32> = reading.ports.iter().map(|p| p.port).collect();
        assert_eq!(ports, (1..=10).collect::<Vec<_>>(), "its physical ports only");
        assert_eq!(reading.ports[9].speed_mbps, Some(1000));
    }

    #[tokio::test]
    async fn without_a_bridge_port_table_a_vlan_interface_the_cpu_and_a_link_aggregation_group_are_no_ports() {
        let agent = Agent::new([
            (Oid::new(mib::IF_TYPE).child(&[1]), Value::Integer(mib::ETHERNET)),
            // gigabitEthernet, as some older switches answer.
            (Oid::new(mib::IF_TYPE).child(&[2]), Value::Integer(117)),
            (Oid::new(mib::IF_TYPE).child(&[3]), Value::Integer(mib::LAG)),
            // l3ipvlan, propVirtual (the CPU), softwareLoopback.
            (Oid::new(mib::IF_TYPE).child(&[4]), Value::Integer(136)),
            (Oid::new(mib::IF_TYPE).child(&[5]), Value::Integer(53)),
            (Oid::new(mib::IF_TYPE).child(&[6]), Value::Integer(24)),
        ]);
        let client = serving(agent).await;

        let ports: Vec<u32> = read(&client).await.unwrap().ports.iter().map(|p| p.port).collect();

        assert_eq!(ports, [1, 2]);
    }

    #[tokio::test]
    async fn each_ports_byte_counters_are_read_64_bit_where_served_else_32_bit_which_wrap() {
        // A GS1900 serves both sizes; port 2's counters past what 32 bits hold.
        let gs1900 = wrenway_fakes::gs1900::Gs1900::factory(HALL, "GS1900-10HP", "V2.90", 10, Duration::ZERO);
        gs1900.agent().set_octets(2, 5_000_000_000, 1_234);
        let client = serving(gs1900.agent()).await;

        let reading = read(&client).await.unwrap();
        assert_eq!(reading.octets.len(), 10, "one for each port");
        assert_eq!(reading.octets[&2], Octets { received: 5_000_000_000, sent: 1_234, wraps: false });
        assert_eq!(reading.octets[&1], Octets { received: 0, sent: 0, wraps: false });
        assert!(reading.octets_at.is_some(), "when they were read");
        let light = read_ports(&client).await.unwrap();
        assert_eq!(light.octets[&2], reading.octets[&2]);
        assert_eq!(light.ports.iter().map(|p| p.port).collect::<Vec<_>>(), (1..=10).collect::<Vec<_>>());
        assert_eq!(light.poe.len(), 8, "with its PoE");

        // A GS108T serves the 32-bit ones alone: what is left past 2^32.
        let gs108t = wrenway_fakes::gs108t::Gs108t::factory(DESK, 8);
        gs108t.wire(&vec![port(Some(1000), &[], None); 8]);
        gs108t.agent().communities([(wrenway_snmp::PUBLIC, wrenway_snmp::Access::ReadOnly)]);
        gs108t.agent().set_octets(2, 5_000_000_000, 1_234);
        let client = serving(gs108t.agent()).await;

        let reading = read(&client).await.unwrap();
        assert_eq!(reading.octets[&2], Octets { received: 5_000_000_000 - (1 << 32), sent: 1_234, wraps: true });
    }

    #[tokio::test]
    async fn a_ports_counters_rise_at_the_rate_it_carries() {
        let agent = Agent::wired(Kind::Switch, HALL, "hall", "Example GS-5", &[port(Some(1000), &[], None)]);
        agent.counts_octets(true);
        agent.traffic(1, 80_000_000, 8_000_000);
        let client = serving(agent).await;

        let first = read_ports(&client).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let second = read_ports(&client).await.unwrap();
        let seconds = (second.octets_at.unwrap() - first.octets_at.unwrap()).as_secs_f64();
        let bps = |before: u64, after: u64| (after - before) as f64 * 8.0 / seconds;
        let (received, sent) = (
            bps(first.octets[&1].received, second.octets[&1].received),
            bps(first.octets[&1].sent, second.octets[&1].sent),
        );
        assert!((received / 80_000_000.0 - 1.0).abs() < 0.05, "{received} bit/s in");
        assert!((sent / 8_000_000.0 - 1.0).abs() < 0.05, "{sent} bit/s out");
    }

    #[tokio::test]
    async fn nothing_answering_is_no_reading() {
        let free = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap().local_addr().unwrap();
        let client = Client::connect(free, wrenway_snmp::PUBLIC, Duration::from_millis(200)).await.unwrap();

        assert_eq!(read(&client).await, None);
    }

    #[test]
    fn a_port_id_names_a_port_by_the_number_at_its_end() {
        let number = |text: &str| trailing_number(text.as_bytes());
        assert_eq!(
            (number("3"), number("gi3"), number("Port 12"), number("1/0/3")),
            (Some(3), Some(3), Some(12), Some(3))
        );
        assert_eq!((number("uplink"), number("")), (None, None));
    }
}
