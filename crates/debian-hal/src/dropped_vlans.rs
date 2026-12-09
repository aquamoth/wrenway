//! Tagged frames the box drops (pure, #192): a frame that comes in on a served port tagged with a
//! VLAN the port doesn't carry is dropped by the bridge, which filters by VLAN, and nothing says so.
//! A switch whose management the owner moved to the Infrastructure network's VLAN before trusting
//! it, so before the box's port to it was a trunk, was cut off that way on hardware, with nothing in
//! the log and nothing on its sheet. So the HAL listens for them and reports them, as
//! `dropped_vlans`, and logs each: the port, the VLAN, the hardware address, and why (the port is no
//! trunk, or the VLAN is none the box carries). The core says what fixes it.
//!
//! It hears them on a packet socket of its own on `ETH_P_ALL` ([`crate::packet`]), which sees a frame
//! before the bridge drops it. The kernel takes the tag off before any packet socket sees the frame,
//! and tells it beside it (`PACKET_AUXDATA`), and to a filter ([`crate::bpf::VLAN_TAG`]). A filter in
//! the kernel ([`Dropping::filter`]) lets through only the Ethernet header of a tagged frame that
//! came in on a served port whose VLAN the port doesn't carry, so the HAL never wakes for the box's
//! own traffic, nor for what a trunk carries; and once it heard a port and VLAN, not again for
//! [`QUIET_FOR`], so a switch whose every frame is dropped wakes it a few times a minute at most.
//!
//! What each served port carries it reads from the bridge itself (`bridge -j vlan show`), as the
//! readback does, so what it reports is what the bridge drops, whatever the areas said. A port and
//! VLAN heard no more for [`FORGET_AFTER`] are forgotten, and so are they at once when the port
//! carries the VLAN now (the core made it a trunk) or is no longer served.
//!
//! Hearing ([`crate::hearing`]) is unchanged by any of this: its filter looks at the source alone,
//! where a tagged frame has it as an untagged one does, so a switch whose every frame is dropped is
//! heard on its port all the same.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use wrenway_hal::{DroppedVlan, DroppedVlans};

use crate::{
    bpf::{
        AND, IFINDEX, Instruction, JEQ, LD_W_ABS, PACKET_OUTGOING, PKTTYPE, RET, TAX, TXA, VLAN_ID, VLAN_TAG,
        VLAN_TAG_PRESENT,
    },
    ports::Port,
    probe::HardwareAddress,
    readback::ip,
    render::BRIDGE,
};

/// How long the filter lets nothing more through for a port and VLAN once the HAL heard it.
pub const QUIET_FOR: Duration = Duration::from_secs(30);

/// How long a port and VLAN stand without a frame heard on them, before they are forgotten.
pub const FORGET_AFTER: Duration = Duration::from_secs(5 * 60);

/// How long the HAL waits before it logs a port and VLAN still dropping frames again.
pub const LOG_AGAIN_AFTER: Duration = Duration::from_secs(10 * 60);

/// Destination, source and type.
const ETHERNET_HEADER: u32 = 14;

/// What the HAL goes by, and what it heard.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dropping {
    /// Each served port by its interface's index: its number, and the VLANs it carries.
    ports: BTreeMap<u32, (u32, BTreeSet<u16>)>,
    /// The box's own hardware addresses, as the links were last listed: never heard (#207).
    own: BTreeSet<HardwareAddress>,
    /// Each port and VLAN heard dropping frames.
    heard: BTreeMap<(u32, u16), Heard>,
}

/// A port and VLAN heard dropping frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Heard {
    /// Where the last frame came from.
    source: HardwareAddress,
    /// When the last frame was heard, and when the HAL last logged it.
    last: Instant,
    logged: Instant,
    /// Whether the port is a trunk: it carries VLANs besides the LAN's.
    trunk: bool,
}

