//! What each port runs at (pure): its link's speed, and the speeds it and the far end advertise, as
//! the kernel tells them (`ETHTOOL_GLINKSETTINGS`, read in [`crate::interfaces::link_settings`]),
//! folded into `port_speed` observations. The core compares them; the HAL decides nothing.

use wrenway_hal::PortSpeed;

/// What the kernel tells of one interface's link: its speed, in Mbit/s, and the link modes it and the
/// far end advertise, as the kernel's bitmaps of `ETHTOOL_LINK_MODE_*` bits (32 to a word, lowest
/// first).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkSettings {
    /// The speed, unless the kernel says it doesn't know (`SPEED_UNKNOWN`).
    pub speed_mbps: Option<u32>,
    pub advertising: Vec<u32>,
    pub partner: Vec<u32>,
}

/// The speed of each link mode the ports of a home router have, by its bit (`ETHTOOL_LINK_MODE_*`,
/// from 0 to 48, half duplex and the bits that are no speed left out). A faster mode is told as none.
const MODES: [(u32, u32); 36] = [
    (1, 10),      // 10baseT_Full
    (3, 100),     // 100baseT_Full
    (5, 1000),    // 1000baseT_Full
    (12, 10000),  // 10000baseT_Full
    (15, 2500),   // 2500baseX_Full
    (17, 1000),   // 1000baseKX_Full
    (18, 10000),  // 10000baseKX4_Full
    (19, 10000),  // 10000baseKR_Full
    (21, 20000),  // 20000baseMLD2_Full
    (22, 20000),  // 20000baseKR2_Full
    (23, 40000),  // 40000baseKR4_Full
    (24, 40000),  // 40000baseCR4_Full
    (25, 40000),  // 40000baseSR4_Full
    (26, 40000),  // 40000baseLR4_Full
    (27, 56000),  // 56000baseKR4_Full
    (28, 56000),  // 56000baseCR4_Full
    (29, 56000),  // 56000baseSR4_Full
    (30, 56000),  // 56000baseLR4_Full
    (31, 25000),  // 25000baseCR_Full
    (32, 25000),  // 25000baseKR_Full
    (33, 25000),  // 25000baseSR_Full
    (34, 50000),  // 50000baseCR2_Full
    (35, 50000),  // 50000baseKR2_Full
    (36, 100000), // 100000baseKR4_Full
    (37, 100000), // 100000baseSR4_Full
    (38, 100000), // 100000baseCR4_Full
    (39, 100000), // 100000baseLR4_ER4_Full
    (40, 50000),  // 50000baseSR2_Full
    (41, 1000),   // 1000baseX_Full
    (42, 10000),  // 10000baseCR_Full
    (43, 10000),  // 10000baseSR_Full
    (44, 10000),  // 10000baseLR_Full
    (45, 10000),  // 10000baseLRM_Full
    (46, 10000),  // 10000baseER_Full
    (47, 2500),   // 2500baseT_Full
    (48, 5000),   // 5000baseT_Full
];

/// The speeds a bitmap of link modes holds, fastest first, each once.
pub fn speeds(modes: &[u32]) -> Vec<u32> {
    let set = |bit: u32| modes.get(bit as usize / 32).is_some_and(|word| word & (1 << (bit % 32)) != 0);
    let mut speeds: Vec<u32> = MODES.iter().filter(|(bit, _)| set(*bit)).map(|(_, speed)| *speed).collect();
    speeds.sort_unstable_by(|a, b| b.cmp(a));
    speeds.dedup();
    speeds
}

/// What `port` reports: with no link (`carrier` false, or no interface to read), no speed and
/// nothing the far end advertised; else what `settings` tell, when the kernel could read them.
pub fn port_speed(port: u32, carrier: bool, settings: Option<&LinkSettings>) -> PortSpeed {
    let advertised_mbps = settings.map(|s| speeds(&s.advertising)).unwrap_or_default();
    match settings.filter(|_| carrier) {
        Some(settings) => PortSpeed {
            port,
            speed_mbps: settings.speed_mbps,
            advertised_mbps,
            partner_mbps: speeds(&settings.partner),
        },
        None => PortSpeed { port, speed_mbps: None, advertised_mbps, partner_mbps: Vec::new() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The modes a gigabit NIC advertises: 10, 100 and 1000 Mbit/s, half and full duplex, with
    /// autonegotiation and twisted pair (bits 6 and 7), which are no speed.
    const GIGABIT: u32 = 0b1111_1111;

    #[test]
    fn a_gigabit_nics_modes_are_its_speeds_fastest_first() {
        assert_eq!(speeds(&[GIGABIT]), [1000, 100, 10]);
        assert_eq!(speeds(&[GIGABIT | 1 << 15, 1 << (47 - 32)]), [2500, 1000, 100, 10], "2.5G over X and T");
        assert_eq!(speeds(&[]), Vec::<u32>::new(), "a virtual NIC tells none");
    }

    #[test]
    fn a_port_with_a_link_reports_its_speed_and_what_both_ends_advertise() {
        let settings = LinkSettings { speed_mbps: Some(100), advertising: vec![GIGABIT], partner: vec![0b1111] };

        assert_eq!(
            port_speed(3, true, Some(&settings)),
            PortSpeed {
                port: 3,
                speed_mbps: Some(100),
                advertised_mbps: vec![1000, 100, 10],
                partner_mbps: vec![100, 10]
            }
        );
    }

    #[test]
    fn a_port_with_no_link_has_no_speed_and_no_partner_but_still_advertises() {
        let settings = LinkSettings { speed_mbps: Some(1000), advertising: vec![GIGABIT], partner: vec![GIGABIT] };

        assert_eq!(
            port_speed(2, false, Some(&settings)),
            PortSpeed { port: 2, speed_mbps: None, advertised_mbps: vec![1000, 100, 10], partner_mbps: vec![] }
        );
        assert_eq!(port_speed(2, true, None), PortSpeed { port: 2, ..PortSpeed::default() }, "nothing to read");
    }
}
