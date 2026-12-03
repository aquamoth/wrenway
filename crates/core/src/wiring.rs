//! The wiring (pure): how the household's network is cabled, as the appliance works it out from
//! what it hears. Facts in ([`Facts`]), the [`Wiring`] out: each of the box's ports with its speed
//! and what is on it, the links between items of infrastructure, the inferred switches, and each
//! device's attachment point and separation.
//!
//! **The rule, on each of the box's ports but the WAN's**, from who the HAL last heard there:
//!
//! - a switch or an access point the appliance knows (reported) is heard there: the port's link is to
//!   it (source `box_port`), and the devices heard there are behind it, with weak separation, since
//!   they are on the LAN untagged;
//! - else several are heard there (a device counts once whichever of its hardware addresses was
//!   heard; anything else, such as a switch or an access point nobody trusted, counts by its own
//!   address): an inferred switch is there (source `several_addresses`), and its devices have weak
//!   separation;
//! - else one device is heard there: it is alone on the port, its attachment point is the port, and
//!   its separation is strong.
//!
//! A device is where its newest hardware address that the HAL heard was last heard, so a device
//! that moves port, or comes back with another address, follows. Nothing heard is ever taken out
//! until the HAL starts again, so a device that left is still counted where it was last heard: its
//! attachment point stays where it was. The WAN's port is the internet's: nothing heard there is
//! wired.
//!
//! Later slices add a reported switch's readings over SNMP (its ports, its LLDP neighbours, its
//! forwarding table), the owner's confirmations and corrections, and the plan.

use std::collections::{BTreeMap, BTreeSet};

use wrenway_hal::{HeardAddress, PortSpeed};

use crate::{
    observations::SeenDevice,
    resources::{ItemPort, LinkSource, Separation},
    state::{DeviceId, InfrastructureId},
};

/// The appliance's own id as an item of infrastructure.
pub const APPLIANCE: &str = "appliance";

/// The appliance's own id, as an [`InfrastructureId`].
pub fn appliance() -> InfrastructureId {
    InfrastructureId(APPLIANCE.into())
}

/// What the wiring is worked out from.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    /// Every port of the box, by its number, as the HAL named them.
    pub ports: &'a [u32],
    /// The WAN's port, if there is one.
    pub wan: Option<u32>,
    /// Every hardware address the HAL heard, with the port it was last heard on.
    pub heard: &'a [HeardAddress],
    /// What each port runs at, as the HAL last reported it.
    pub speeds: &'a BTreeMap<u32, PortSpeed>,
    /// Every device.
    pub devices: &'a [SeenDevice],
    /// The switches and access points the appliance knows (reported), by id and hardware address,
    /// in the order a scan first found them.
    pub known: &'a [(InfrastructureId, String)],
}

/// How the network is cabled, as far as the appliance can tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wiring {
    /// Each of the box's ports, in order.
    pub ports: Vec<BoxPort>,
    /// Every link, in the order of the box's ports.
    pub links: Vec<Link>,
    /// Every inferred switch, in the order of the box's ports.
    pub inferred: Vec<InferredSwitch>,
    /// Each device heard on a port that isn't the WAN's: where it is, and how strongly it is kept
    /// apart there.
    pub attachments: BTreeMap<DeviceId, Attachment>,
}

impl Wiring {
    /// The box's ports whose link is to a switch or an access point the appliance knows (reported):
    /// the ports that carry every group VLAN tagged. Never one with an inferred switch, a device
    /// alone, or nothing on it, nor the WAN's: a device there can't be let tag itself into another
    /// group's VLAN.
    pub fn trunks(&self) -> Vec<u32> {
        let inferred: BTreeSet<&InfrastructureId> = self.inferred.iter().map(|i| &i.id).collect();
        self.ports
            .iter()
            .filter(|p| !p.wan && p.link.as_ref().is_some_and(|item| !inferred.contains(item)))
            .map(|p| p.port)
            .collect()
    }
}