/// What a frame, or a new look at the ports, meant for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// A port and VLAN drop frames, anew or still: the report changed when `new`.
    Dropping { port: u32, vlan: u16, source: HardwareAddress, trunk: bool, new: bool },
    /// A port and VLAN no longer drop frames: the port carries the VLAN now, or isn't served.
    Carried { port: u32, vlan: u16 },
    /// A port and VLAN heard nothing for [`FORGET_AFTER`].
    Quiet { port: u32, vlan: u16 },
}

impl std::fmt::Display for Said {
    /// As the HAL logs it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Said::Dropping { port, vlan, source, trunk, new } => {
                let still = if *new { "" } else { "still " };
                let why = match trunk {
                    false => "the port is no trunk, so it carries only the LAN untagged".to_string(),
                    true => format!("the port is a trunk, but VLAN {vlan} is none of the box's"),
                };
                write!(f, "port {port} {still}drops what {source} sends tagged with VLAN {vlan}: {why}")
            }
            Said::Carried { port, vlan } => write!(f, "port {port} drops nothing tagged with VLAN {vlan} any more"),
            Said::Quiet { port, vlan } => {
                write!(
                    f,
                    "port {port}: nothing tagged with VLAN {vlan} heard for {} minutes",
                    FORGET_AFTER.as_secs() / 60
                )
            }
        }
    }
}

impl Dropping {
    /// The served ports among `ports` (in the bridge, by the `links` listed now) and the VLANs each
    /// carries, as the bridge lists them (`vlans`, by interface: a port it lists none for doesn't
    /// filter by VLAN, and drops none). Forgets each port and VLAN that no longer drops frames,
    /// which it says.
    pub fn links(
        &mut self,
        ports: &[Port],
        links: &[ip::Link],
        vlans: &BTreeMap<String, Vec<ip::Membership>>,
    ) -> Vec<Said> {
        self.ports = links
            .iter()
            .filter(|l| l.master.as_deref() == Some(BRIDGE))
            .filter_map(|l| {
                let port = ports.iter().find(|p| p.interface.as_ref() == Some(&l.name))?.number;
                let carried: BTreeSet<u16> = vlans.get(&l.name)?.iter().map(|m| m.vlan).collect();
                (!carried.is_empty()).then_some((l.index, (port, carried)))
            })
            .collect();
        self.own = links.iter().filter_map(|l| l.hardware_address.as_deref()?.parse().ok()).collect();
        let dropping: BTreeSet<(u32, u16)> = self
            .ports
            .values()
            .flat_map(|(port, carried)| {
                self.heard.keys().filter(move |(p, vlan)| p == port && !carried.contains(vlan)).copied()
            })
            .collect();
        let gone: Vec<(u32, u16)> = self.heard.keys().filter(|key| !dropping.contains(key)).copied().collect();
        gone.into_iter()
            .map(|(port, vlan)| {
                self.heard.remove(&(port, vlan));
                Said::Carried { port, vlan }
            })
            .collect()
    }

    /// A frame tagged with `tag` (its TCI) came in on the interface `index` from `source`, `now`:
    /// what it says, when it is dropped, for the log. Its port and VLAN are heard anew, or again.
    pub fn frame(&mut self, index: u32, tag: u16, source: HardwareAddress, now: Instant) -> Option<Said> {
        let vlan = tag & VLAN_ID as u16;
        let (port, carried) = self.ports.get(&index)?;
        if vlan == 0 || carried.contains(&vlan) || self.own.contains(&source) {
            return None;
        }
        let trunk = carried.iter().any(|v| *v != 1);
        let (port, key) = (*port, (*port, vlan));
        match self.heard.get_mut(&key) {
            None => {
                self.heard.insert(key, Heard { source, last: now, logged: now, trunk });
                Some(Said::Dropping { port, vlan, source, trunk, new: true })
            }
            Some(heard) => {
                let new = heard.source != source;
                heard.source = source;
                heard.last = now;
                heard.trunk = trunk;
                if !new && now.saturating_duration_since(heard.logged) < LOG_AGAIN_AFTER {
                    return None;
                }
                heard.logged = now;
                Some(Said::Dropping { port, vlan, source, trunk, new })
            }
        }
    }

