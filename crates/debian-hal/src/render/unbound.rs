//! The resolver, a standing rule: Unbound's configuration, which the HAL writes into its own
//! runtime directory, where Debian's `unbound.service` reads it (a drop-in in the image points it
//! there).
//!
//! - **Iterator only:** Unbound forwards to the DNS servers the WAN lease named, and validates
//!   nothing itself. With none named (no WAN, or no lease yet), it resolves from the root itself.
//! - **A server that was silent is soon asked again:** by default Unbound leaves one that didn't answer
//!   alone for up to 15 minutes, which would keep the home offline that long after an outage. It forgets
//!   so after 10 seconds, about as often as the internet is checked.
//! - **A normal listener** on the LAN address, which every client on the LAN may ask, and one on the
//!   loopback for the box's own lookups and the plugins'. Nothing listens on the WAN side.
//! - **`router.home.arpa`** and **`wrenway.home.arpa`** ([`NAMES`], #317) are the appliance, at
//!   its LAN address, each as an `A` record alone. The rest of `home.arpa` (RFC 8375) is no such
//!   name, which Unbound answers itself (a `static` zone), so nothing in it is ever asked upstream.
//! - **A listener on the appliance's address in each group subnet**, which the group's devices ask
//!   (the DHCP server names it), with a view of its own (`group-<id>`) that answers the
//!   appliance's names with that address, so a device finds the appliance in its own subnet. Every
//!   other name it resolves as the LAN's listener does (`view-first`).
//! - **A captive listener** on the LAN address's port [`CAPTIVE_PORT`], and on each group
//!   address's, whose view ([`VIEW`]) answers every name with the appliance at a TTL of 0,
//!   the appliance's names included. The firewall redirects a captive group's DNS there
//!   (`render::nftables`), so moving a device in or out of a captive group never touches Unbound.
//!   It is always there, whether a group is captive or not, so Activate doesn't restart Unbound.
//!   The redirect lands on the bridge's first address, which is the LAN address unless the LAN
//!   moved after the group subnets were added, so every address has one.
//! - **The name filters** ([`super::name_filters`]) add a listener for each filtered group, and a file of
//!   zones. With none, nothing of them is here.
//! - **The forwarders** are written into the file too, so an Unbound that restarts by itself after
//!   a crash comes back forwarding to them. The HAL changes them with `unbound-control forward`, so
//!   the cache survives; it restarts Unbound only when the rest of the file changes, which is when
//!   the LAN subnet or a group subnet does.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    net::Ipv4Addr,
};

use crate::platform::Platform;

/// Where the HAL writes Unbound's configuration: its own runtime directory.
pub const CONFIG: &str = "/run/wrenway-hal/unbound.conf";

/// The start of the name of each file of the name filters' zones, beside [`CONFIG`]: the rest says what is in it,
/// so another list is another file, which restarts Unbound.
pub const ZONES: &str = "/run/wrenway-hal/names-";

/// What the HAL last had Unbound filter, but for the names, for a HAL that is started again.
pub const FILTERED: &str = "/run/wrenway-hal/filtered.json";

/// The file that tells `unbound-control` where the control socket is, and nothing else: with [`CONFIG`]
/// it would read every name of the filters at each call.
pub const CONTROL_CONFIG: &str = "/run/wrenway-hal/unbound-control.conf";

/// Unbound's control socket, which only root and Unbound's group may use.
pub const CONTROL: &str = "/run/unbound.ctl";

/// The unit that runs Unbound: Debian's.
pub const UNIT: &str = "unbound.service";

/// The appliance's names in the resolver: `router.home.arpa`, and the same by the project's name
/// (#317).
pub const NAMES: [&str; 2] = ["router.home.arpa.", "wrenway.home.arpa."];

/// The zone the appliance's names are in. Every name in it is the HAL's: no other answers.
pub const ZONE: &str = "home.arpa.";

/// The port of the captive listener, on the LAN address: a captive group's DNS is redirected here.
pub const CAPTIVE_PORT: u16 = 5053;

/// The view of the captive listener.
pub const VIEW: &str = "captive";

/// The line the forwarders start at. Everything before it is the part a change of restarts Unbound.
const FORWARDERS: &str = "forward-zone:";