/// One of the box's ports: what it runs at, and what is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxPort {
    pub port: u32,
    /// Whether it is the WAN's.
    pub wan: bool,
    /// The speed it runs at now, in Mbit/s.
    pub speed_mbps: Option<u32>,
    /// The fastest speed it and the far end both advertise, in Mbit/s.
    pub both_can_mbps: Option<u32>,
    /// The item its link is to: a switch, an access point or an inferred switch.
    pub link: Option<InfrastructureId>,
    /// The one device alone on it.
    pub device: Option<DeviceId>,
}

/// A link: two ends, the one nearer the box first, and where it was worked out from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub ends: [ItemPort; 2],
    pub source: LinkSource,
    pub speed_mbps: Option<u32>,
    pub both_can_mbps: Option<u32>,
}

impl Link {
    /// Its id: the end nearer the box, as `item:port`.
    pub fn id(&self) -> String {
        let [near, _] = &self.ends;
        match near.port {
            Some(port) => format!("{}:{port}", near.item),
            None => near.item.to_string(),
        }
    }
}

/// An inferred switch: several hardware addresses heard behind a port, none of them a switch or an
/// access point the appliance knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferredSwitch {
    pub id: InfrastructureId,
    /// The port it is behind.
    pub on: ItemPort,
    /// Every hardware address heard behind it.
    pub heard: Vec<String>,
}

/// Where a device is, and how strongly it is kept apart there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub point: ItemPort,
    pub separation: Separation,
    /// The speed of the cable it is on, in Mbit/s, where the appliance can tell: alone on one of the
    /// box's ports, that port's.
    pub link_speed_mbps: Option<u32>,
}

/// The id of the inferred switch behind `port` of `item`.
pub fn inferred_id(item: &InfrastructureId, port: u32) -> InfrastructureId {
    InfrastructureId(format!("inferred-{item}-{port}"))
}

/// Who is heard behind a port: a device once, whichever of its addresses; anything else by its own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Someone {
    Device(DeviceId),
    Known(InfrastructureId),
    Address(String),
}

/// The wiring the facts say.
pub fn wire(facts: Facts) -> Wiring {
    let heard: BTreeMap<&str, u32> = facts.heard.iter().map(|h| (h.hardware_address.as_str(), h.port)).collect();
    let port_of = |address: &str| heard.get(address.to_ascii_lowercase().as_str()).copied();

    // Who is behind each port: each device where its newest heard address was last heard.
    let mut behind: BTreeMap<u32, BTreeSet<Someone>> = BTreeMap::new();
    let mut taken = BTreeSet::new();
    for device in facts.devices {
        taken.extend(device.hardware_addresses.iter().map(|a| a.to_ascii_lowercase()));
        if let Some(port) = device.hardware_addresses.iter().rev().find_map(|a| port_of(a)) {
            behind.entry(port).or_default().insert(Someone::Device(device.id.clone()));
        }
    }
    for (id, address) in facts.known {
        taken.insert(address.to_ascii_lowercase());
        if let Some(port) = port_of(address) {
            behind.entry(port).or_default().insert(Someone::Known(id.clone()));
        }
    }
    for h in facts.heard {
        if !taken.contains(&h.hardware_address.to_ascii_lowercase()) {
            behind.entry(h.port).or_default().insert(Someone::Address(h.hardware_address.to_ascii_lowercase()));
        }
    }

    let mut wiring = Wiring::default();
    for &port in facts.ports {
        let speed = facts.speeds.get(&port);
        let speed_mbps = speed.and_then(|s| s.speed_mbps);
        let both_can_mbps = speed.and_then(both_can);
        let mut box_port =
            BoxPort { port, wan: Some(port) == facts.wan, speed_mbps, both_can_mbps, link: None, device: None };
        let here = ItemPort { item: appliance(), port: Some(port) };
        let everyone = match box_port.wan {
            true => BTreeSet::new(),
            false => behind.remove(&port).unwrap_or_default(),
        };
        let devices =
            || everyone.iter().filter_map(|s| if let Someone::Device(id) = s { Some(id.clone()) } else { None });
        // The first switch or access point known, in the order a scan found them.
        let known = facts.known.iter().map(|(id, _)| id).find(|id| everyone.contains(&Someone::Known((*id).clone())));
        let mut link = |item: &InfrastructureId, source| {
            wiring.links.push(Link {
                ends: [here.clone(), ItemPort { item: item.clone(), port: None }],
                source,
                speed_mbps,
                both_can_mbps,
            });
            item.clone()
        };
        let behind_item = match (known, everyone.len()) {
            (Some(item), _) => Some(link(item, LinkSource::BoxPort)),
            (None, n) if n > 1 => {
                let id = inferred_id(&appliance(), port);
                let heard =
                    facts.heard.iter().filter(|h| h.port == port).map(|h| h.hardware_address.to_ascii_lowercase());
                wiring.inferred.push(InferredSwitch { id: id.clone(), on: here.clone(), heard: heard.collect() });
                Some(link(&id, LinkSource::SeveralAddresses))
            }
            (None, _) => None,
        };
        match &behind_item {
            Some(item) => {
                for device in devices() {
                    let point = ItemPort { item: item.clone(), port: None };
                    let attachment = Attachment { point, separation: Separation::Weak, link_speed_mbps: None };
                    wiring.attachments.insert(device, attachment);
                }
            }
            None => {
                if let Some(device) = devices().next() {
                    let attachment =
                        Attachment { point: here.clone(), separation: Separation::Strong, link_speed_mbps: speed_mbps };
                    wiring.attachments.insert(device.clone(), attachment);
                    box_port.device = Some(device);
                }
            }
        }
        box_port.link = behind_item;
        wiring.ports.push(box_port);
    }
    wiring
}