    /// Forgets each port and VLAN heard nothing on for [`FORGET_AFTER`] by `now`, which it says.
    pub fn forget(&mut self, now: Instant) -> Vec<Said> {
        let quiet: Vec<(u32, u16)> = self
            .heard
            .iter()
            .filter(|(_, heard)| now.saturating_duration_since(heard.last) >= FORGET_AFTER)
            .map(|(key, _)| *key)
            .collect();
        quiet
            .into_iter()
            .map(|(port, vlan)| {
                self.heard.remove(&(port, vlan));
                Said::Quiet { port, vlan }
            })
            .collect()
    }

    /// What the HAL reports: each port and VLAN dropping frames, by port, then VLAN.
    pub fn report(&self) -> DroppedVlans {
        let dropped = self
            .heard
            .iter()
            .map(|((port, vlan), heard)| DroppedVlan {
                port: *port,
                vlan: *vlan,
                hardware_address: heard.source.to_string(),
            })
            .collect();
        DroppedVlans { dropped }
    }

    /// The filter for the socket, `now`: the Ethernet header of a frame that came in (not one the
    /// box sent) tagged, on a served port, with a VLAN the port doesn't carry and that wasn't heard
    /// there within [`QUIET_FOR`]. Every other frame is dropped. A priority tag (VLAN 0) is no VLAN.
    pub fn filter(&self, now: Instant) -> Vec<Instruction> {
        let mut program = vec![
            // One the box sent: dropped.
            (LD_W_ABS, 0, 0, PKTTYPE),
            (JEQ, 0, 1, PACKET_OUTGOING),
            (RET, 0, 0, 0),
            // Untagged: dropped.
            (LD_W_ABS, 0, 0, VLAN_TAG_PRESENT),
            (JEQ, 1, 0, 1),
            (RET, 0, 0, 0),
            // X is its VLAN, and A the interface it came in on.
            (LD_W_ABS, 0, 0, VLAN_TAG),
            (AND, 0, 0, VLAN_ID),
            (TAX, 0, 0, 0),
            (LD_W_ABS, 0, 0, IFINDEX),
        ];
        for (index, (port, carried)) in &self.ports {
            let quiet = self
                .heard
                .iter()
                .filter(|((p, _), heard)| p == port && now.saturating_duration_since(heard.last) < QUIET_FOR)
                .map(|((_, vlan), _)| *vlan);
            // A jump reaches 255 instructions on at most: past that many, the rest are let through,
            // and the HAL ignores them.
            let passed: Vec<u16> = std::iter::once(0).chain(carried.iter().copied()).chain(quiet).take(250).collect();
            let n = passed.len();
            program.push((JEQ, 0, (n + 3) as u8, *index));
            program.push((TXA, 0, 0, 0));
            for (i, vlan) in passed.iter().enumerate() {
                program.push((JEQ, (n - i) as u8, 0, u32::from(*vlan)));
            }
            program.push((RET, 0, 0, ETHERNET_HEADER));
            program.push((RET, 0, 0, 0));
        }
        program.push((RET, 0, 0, 0));
        program
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bpf::{Packet, run},
        render::tests::ports,
    };

    /// What `ip -j address show` listed with ports 2 and 3 in the bridge (`wp1` to `wp3` at indexes 2
    /// to 4).
    const LINKS: &str = include_str!("../testdata/ip-addr-probing.json");

    const SWITCH: &str = "02:00:00:00:00:31";

    fn hw(text: &str) -> HardwareAddress {
        text.parse().unwrap()
    }

    fn index(name: &str) -> u32 {
        ip::links(LINKS).unwrap().iter().find(|l| l.name == name).unwrap().index
    }