/// Unbound as it should be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unbound {
    /// Its whole configuration file.
    pub config: String,
    /// Where it forwards every lookup: none means it resolves from the root itself.
    pub forwarders: BTreeSet<Ipv4Addr>,
    /// Its local data in [`ZONE`].
    pub local_data: BTreeSet<Record>,
    /// The captive view's local data at the root and in [`ZONE`]: the appliance, for every name.
    pub captive_data: BTreeSet<Record>,
    /// Each group's view (`group-<id>`, [`group_view`]) and its local data in [`ZONE`]: the
    /// appliance's names, at its address in the group's subnet.
    pub group_data: BTreeMap<String, BTreeSet<Record>>,
}

impl Unbound {
    /// The same resolver with `listeners` for the groups the name filters are for
    /// ([`super::name_filters::listeners`]), whose tags go before all else in the file that names them.
    pub fn filtering(mut self, listeners: &str) -> Unbound {
        self.config = self.config.replacen("server:\n", &format!("server:\n{listeners}"), 1);
        self
    }

    /// The same resolver as `platform`'s own build of Unbound takes it: OpenWrt's looks for its files in a
    /// directory of its own, as its root, unless told not to.
    pub fn on(mut self, platform: Platform) -> Unbound {
        if platform == Platform::OpenWrt {
            self.config = self.config.replacen("server:\n", "server:\n\tchroot: \"\"\n\tdirectory: \"/\"\n", 1);
        }
        self
    }
}

/// The view of the listener on the appliance's address in the group `id`'s subnet.
pub fn group_view(id: &str) -> String {
    format!("group-{id}")
}

/// A record Unbound answers from its local data: `router.home.arpa.` `A` `192.168.37.1`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Record {
    pub name: String,
    pub kind: String,
    pub data: String,
}

impl std::fmt::Display for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {}", self.name, self.kind, self.data)
    }
}

/// Unbound for a LAN whose appliance is at `lan`, and in each group subnet at the address `groups`
/// names with the group's id, forwarding to `forwarders`, the WAN lease's DNS servers.
pub fn render(lan: Ipv4Addr, groups: &[(String, Ipv4Addr)], forwarders: &[Ipv4Addr]) -> Unbound {
    let at = |address: Ipv4Addr| -> BTreeSet<Record> {
        NAMES.iter().map(|name| Record { name: (*name).into(), kind: "A".into(), data: address.to_string() }).collect()
    };
    let local_data = |records: &BTreeSet<Record>| -> String {
        records.iter().map(|record| format!("\tlocal-data: \"{record}\"\n")).collect()
    };
    let appliance = at(lan);
    let mut groups_listening = String::new();
    let mut group_views = String::new();
    for (id, address) in groups {
        let view = group_view(id);
        let _ = write!(
            groups_listening,
            "\t# Access group {id}'s, where its devices find the appliance in their own subnet.\n\
             \tinterface: {address}\n\
             \tinterface-action: {address} allow\n\
             \tinterface-view: {address} {view}\n\
             \tinterface: {address}@{CAPTIVE_PORT}\n\
             \tinterface-action: {address}@{CAPTIVE_PORT} allow\n\
             \tinterface-view: {address}@{CAPTIVE_PORT} {VIEW}\n"
        );
        let _ = write!(
            group_views,
            "\n# The appliance in access group {id}'s subnet; every other name as the LAN's listener has it.\n\
             view:\n\
             \tname: \"{view}\"\n\
             \tview-first: yes\n\
             \tlocal-zone: \"{ZONE}\" static\n\
             {appliance}",
            appliance = local_data(&at(*address))
        );
    }
    let mut config = format!(
        "# Written by the Wrenway HAL: the resolver. Unbound forwards and validates nothing itself.\n\
         server:\n\
         \tmodule-config: \"iterator\"\n\
         \tdo-ip6: no\n\
         \tip-freebind: yes\n\
         \thide-identity: yes\n\
         \thide-version: yes\n\
         \t# A server that was silent, as in an outage, is asked again this many seconds later.\n\
         \tinfra-host-ttl: 10\n\
         \t# The box's own lookups.\n\
         \tinterface: 127.0.0.1\n\
         \t# The LAN's: every client on it may ask. No access-control line covers the LAN, so each\n\
         \t# listener keeps its own policy.\n\
         \tinterface: {lan}\n\
         \tinterface-action: {lan} allow\n\
         \t# The appliance's names.\n\
         \tlocal-zone: \"{ZONE}\" static\n\
         {appliance}\
         \t# The captive listener, where the firewall redirects a captive group's DNS.\n\
         \tinterface: {lan}@{CAPTIVE_PORT}\n\
         \tinterface-action: {lan}@{CAPTIVE_PORT} allow\n\
         \tinterface-view: {lan}@{CAPTIVE_PORT} {VIEW}\n\
         {groups_listening}\
         \n\
         # Every name is the appliance, at a TTL of 0, so nothing cached outlives Activate. The zone\n\
         # of the appliance's names too: the view would answer it from its own built-in zone otherwise.\n\
         view:\n\
         \tname: \"{VIEW}\"\n\
         \tlocal-zone: \".\" redirect\n\
         \tlocal-data: \". 0 IN A {lan}\"\n\
         \tlocal-zone: \"{ZONE}\" redirect\n\
         \tlocal-data: \"{ZONE} 0 IN A {lan}\"\n\
         {group_views}\
         \n\
         remote-control:\n\
         \tcontrol-enable: yes\n\
         \tcontrol-interface: {CONTROL}\n",
        appliance = local_data(&appliance)
    );
    let forwarders: BTreeSet<Ipv4Addr> = forwarders.iter().copied().collect();
    if !forwarders.is_empty() {
        let _ = write!(config, "\n{FORWARDERS}\n\tname: \".\"\n");
        for forwarder in &forwarders {
            let _ = writeln!(config, "\tforward-addr: {forwarder}");
        }
    }
    let captive = |name: &str| Record { name: name.into(), kind: "A".into(), data: lan.to_string() };
    let group_data = groups.iter().map(|(id, address)| (group_view(id), at(*address))).collect();
    Unbound {
        config,
        forwarders,
        local_data: appliance,
        captive_data: [captive("."), captive(ZONE)].into(),
        group_data,
    }
}