/// The fastest speed a port and the far end both advertise; `None` when either doesn't tell.
fn both_can(speed: &PortSpeed) -> Option<u32> {
    speed.advertised_mbps.iter().filter(|s| speed.partner_mbps.contains(s)).max().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLET: &str = "02:00:00:00:00:01";
    const LAPTOP: &str = "02:00:00:00:00:02";
    const HALL_SWITCH: &str = "02:00:00:00:00:21";

    fn device(id: &str, addresses: &[&str]) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: addresses.iter().map(|a| a.to_string()).collect(),
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    fn heard(on: &[(&str, u32)]) -> Vec<HeardAddress> {
        on.iter().map(|(a, port)| HeardAddress { hardware_address: a.to_string(), port: *port }).collect()
    }

    fn speeds(on: &[(u32, PortSpeed)]) -> BTreeMap<u32, PortSpeed> {
        on.iter().cloned().collect()
    }

    fn running(port: u32, speed: u32, advertised: &[u32], partner: &[u32]) -> (u32, PortSpeed) {
        (
            port,
            PortSpeed {
                port,
                speed_mbps: Some(speed),
                advertised_mbps: advertised.into(),
                partner_mbps: partner.into(),
            },
        )
    }

    /// The household: a box with four ports, the WAN on port 1.
    fn wired(heard: &[HeardAddress], devices: &[SeenDevice], known: &[(InfrastructureId, String)]) -> Wiring {
        wire(Facts { ports: &[1, 2, 3, 4], wan: Some(1), heard, speeds: &BTreeMap::new(), devices, known })
    }

    fn on_the_box(port: u32) -> ItemPort {
        ItemPort { item: appliance(), port: Some(port) }
    }

    fn port(wiring: &Wiring, number: u32) -> &BoxPort {
        wiring.ports.iter().find(|p| p.port == number).unwrap()
    }

    #[test]
    fn a_device_alone_on_a_port_is_attached_to_it_with_strong_separation_and_the_ports_speed() {
        let wiring = wire(Facts {
            ports: &[1, 2],
            wan: Some(1),
            heard: &heard(&[(TABLET, 2)]),
            speeds: &speeds(&[running(2, 1000, &[1000, 100], &[1000, 100])]),
            devices: &[device("1", &[TABLET])],
            known: &[],
        });

        assert_eq!(
            wiring.attachments[&DeviceId("1".into())],
            Attachment { point: on_the_box(2), separation: Separation::Strong, link_speed_mbps: Some(1000) }
        );
        assert_eq!(
            port(&wiring, 2),
            &BoxPort {
                port: 2,
                wan: false,
                speed_mbps: Some(1000),
                both_can_mbps: Some(1000),
                link: None,
                device: Some(DeviceId("1".into())),
            }
        );
        assert!(wiring.links.is_empty(), "a device is no item of infrastructure: it has an attachment point, no link");
        assert!(wiring.inferred.is_empty());
    }

    #[test]
    fn only_a_port_whose_link_is_to_a_reported_switch_carries_the_group_vlans() {
        let hall = InfrastructureId("1".into());
        const PRINTER: &str = "02:00:00:00:00:03";
        let wiring = wired(
            &heard(&[(HALL_SWITCH, 2), (TABLET, 2), (LAPTOP, 3), (PRINTER, 3)]),
            &[device("1", &[TABLET]), device("2", &[LAPTOP]), device("3", &[PRINTER])],
            &[(hall, HALL_SWITCH.into())],
        );
        let alone = wired(&heard(&[(TABLET, 4)]), &[device("1", &[TABLET])], &[]);

        assert_eq!(wiring.trunks(), [2], "port 3 has an inferred switch on it");
        assert_eq!(alone.trunks(), Vec::<u32>::new(), "a device alone on a port tags nothing");
    }

    #[test]
    fn a_reported_switch_on_a_port_is_its_link_and_the_devices_behind_it_have_weak_separation() {
        let hall = InfrastructureId("1".into());
        let wiring = wired(
            &heard(&[(HALL_SWITCH, 3), (TABLET, 3), (LAPTOP, 3)]),
            &[device("1", &[TABLET]), device("2", &[LAPTOP])],
            &[(hall.clone(), HALL_SWITCH.into())],
        );

        assert_eq!(port(&wiring, 3).link, Some(hall.clone()));
        assert_eq!(port(&wiring, 3).device, None);
        assert_eq!(wiring.links.len(), 1);
        assert_eq!(wiring.links[0].ends, [on_the_box(3), ItemPort { item: hall.clone(), port: None }]);
        assert_eq!(wiring.links[0].source, LinkSource::BoxPort);
        assert_eq!(wiring.links[0].id(), "appliance:3");
        assert!(wiring.inferred.is_empty(), "a switch the appliance knows is no inferred switch");
        for id in ["1", "2"] {
            let attachment = &wiring.attachments[&DeviceId(id.into())];
            assert_eq!(
                attachment.point,
                ItemPort { item: hall.clone(), port: None },
                "which port of it, SNMP tells later"
            );
            assert_eq!(attachment.separation, Separation::Weak, "on the LAN untagged behind a switch");
        }
    }

    #[test]
    fn a_reported_switch_alone_on_a_port_is_its_link_still() {
        let hall = InfrastructureId("1".into());
        let wiring = wired(&heard(&[(HALL_SWITCH, 2)]), &[], &[(hall.clone(), HALL_SWITCH.into())]);

        assert_eq!(port(&wiring, 2).link, Some(hall));
    }

    #[test]
    fn several_addresses_on_a_port_and_no_switch_known_there_are_an_inferred_switch() {
        // A desktop running a virtual machine (an address no device has yet), and the tablet, behind
        // an unmanaged switch on port 4.
        let wiring = wired(&heard(&[(TABLET, 4), ("02:00:00:00:00:99", 4)]), &[device("1", &[TABLET])], &[]);

        let inferred = inferred_id(&appliance(), 4);
        assert_eq!(inferred, InfrastructureId("inferred-appliance-4".into()));
        assert_eq!(
            wiring.inferred,
            vec![InferredSwitch {
                id: inferred.clone(),
                on: on_the_box(4),
                heard: vec![TABLET.into(), "02:00:00:00:00:99".into()],
            }]
        );
        assert_eq!(port(&wiring, 4).link, Some(inferred.clone()));
        assert_eq!(wiring.links[0].source, LinkSource::SeveralAddresses);
        assert_eq!(
            wiring.attachments[&DeviceId("1".into())],
            Attachment {
                point: ItemPort { item: inferred, port: None },
                separation: Separation::Weak,
                link_speed_mbps: None,
            }
        );
    }

    #[test]
    fn a_switch_nobody_trusted_counts_as_one_more_address_behind_its_port() {
        let wiring = wired(&heard(&[(HALL_SWITCH, 2), (TABLET, 2)]), &[device("1", &[TABLET])], &[]);

        assert_eq!(port(&wiring, 2).link, Some(inferred_id(&appliance(), 2)));
        assert_eq!(wiring.attachments[&DeviceId("1".into())].separation, Separation::Weak);
    }

    #[test]
    fn a_device_counts_once_whichever_of_its_addresses_was_heard() {
        // A phone that changed its private address, both heard on port 2.
        let wiring = wired(&heard(&[(TABLET, 2), (LAPTOP, 2)]), &[device("1", &[TABLET, LAPTOP])], &[]);

        assert!(wiring.inferred.is_empty());
        assert_eq!(port(&wiring, 2).device, Some(DeviceId("1".into())));
    }

    #[test]
    fn a_device_that_moves_port_is_attached_where_it_was_last_heard() {
        let devices = [device("1", &[TABLET])];
        let before = wired(&heard(&[(TABLET, 2)]), &devices, &[]);
        let after = wired(&heard(&[(TABLET, 3)]), &devices, &[]);

        assert_eq!(before.attachments[&DeviceId("1".into())].point, on_the_box(2));
        assert_eq!(after.attachments[&DeviceId("1".into())].point, on_the_box(3));
        assert_eq!(port(&after, 2).device, None, "it left port 2");
        assert_eq!(port(&after, 3).device, Some(DeviceId("1".into())));
    }

    #[test]
    fn a_device_back_with_a_new_address_on_another_port_is_where_its_newest_was_heard() {
        let wiring = wired(&heard(&[(TABLET, 2), (LAPTOP, 3)]), &[device("1", &[TABLET, LAPTOP])], &[]);

        assert_eq!(wiring.attachments[&DeviceId("1".into())].point, on_the_box(3));
        assert_eq!(port(&wiring, 2).device, None, "its old address counts no more");
        assert!(wiring.inferred.is_empty());
    }

    #[test]
    fn nothing_heard_on_the_wans_port_is_wired() {
        let wiring = wired(&heard(&[(TABLET, 1), ("02:00:00:00:00:77", 1)]), &[device("1", &[TABLET])], &[]);

        assert!(port(&wiring, 1).wan);
        assert_eq!((port(&wiring, 1).link.clone(), port(&wiring, 1).device.clone()), (None, None));
        assert!(wiring.attachments.is_empty());
        assert!(wiring.inferred.is_empty());
    }

    #[test]
    fn one_address_that_is_no_device_leaves_its_port_without_a_link() {
        let wiring = wired(&heard(&[("02:00:00:00:00:77", 2)]), &[], &[]);

        assert_eq!((port(&wiring, 2).link.clone(), port(&wiring, 2).device.clone()), (None, None));
    }

    #[test]
    fn a_device_never_heard_has_no_attachment_point() {
        let wiring = wired(&[], &[device("1", &[TABLET])], &[]);

        assert!(wiring.attachments.is_empty());
        assert_eq!(wiring.ports.len(), 4, "every port is there, with nothing on it");
    }

    #[test]
    fn a_link_runs_at_its_box_ports_speed_and_could_run_at_the_fastest_both_ends_advertise() {
        let wiring = wire(Facts {
            ports: &[2],
            wan: None,
            heard: &heard(&[(TABLET, 2), (LAPTOP, 2)]),
            speeds: &speeds(&[running(2, 100, &[2500, 1000, 100, 10], &[1000, 100, 10])]),
            devices: &[],
            known: &[],
        });

        assert_eq!((wiring.links[0].speed_mbps, wiring.links[0].both_can_mbps), (Some(100), Some(1000)));
    }

    #[test]
    fn what_both_ends_can_do_is_unknown_where_a_nic_doesnt_tell() {
        let none =
            both_can(&PortSpeed { port: 2, speed_mbps: Some(10000), advertised_mbps: vec![], partner_mbps: vec![] });
        let one =
            both_can(&PortSpeed { port: 2, speed_mbps: Some(1000), advertised_mbps: vec![1000], partner_mbps: vec![] });

        assert_eq!((none, one), (None, None));
    }
}