    /// The bridge's VLANs: port 3 a trunk with VLANs 10 and 99 tagged, port 2 the LAN alone.
    fn vlans() -> BTreeMap<String, Vec<ip::Membership>> {
        let untagged = ip::Membership { vlan: 1, pvid: true, untagged: true };
        let tagged = |vlan| ip::Membership { vlan, pvid: false, untagged: false };
        BTreeMap::from([
            ("wp2".to_string(), vec![untagged]),
            ("wp3".to_string(), vec![untagged, tagged(10), tagged(99)]),
            ("lan".to_string(), vec![untagged, tagged(10), tagged(99)]),
        ])
    }

    fn listed() -> Dropping {
        let mut dropping = Dropping::default();
        dropping.links(&ports(), &ip::links(LINKS).unwrap(), &vlans());
        dropping
    }

    /// A frame from `source` on `interface`, tagged with `vlan` or not, sent by the box or not.
    fn frame(interface: &str, source: &str, vlan: Option<u16>, outgoing: bool) -> Packet {
        let mut bytes = vec![0xff; 60];
        bytes[6..12].copy_from_slice(&hw(source).0);
        bytes[12..14].copy_from_slice(&[0x08, 0x06]);
        let pkttype = if outgoing { PACKET_OUTGOING } else { 0 };
        // A priority of 5 in the tag's top bits, which isn't the VLAN.
        Packet { bytes, pkttype, ifindex: index(interface), tag: vlan.map(|v| (5 << 13) | v) }
    }

    #[test]
    fn a_tagged_frame_on_a_port_that_isnt_a_trunk_is_dropped_and_said_once() {
        let mut dropping = listed();
        let now = Instant::now();

        let first = dropping.frame(index("wp2"), (5 << 13) | 99, hw(SWITCH), now);
        let again = dropping.frame(index("wp2"), 99, hw(SWITCH), now + Duration::from_secs(40));

        assert_eq!(first, Some(Said::Dropping { port: 2, vlan: 99, source: hw(SWITCH), trunk: false, new: true }));
        assert_eq!(again, None, "said once");
        assert_eq!(
            first.unwrap().to_string(),
            "port 2 drops what 02:00:00:00:00:31 sends tagged with VLAN 99: \
             the port is no trunk, so it carries only the LAN untagged"
        );
        assert_eq!(dropping.report().dropped, [DroppedVlan { port: 2, vlan: 99, hardware_address: SWITCH.into() }]);
    }

    #[test]
    fn what_a_trunk_carries_the_lan_a_priority_tag_and_a_port_that_isnt_served_drop_nothing() {
        let mut dropping = listed();
        let now = Instant::now();

        assert_eq!(dropping.frame(index("wp3"), 10, hw(SWITCH), now), None, "the trunk carries 10");
        assert_eq!(dropping.frame(index("wp2"), 1, hw(SWITCH), now), None, "the LAN, tagged");
        assert_eq!(dropping.frame(index("wp2"), 5 << 13, hw(SWITCH), now), None, "a priority tag");
        assert_eq!(dropping.frame(index("wp1"), 99, hw(SWITCH), now), None, "the WAN");
        assert_eq!(dropping.frame(index("lan"), 99, hw(SWITCH), now), None, "the bridge is no port");
        assert_eq!(
            dropping.frame(index("wp3"), 4000, hw(SWITCH), now),
            Some(Said::Dropping { port: 3, vlan: 4000, source: hw(SWITCH), trunk: true, new: true })
        );
        assert_eq!(dropping.report().dropped.len(), 1);
    }

    #[test]
    fn the_box_itself_is_never_heard_dropping_frames() {
        let mut dropping = listed();

        // wp2's own hardware address, as ip lists it: the probe's frames, say.
        let own = dropping.frame(index("wp2"), 99, hw("02:00:00:00:00:03"), Instant::now());

        assert_eq!(own, None);
        assert_eq!(dropping.report(), DroppedVlans::default());
    }