/// The part of a configuration file whose change restarts Unbound: all but the forwarders.
pub fn restarting_part(config: &str) -> &str {
    let part = match config.find(&format!("\n{FORWARDERS}\n")) {
        Some(at) => &config[..at],
        None => config,
    };
    part.trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lan() -> Ipv4Addr {
        "192.168.37.1".parse().unwrap()
    }

    fn isp(last: u8) -> Ipv4Addr {
        Ipv4Addr::new(198, 51, 100, last)
    }

    #[test]
    fn unbound_listens_on_the_lan_address_and_the_loopback_only_and_names_the_appliance() {
        let unbound = render(lan(), &[], &[isp(53)]);

        let lines: Vec<&str> = unbound.config.lines().map(str::trim).collect();
        assert!(lines.contains(&"module-config: \"iterator\""), "{}", unbound.config);
        assert!(lines.contains(&"infra-host-ttl: 10"), "a DNS server that was silent in an outage is soon asked again");
        let interfaces: Vec<&&str> = lines.iter().filter(|l| l.starts_with("interface:")).collect();
        assert_eq!(
            interfaces,
            [&"interface: 127.0.0.1", &"interface: 192.168.37.1", &"interface: 192.168.37.1@5053"],
            "and the captive listener on the LAN address"
        );
        assert!(lines.contains(&"interface-action: 192.168.37.1 allow"));
        assert!(!lines.iter().any(|l| l.starts_with("access-control")), "it would override the listeners' policy");
        assert!(lines.contains(&"local-data: \"router.home.arpa. A 192.168.37.1\""));
        assert!(lines.contains(&"local-data: \"wrenway.home.arpa. A 192.168.37.1\""));
        assert!(lines.contains(&"control-interface: /run/unbound.ctl"));
        let records: Vec<String> = unbound.local_data.iter().map(ToString::to_string).collect();
        assert_eq!(records, ["router.home.arpa. A 192.168.37.1", "wrenway.home.arpa. A 192.168.37.1"]);
    }

    #[test]
    fn the_captive_listeners_view_answers_every_name_with_the_appliance_at_ttl_0() {
        let unbound = render(lan(), &[], &[isp(53)]);

        let lines: Vec<&str> = unbound.config.lines().map(str::trim).collect();
        assert!(lines.contains(&"interface-action: 192.168.37.1@5053 allow"));
        assert!(lines.contains(&"interface-view: 192.168.37.1@5053 captive"));
        let view = unbound.config.split("\nview:\n").nth(1).expect("a view").split("\n\n").next().unwrap();
        assert_eq!(
            view.lines().map(str::trim).collect::<Vec<_>>(),
            [
                "name: \"captive\"",
                "local-zone: \".\" redirect",
                "local-data: \". 0 IN A 192.168.37.1\"",
                "local-zone: \"home.arpa.\" redirect",
                "local-data: \"home.arpa. 0 IN A 192.168.37.1\"",
            ]
        );
        let captive: Vec<String> = unbound.captive_data.iter().map(ToString::to_string).collect();
        assert_eq!(captive, [". A 192.168.37.1", "home.arpa. A 192.168.37.1"]);
    }

    #[test]
    fn each_group_address_has_a_listener_whose_view_names_the_appliance_there_and_a_captive_one() {
        let home: Ipv4Addr = "192.168.42.1".parse().unwrap();

        let unbound = render(lan(), &[("home".into(), home)], &[isp(53)]);

        let lines: Vec<&str> = unbound.config.lines().map(str::trim).collect();
        for line in [
            "interface: 192.168.42.1",
            "interface-action: 192.168.42.1 allow",
            "interface-view: 192.168.42.1 group-home",
            "interface: 192.168.42.1@5053",
            "interface-view: 192.168.42.1@5053 captive",
        ] {
            assert!(lines.contains(&line), "{line} in:\n{}", unbound.config);
        }
        let view = unbound.config.split("\nview:\n").nth(2).expect("a view of its own").split("\n\n").next().unwrap();
        assert_eq!(
            view.lines().map(str::trim).collect::<Vec<_>>(),
            [
                "name: \"group-home\"",
                "view-first: yes",
                "local-zone: \"home.arpa.\" static",
                "local-data: \"router.home.arpa. A 192.168.42.1\"",
                "local-data: \"wrenway.home.arpa. A 192.168.42.1\"",
            ]
        );
        let records: Vec<String> = unbound.group_data["group-home"].iter().map(ToString::to_string).collect();
        assert_eq!(records, ["router.home.arpa. A 192.168.42.1", "wrenway.home.arpa. A 192.168.42.1"]);
        let before = render(lan(), &[], &[isp(53)]);
        assert_ne!(restarting_part(&unbound.config), restarting_part(&before.config), "a new group restarts it");
    }

    #[test]
    fn the_wan_leases_dns_servers_are_the_forwarders_in_the_file_too() {
        let unbound = render(lan(), &[], &[isp(54), isp(53)]);

        assert_eq!(unbound.forwarders, [isp(53), isp(54)].into());
        assert!(
            unbound.config.ends_with(
                "\nforward-zone:\n\tname: \".\"\n\tforward-addr: 198.51.100.53\n\tforward-addr: 198.51.100.54\n"
            ),
            "{}",
            unbound.config
        );
    }

    #[test]
    fn with_no_dns_servers_unbound_resolves_from_the_root_itself() {
        let unbound = render(lan(), &[], &[]);

        assert!(unbound.forwarders.is_empty());
        assert!(!unbound.config.contains("forward-zone"));
    }

    #[test]
    fn new_forwarders_change_only_the_part_that_restarts_nothing_but_a_new_lan_address_restarts() {
        let before = render(lan(), &[], &[isp(53)]);
        let forwarders = render(lan(), &[], &[isp(54)]);
        let none = render(lan(), &[], &[]);
        let moved = render("192.168.38.1".parse().unwrap(), &[], &[isp(53)]);

        assert_eq!(restarting_part(&forwarders.config), restarting_part(&before.config));
        assert_eq!(restarting_part(&none.config), restarting_part(&before.config));
        assert_ne!(restarting_part(&moved.config), restarting_part(&before.config));
    }
}
