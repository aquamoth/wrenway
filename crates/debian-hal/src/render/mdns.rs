//! The mDNS responder, a standing rule: the file of Wrenway's own responder (`wrenway-mdns`,
//! `src/bin/`), which the HAL writes into its own runtime directory, where the image's
//! `wrenway-mdns.service` has the responder read it (and skips the unit until the file is there).
//!
//! It names the interfaces the responder answers `router.local` and `wrenway.local` on: the LAN
//! side only, the bridge and each group VLAN's device on it, so never the WAN. On each it answers
//! every device from the appliance's address in the device's own subnet, with that address
//! (`crate::mdns`): on the bridge the LAN address or the appliance's address in a group subnet or the Infrastructure network's, on a
//! group VLAN's device the appliance's address in its group's subnet. The addresses it reads from
//! the interfaces as each query comes, and interfaces that appear later it joins by itself; a new
//! set of interfaces (a group VLAN added or renumbered) restarts it.

use crate::readback::files::settings;

/// Where the HAL writes the responder's file: its own runtime directory.
pub const CONFIG: &str = "/run/wrenway-hal/mdns.conf";

/// The unit that runs the responder: the image's.
pub const UNIT: &str = "wrenway-mdns.service";

/// The file for answering on `interfaces`, the LAN side's.
pub fn config(interfaces: &[String]) -> String {
    format!(
        "# Written by the Wrenway HAL: the mDNS responder, which answers router.local and\n\
         # wrenway.local on these interfaces only, the LAN side's. Anything else here is drift, which the HAL puts back.\n\
         [Responder]\n\
         Interfaces={}\n",
        interfaces.join(" ")
    )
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
        let text = config(&["lan".into(), "lan.10".into(), "lan.20".into()]);

        assert_eq!(interfaces(&text), ["lan", "lan.10", "lan.20"]);
        assert_eq!(interfaces("# nothing\n"), Vec::<String>::new());
    }
}