    #[test]
    fn still_dropping_is_said_again_after_a_while_or_from_someone_else() {
        let mut dropping = listed();
        let now = Instant::now();
        dropping.frame(index("wp2"), 99, hw(SWITCH), now);

        let other = dropping.frame(index("wp2"), 99, hw("02:00:00:00:00:32"), now + Duration::from_secs(1));
        let later =
            dropping.frame(index("wp2"), 99, hw("02:00:00:00:00:32"), now + Duration::from_secs(1) + LOG_AGAIN_AFTER);

        assert!(matches!(other, Some(Said::Dropping { new: true, .. })), "the report names the other now");
        assert!(matches!(later, Some(Said::Dropping { new: false, .. })), "still");
        assert_eq!(dropping.report().dropped[0].hardware_address, "02:00:00:00:00:32");
    }

    #[test]
    fn a_port_and_vlan_are_forgotten_when_heard_no_more_or_once_the_port_carries_the_vlan() {
        let mut dropping = listed();
        let now = Instant::now();
        dropping.frame(index("wp2"), 99, hw(SWITCH), now);
        dropping.frame(index("wp2"), 20, hw(SWITCH), now + Duration::from_secs(60));

        assert_eq!(dropping.forget(now + FORGET_AFTER), [Said::Quiet { port: 2, vlan: 99 }]);
        assert_eq!(dropping.report().dropped.len(), 1, "VLAN 20 is still heard");

        let mut trusted = vlans();
        trusted.insert("wp2".into(), trusted["wp3"].clone());
        trusted.get_mut("wp2").unwrap().push(ip::Membership { vlan: 20, pvid: false, untagged: false });
        assert_eq!(
            dropping.links(&ports(), &ip::links(LINKS).unwrap(), &trusted),
            [Said::Carried { port: 2, vlan: 20 }]
        );
        assert_eq!(dropping.report(), DroppedVlans::default());
    }

    #[test]
    fn the_filter_lets_through_only_a_tagged_frame_in_on_a_served_port_that_doesnt_carry_its_vlan() {
        let dropping = listed();
        let program = dropping.filter(Instant::now());
        let through = |packet: Packet| run(&program, &packet);

        assert_eq!(through(frame("wp2", SWITCH, Some(99), false)), 14, "port 2 is no trunk");
        assert_eq!(through(frame("wp3", SWITCH, Some(4000), false)), 14, "a VLAN the trunk doesn't carry");
        assert_eq!(through(frame("wp3", SWITCH, Some(99), false)), 0, "the trunk carries 99");
        assert_eq!(through(frame("wp2", SWITCH, Some(1), false)), 0, "the LAN, tagged");
        assert_eq!(through(frame("wp2", SWITCH, Some(0), false)), 0, "a priority tag");
        assert_eq!(through(frame("wp2", SWITCH, None, false)), 0, "untagged");
        assert_eq!(through(frame("wp2", SWITCH, Some(99), true)), 0, "one the box sent");
        assert_eq!(through(frame("wp1", SWITCH, Some(99), false)), 0, "the WAN");
        assert_eq!(through(frame("lan", SWITCH, Some(99), false)), 0, "the bridge");
    }

    #[test]
    fn once_heard_the_filter_lets_nothing_more_through_for_that_port_and_vlan_for_a_while() {
        let mut dropping = listed();
        let now = Instant::now();
        dropping.frame(index("wp2"), 99, hw(SWITCH), now);

        let quiet = dropping.filter(now + Duration::from_secs(1));
        let after = dropping.filter(now + QUIET_FOR);

        assert_eq!(run(&quiet, &frame("wp2", SWITCH, Some(99), false)), 0, "heard just now");
        assert_eq!(run(&quiet, &frame("wp2", SWITCH, Some(20), false)), 14, "another VLAN");
        assert_eq!(run(&after, &frame("wp2", SWITCH, Some(99), false)), 14, "heard again, to tell it still is");
    }
}
