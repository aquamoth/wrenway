//! The mDNS responder, a standing rule: the file of Wrenway's own responder (`wrenway-mdns`,
//! `src/bin/`), which the HAL writes into its own runtime directory, where the image's
//! `wrenway-mdns.service` has the responder read it (and skips the unit until the file is there).
//!
//! It names the interfaces the responder answers `router.local` and `wrenway.local` on: the LAN
//! side only, the bridge and each group VLAN's device on it, so never the WAN. On each it answers
//! every device from the appliance's address in the device's own subnet, with that address
//! (`crate::mdns`): on the bridge the LAN address or the appliance's address in a group subnet or the Infrastructure network's, on a
//! group VLAN's device the appliance's address in its group's subnet. The addresses it reads from
//! the interfaces as each query comes, and interfaces that appear later it joins by itself.
//!
//! It also names each access group, the box's address in its subnet and the groups it may connect to, as the
//! reachability area has them: the responder passes on what the devices search for between the groups' networks
//! ([`crate::discovery`], #454). It reads the file again once a second.

use std::{collections::BTreeMap, net::Ipv4Addr};

use wrenway_hal::Reachability;

use super::networkd::Lan;
use crate::{discovery::Group, mdns::Held, readback::files::settings};

/// Where the HAL writes the responder's file: its own runtime directory.
pub const CONFIG: &str = "/run/wrenway-hal/mdns.conf";

/// The unit that runs the responder: the image's.
pub const UNIT: &str = "wrenway-mdns.service";

/// The groups of `reachability` that have a subnet, `subnets` being each one's by its id: what the
/// responder passes on between them. None while there is a captive group, the setup group: its devices have
/// their addresses in the subnets of groups they aren't in yet.
pub fn groups_of(reachability: &Reachability, subnets: &BTreeMap<String, Lan>) -> Vec<Group> {
    if reachability.groups.iter().any(|group| group.captive) {
        return Vec::new();
    }
    let groups = reachability.groups.iter();
    groups
        .filter_map(|group| {
            let Lan { address, prefix } = *subnets.get(&group.id)?;
            let reaches = group.reaches.iter().cloned().collect();
            Some(Group { id: group.id.clone(), held: Held { address, prefix }, reaches })
        })
        .collect()
}

/// The file for answering on `interfaces`, the LAN side's, and for passing on what is searched for between
/// `groups`.
pub fn config(interfaces: &[String], groups: &[Group]) -> String {
    let mut text = format!(
        "# Written by the Wrenway HAL: the mDNS responder, which answers router.local and\n\
         # wrenway.local on these interfaces only, the LAN side's. Anything else here is drift, which the HAL puts back.\n\
         [Responder]\n\
         Interfaces={}\n",
        interfaces.join(" ")
    );
    if !groups.is_empty() {
        text.push_str(
            "# Each access group, the appliance's address in its subnet, and the groups it finds devices in.\n",
        );
    }
    for Group { id, held, reaches } in groups {
        let reaches: String = reaches.iter().map(|id| format!(" {id}")).collect();
        text.push_str(&format!("Group={id} {}/{}{reaches}\n", held.address, held.prefix));
    }
    text
}

/// The groups a file names, in order: what the responder reads of it.
pub fn groups(text: &str) -> Vec<Group> {
    let of = |value: String| {
        let mut words = value.split_whitespace();
        let (id, (address, prefix)) = (words.next()?, words.next()?.split_once('/')?);
        let held = Held { address: address.parse::<Ipv4Addr>().ok()?, prefix: prefix.parse().ok()? };
        Some(Group { id: id.into(), held, reaches: words.map(String::from).collect() })
    };
    let settings = settings(text).into_iter();
    settings.filter(|(section, key, _)| section == "Responder" && key == "Group").filter_map(|(.., v)| of(v)).collect()
}

/// The interfaces a file names, in order: what the responder reads of it.
pub fn interfaces(text: &str) -> Vec<String> {
    settings(text)
        .into_iter()
        .filter(|(section, key, _)| section == "Responder" && key == "Interfaces")
        .flat_map(|(_, _, value)| value.split_whitespace().map(String::from).collect::<Vec<_>>())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_names_the_bridge_and_each_group_vlans_device_and_reads_back_as_them() {
        let text = config(&["lan".into(), "lan.10".into(), "lan.20".into()], &[]);

        assert_eq!(interfaces(&text), ["lan", "lan.10", "lan.20"]);
        assert_eq!(interfaces("# nothing\n"), Vec::<String>::new());
        assert_eq!(groups(&text), []);
    }

    #[test]
    fn it_names_each_group_with_a_subnet_and_whom_it_may_connect_to_and_reads_back_as_them() {
        let lan = |address: [u8; 4]| Lan { address: address.into(), prefix: 24 };
        let subnets = [("home".to_string(), lan([192, 168, 42, 1])), ("iot".to_string(), lan([192, 168, 43, 1]))];
        let group = |id: &str, reaches: &[&str]| wrenway_hal::AccessGroup {
            id: id.into(),
            reaches: reaches.iter().map(|r| r.to_string()).collect(),
            devices: vec![],
            internet: true,
            management: false,
            captive: false,
            sites: false,
        };
        let mut area = Reachability {
            groups: vec![group("home", &["home", "iot"]), group("iot", &[]), group("elsewhere", &["home"])],
            ..Default::default()
        };

        let subnets = subnets.into();
        let rendered = groups_of(&area, &subnets);
        let text = config(&["lan".into()], &rendered);

        assert!(text.contains("Group=home 192.168.42.1/24 home iot\nGroup=iot 192.168.43.1/24\n"), "{text}");
        assert_eq!(groups(&text), rendered);
        area.groups.push(wrenway_hal::AccessGroup { captive: true, ..group("setup", &[]) });
        assert_eq!(groups_of(&area, &subnets), [], "until Activate");
    }
}
