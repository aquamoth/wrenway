//! The mDNS responder, a standing rule: avahi-daemon's configuration, which the HAL writes into its
//! own runtime directory, where Debian's `avahi-daemon.service` reads it (a drop-in in the image
//! points it there, and skips the unit until the file is there).
//!
//! It answers `router.local` on the LAN side only: the bridge, and each group VLAN's device on it,
//! so never on the WAN. On each it answers with the addresses that interface holds: on the bridge
//! the LAN address and the appliance's address in each group subnet, on a group VLAN's device the
//! appliance's address in its group's subnet. It publishes nothing else, and reflects nothing
//! between them. Interfaces that appear later, and addresses that change, it follows by itself; a
//! new set of interfaces (a group VLAN added or renumbered) restarts it.

/// Where the HAL writes avahi-daemon's configuration: its own runtime directory.
pub const CONFIG: &str = "/run/wrenway-hal/avahi-daemon.conf";

/// The unit that runs avahi-daemon: Debian's.
pub const UNIT: &str = "avahi-daemon.service";

/// The configuration for answering on `interfaces`, the LAN side's.
pub fn config(interfaces: &[String]) -> String {
    format!(
        "# Written by the Wrenway HAL: the mDNS responder, which answers router.local on the LAN side\n\
         # only, and publishes nothing else. Anything else here is drift, which the HAL puts back.\n\
         [server]\n\
         host-name=router\n\
         domain-name=local\n\
         use-ipv4=yes\n\
         use-ipv6=no\n\
         allow-interfaces={}\n\
         ratelimit-interval-usec=1000000\n\
         ratelimit-burst=1000\n\
         \n\
         [wide-area]\n\
         enable-wide-area=no\n\
         \n\
         [publish]\n\
         publish-hinfo=no\n\
         publish-workstation=no\n\
         publish-aaaa-on-ipv4=no\n\
         \n\
         [reflector]\n\
         enable-reflector=no\n",
        interfaces.join(",")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::readback::files::settings;

    #[test]
    fn it_answers_on_the_bridge_and_each_group_vlans_device_and_reflects_nothing() {
        let text = config(&["lan".into(), "lan.10".into(), "lan.20".into()]);

        let settings = settings(&text);
        let value = |section: &str, key: &str| {
            settings.iter().find(|(s, k, _)| s == section && k == key).map(|(_, _, v)| v.as_str())
        };
        assert_eq!(value("server", "allow-interfaces"), Some("lan,lan.10,lan.20"));
        assert_eq!(value("server", "host-name"), Some("router"));
        assert_eq!(value("reflector", "enable-reflector"), Some("no"));
        assert_eq!(value("publish", "publish-workstation"), Some("no"));
    }
}
