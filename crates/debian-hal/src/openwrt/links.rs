//! networkd's part, on a box without it: each link configured from the files the renderer writes
//! ([`crate::render::networkd`]), which stay the one description of what the box should be. It knows
//! the settings the renderer uses, and nothing more.
//!
//! - [`reload`] makes the devices the `.netdev` files name that aren't there: the LAN bridge, and the
//!   group VLANs' devices on it.
//! - [`reconfigure`] brings a link to its `.network` file, changing only what differs ([`plan`]), with
//!   one `ip` batch and one `bridge` batch, and starts or stops the port's DHCP client
//!   ([`super::dhcp_client`]).
//! - [`list`] says how each link is, in networkd's words: `configured` as its file says; `configuring`
//!   while its DHCP client has no lease or the HAL holds a port down; `unmanaged` when it isn't as its
//!   file says, on which the HAL configures it again.
//!
//! The bridge gets a hardware address of its own, made from the box's first one, as networkd gives it
//! on Debian: the kernel's would change with the ports in it.

use std::{collections::BTreeMap, net::Ipv4Addr, path::Path};

use serde::Deserialize;

use super::dhcp_client;
use crate::{
    interfaces::SYSFS,
    readback::{
        files::settings,
        ip::{self, Membership},
        networkd,
    },
    render::networkd::DIRECTORY,
    tools::{self, run, run_with_input},
};

/// A device a `.netdev` file has the box make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Device {
    /// A bridge that filters by VLAN, carrying VLAN 1 untagged on every port.
    Bridge { name: String },
    /// The VLAN `id` of `on`, as a device of its own.
    Vlan { name: String, id: u16, on: String },
}

impl Device {
    fn name(&self) -> &str {
        match self {
            Device::Bridge { name } | Device::Vlan { name, .. } => name,
        }
    }
}

/// An address a link holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address {
    pub address: Ipv4Addr,
    pub prefix: u8,
    /// Whether the kernel routes its subnet to the link.
    pub routed: bool,
}

/// What a `.network` file says of the link it matches.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Network {
    /// The file's name.
    pub file: String,
    pub addresses: Vec<Address>,
    /// The bridge it is in.
    pub bridge: Option<String>,
    /// The VLANs it carries tagged, beside VLAN 1.
    pub tagged: Vec<u16>,
    /// The DHCP client it runs.
    pub dhcp: Option<dhcp_client::Client>,
    /// Whether it is brought up whatever happens; a port may be held down.
    pub always_up: bool,
}

/// The devices `files` have the box make, in the files' order: the bridge before what is on it.
pub fn devices(files: &BTreeMap<String, String>) -> Vec<Device> {
    let made = |(name, text): (&String, &String)| {
        let said = name.ends_with(".netdev").then(|| settings(text))?;
        let get = |key: &str| said.iter().find(|(_, k, _)| k == key).map(|(_, _, v)| v.clone());
        let name = get("Name")?;
        match get("Kind")?.as_str() {
            "bridge" => Some(Device::Bridge { name }),
            "vlan" => {
                let on = files.iter().filter(|(file, _)| file.ends_with(".network")).find_map(|(_, text)| {
                    let said = settings(text);
                    let carries = said.iter().any(|(s, k, v)| s == "Network" && k == "VLAN" && *v == name);
                    carries
                        .then(|| said.into_iter().find(|(s, k, _)| s == "Match" && k == "Name").map(|(_, _, v)| v))?
                })?;
                Some(Device::Vlan { name, id: get("Id")?.parse().ok()?, on })
            }
            _ => None,
        }
    };
    files.iter().filter_map(made).collect()
}

/// What `files` say of `link`: the first `.network` file that matches it, as networkd takes it.
pub fn network(files: &BTreeMap<String, String>, link: &str) -> Option<Network> {
    let (file, said) = files.iter().filter(|(file, _)| file.ends_with(".network")).find_map(|(file, text)| {
        let said = settings(text);
        said.iter().any(|(s, k, v)| s == "Match" && k == "Name" && v == link).then_some((file, said))
    })?;
    let mut network = Network { file: file.clone(), ..Network::default() };
    let (mut dhcp, mut client) = (false, dhcp_client::Client::default());
    for (section, key, value) in &said {
        match (section.as_str(), key.as_str()) {
            ("Link", "ActivationPolicy") => network.always_up = value == "always-up",
            ("Network" | "Address", "Address") => {
                if let Some((address, prefix)) = value.split_once('/')
                    && let (Ok(address), Ok(prefix)) = (address.parse(), prefix.parse())
                {
                    network.addresses.push(Address { address, prefix, routed: true });
                }
            }
            ("Address", "AddPrefixRoute") if value == "no" => {
                if let Some(last) = network.addresses.last_mut() {
                    last.routed = false;
                }
            }
            ("Network", "Bridge") => network.bridge = Some(value.clone()),
            ("BridgeVLAN", "VLAN") => network.tagged.extend(value.parse::<u16>().ok()),
            ("Network", "DHCP") => dhcp = value == "ipv4",
            ("DHCPv4", "RouteTable") => client.table = value.parse().unwrap_or_default(),
            ("DHCPv4", "DenyList") => client.deny = value.parse().ok(),
            _ => {}
        }
    }
    network.dhcp = dhcp.then_some(client);
    Some(network)
}

/// A link as the kernel has it, from `ip -j address show`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Seen {
    pub name: String,
    /// Whether it is up, and the link it is on with it.
    pub up: bool,
    pub carrier: bool,
    /// The link it is on: a VLAN's bridge, or the built-in switch's port under one of the box's.
    pub on: Option<String>,
    pub master: Option<String>,
    /// Its IPv4 addresses that don't end, in the kernel's order.
    pub addresses: Vec<Address>,
    /// Those that end: a DHCP lease's, or on the bridge one the HAL holds in another server's range.
    pub ending: Vec<Address>,
}

/// The links in `ip -j address show`'s output.
pub fn seen(json: &str) -> Result<Vec<Seen>, String> {
    /// A lifetime that doesn't end.
    const FOREVER: u32 = u32::MAX;
    #[derive(Deserialize)]
    struct Listed {
        ifname: String,
        #[serde(default)]
        flags: Vec<String>,
        link: Option<String>,
        master: Option<String>,
        #[serde(default)]
        addr_info: Vec<Info>,
    }
    #[derive(Deserialize)]
    struct Info {
        local: Option<Ipv4Addr>,
        prefixlen: u8,
        #[serde(default)]
        noprefixroute: bool,
        valid_life_time: Option<u32>,
    }
    // An IPv6 address isn't an `Ipv4Addr`, so each address is read on its own.
    let mut listed: Vec<serde_json::Value> =
        serde_json::from_str(json).map_err(|e| format!("ip address's listing: {e}"))?;
    for link in &mut listed {
        if let Some(addresses) = link.get_mut("addr_info").and_then(|a| a.as_array_mut()) {
            addresses.retain(|a| a.get("family").is_some_and(|f| f == "inet"));
        }
    }
    let listed: Vec<Listed> =
        serde_json::from_value(listed.into()).map_err(|e| format!("ip address's listing: {e}"))?;
    Ok(listed
        .into_iter()
        .map(|l| {
            let has = |flag: &str| l.flags.iter().any(|f| f == flag);
            let (up, carrier) = (has("UP") && !has("M-DOWN"), has("LOWER_UP"));
            let (addresses, ending) = l
                .addr_info
                .iter()
                .filter(|i| i.local.is_some())
                .partition::<Vec<&Info>, _>(|i| i.valid_life_time.is_none_or(|t| t == FOREVER));
            let addresses_of = |infos: Vec<&Info>| {
                let address =
                    |i: &Info| Some(Address { address: i.local?, prefix: i.prefixlen, routed: !i.noprefixroute });
                infos.into_iter().filter_map(address).collect()
            };
            Seen {
                up,
                carrier,
                addresses: addresses_of(addresses),
                ending: addresses_of(ending),
                name: l.ifname,
                on: l.link,
                master: l.master,
            }
        })
        .collect())
}

/// What brings a link to its file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// `ip -batch`'s lines.
    pub ip: Vec<String>,
    /// `bridge -batch`'s lines, once those are carried out.
    pub bridge: Vec<String>,
}

/// What to change on the link `seen`, which carries the VLANs `carried`, to bring it to `network`.
/// The bridge's addresses are put in the file's order, the LAN's first, since the kernel sends from a
/// link's first address; one that ends stays, there and on a port whose DHCP client holds it.
pub fn plan(network: &Network, seen: &Seen, carried: &[Membership]) -> Plan {
    let name = &seen.name;
    let mut plan = Plan::default();
    if seen.master != network.bridge {
        plan.ip.push(match &network.bridge {
            Some(bridge) => format!("link set dev {name} master {bridge}"),
            None => format!("link set dev {name} nomaster"),
        });
    }
    if network.bridge.is_some() || network.dhcp.is_some() {
        // A served port holds no address, and any other only its lease's, which its DHCP client sees to.
        let stale = seen.addresses.iter().chain(seen.ending.iter().filter(|_| network.dhcp.is_none()));
        plan.ip.extend(stale.map(|a| format!("address del {}/{} dev {name}", a.address, a.prefix)));
    } else if seen.addresses != network.addresses {
        plan.ip.extend(seen.addresses.iter().map(|a| format!("address del {}/{} dev {name}", a.address, a.prefix)));
        plan.ip.extend(network.addresses.iter().map(|a| {
            let route = if a.routed { "" } else { " noprefixroute" };
            format!("address add {}/{} brd + dev {name}{route}", a.address, a.prefix)
        }));
    }
    if !seen.up {
        plan.ip.extend(seen.on.iter().map(|on| format!("link set dev {on} up")));
        plan.ip.push(format!("link set dev {name} up"));
    }
    // The bridge itself, or a port in it: VLAN 1 is the bridge's default, and there already unless
    // somebody took it off.
    let in_bridge = network.bridge.is_some();
    if in_bridge || !network.tagged.is_empty() {
        let own = if in_bridge { "" } else { " self" };
        let joins = seen.master != network.bridge;
        if !joins && !carried.contains(&Membership { vlan: 1, pvid: true, untagged: true }) {
            plan.bridge.push(format!("vlan add dev {name} vid 1 pvid untagged{own}"));
        }
        let has = |vlan: u16| !joins && carried.contains(&Membership { vlan, pvid: false, untagged: false });
        let missing = network.tagged.iter().filter(|vlan| !has(**vlan));
        plan.bridge.extend(missing.map(|vlan| format!("vlan add dev {name} vid {vlan}{own}")));
        let extra = carried.iter().filter(|m| !joins && m.vlan != 1 && !network.tagged.contains(&m.vlan));
        plan.bridge.extend(extra.map(|m| format!("vlan del dev {name} vid {}{own}", m.vlan)));
    }
    plan
}

/// How far the link `seen` is configured by `network`, in networkd's words; `client` is how its DHCP
/// client is, when it runs one.
pub fn state(network: &Network, seen: &Seen, client: Option<&dhcp_client::Seen>) -> &'static str {
    let as_said = seen.master == network.bridge
        && match (&network.bridge, &network.dhcp) {
            (Some(_), _) => seen.addresses.is_empty() && seen.ending.is_empty(),
            (None, Some(_)) => seen.addresses.is_empty() && client.is_some_and(|c| c.running),
            (None, None) => seen.addresses == network.addresses,
        };
    if !as_said || (network.always_up && !seen.up) {
        return "unmanaged";
    }
    let waiting = network.dhcp.is_some() && client.is_none_or(|c| c.lease.is_none());
    if waiting || !seen.up { "configuring" } else { "configured" }
}

/// The hardware address of the bridge `name` on a box whose first one is `first`: from both alone, so
/// the same at each boot, and locally administered.
fn hardware_address(name: &str, first: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, format!("wrenway {name} {}", first.trim()).as_bytes());
    let mut address: [u8; 6] = digest.as_ref()[..6].try_into().expect("a SHA-256 digest has 32 bytes");
    address[0] = (address[0] & 0xfc) | 0x02;
    address.map(|b| format!("{b:02x}")).join(":")
}

/// The box's first hardware address: that of its first interface on a bus, by name.
fn first_hardware_address() -> Option<String> {
    let sysfs = Path::new(SYSFS);
    let found = crate::interfaces::found(sysfs).ok()?;
    let first = found.iter().find(|f| f.bus.is_some()).or_else(|| found.first())?;
    std::fs::read_to_string(sysfs.join("class/net").join(&first.name).join("address")).ok()
}

/// Has the kernel keep a link's other addresses in a subnet when the first one goes, as networkd has it.
const KEEP_OTHER_ADDRESSES: &str = "/proc/sys/net/ipv4/conf/all/promote_secondaries";

/// Makes the devices the files name that aren't there.
pub async fn reload() -> Result<(), String> {
    std::fs::write(KEEP_OTHER_ADDRESSES, "1").map_err(|e| format!("{KEEP_OTHER_ADDRESSES}: {e}"))?;
    let files = tools::networkd_files()?;
    let missing = devices(&files).into_iter().filter(|d| !Path::new(SYSFS).join("class/net").join(d.name()).exists());
    for device in missing {
        tracing::info!("making {}", device.name());
        let line = match &device {
            Device::Bridge { name } => {
                let address = first_hardware_address().map(|first| hardware_address(name, &first));
                let address = address.map(|a| format!("address {a} ")).unwrap_or_default();
                format!("link add name {name} {address}type bridge vlan_filtering 1 vlan_default_pvid 1")
            }
            Device::Vlan { name, id, on } => format!("link add link {on} name {name} type vlan id {id}"),
        };
        run("ip", &line.split(' ').collect::<Vec<_>>()).await?;
    }
    Ok(())
}

/// Brings each of `links` to its file, as far as it goes: what the kernel refuses on one (a port whose
/// NIC is broken won't come up) holds up neither the rest of it nor the other links, as with networkd,
/// and is told by the readback that follows.
pub async fn reconfigure(links: &[&str]) -> Result<(), String> {
    let files = tools::networkd_files()?;
    // The clients that go first: each takes its lease's address with it.
    for link in links {
        if network(&files, link).is_some_and(|n| n.dhcp.is_none()) {
            dhcp_client::stop(link).await?;
        }
    }
    let seen = seen(&run("ip", &["-j", "address", "show"]).await?)?;
    let carried = ip::bridge_vlans(&run("bridge", &["-j", "vlan", "show"]).await?).unwrap_or_default();
    for link in links {
        let (Some(network), Some(seen)) = (network(&files, link), seen.iter().find(|s| s.name == *link)) else {
            continue;
        };
        let plan = plan(&network, seen, carried.get(*link).map_or(&[], Vec::as_slice));
        for (program, lines) in [("ip", &plan.ip), ("bridge", &plan.bridge)] {
            if !lines.is_empty() {
                tracing::info!("{link}: {}", lines.join("; "));
                let batch = format!("{}\n", lines.join("\n"));
                if let Err(e) = run_with_input(program, &["-force", "-batch", "-"], Some(&batch)).await {
                    tracing::warn!("{link}: {e}");
                }
            }
        }
        if let Some(client) = &network.dhcp
            && let Err(e) = dhcp_client::start(link, client).await
        {
            tracing::warn!("{link}: {e}");
        }
    }
    Ok(())
}

/// How each link is, as networkd would say it.
pub async fn list() -> Result<Vec<networkd::Link>, String> {
    let files = tools::networkd_files()?;
    let seen = seen(&run("ip", &["-j", "address", "show"]).await?)?;
    Ok(seen
        .iter()
        .map(|link| {
            let Some(network) = network(&files, &link.name) else {
                return networkd::Link {
                    name: link.name.clone(),
                    network_file: None,
                    state: "unmanaged".into(),
                    carrier: link.carrier,
                    lease: None,
                    dns: vec![],
                };
            };
            let client = network.dhcp.as_ref().map(|_| dhcp_client::seen(&link.name));
            let record = client.as_ref().and_then(|c| c.lease.clone());
            networkd::Link {
                name: link.name.clone(),
                network_file: Some(format!("{DIRECTORY}/{}", network.file)),
                state: state(&network, link, client.as_ref()).into(),
                carrier: link.carrier,
                lease: record.as_ref().map(dhcp_client::Record::lease),
                dns: record.map(|r| r.dns).unwrap_or_default(),
            }
        })
        .collect())
}

/// The number the kernel gave each link: another one under the same name is another NIC, or the same one
/// plugged in again.
fn numbers() -> BTreeMap<String, u32> {
    let links = std::fs::read_dir(Path::new(SYSFS).join("class/net")).into_iter().flatten().flatten();
    links
        .filter_map(|link| {
            let number = std::fs::read_to_string(link.path().join("ifindex")).ok()?;
            Some((link.file_name().into_string().ok()?, number.trim().parse().ok()?))
        })
        .collect()
}

/// The links in `now` that weren't in `before`, or were another one.
fn new_links<'a>(before: &BTreeMap<String, u32>, now: &'a BTreeMap<String, u32>) -> Vec<&'a str> {
    now.iter().filter(|(link, number)| before.get(*link) != Some(number)).map(|(link, _)| link.as_str()).collect()
}

/// How often the HAL looks whether a cable was pulled or plugged in ([`follow_carrier`]).
const LOOK_AT_CARRIER_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// Tells each port's DHCP client when its cable is pulled and plugged in again, for as long as the HAL
/// runs, as networkd does by itself: a lease goes with its cable, and is asked for again at once. A NIC
/// that is plugged in again is a new link, and is brought to its file.
pub async fn follow_carrier() {
    let mut had: BTreeMap<String, bool> = BTreeMap::new();
    let mut there = numbers();
    let mut every = tokio::time::interval(LOOK_AT_CARRIER_EVERY);
    loop {
        every.tick().await;
        let before = std::mem::replace(&mut there, numbers());
        let mut new = new_links(&before, &there);
        // What the HAL makes itself, it configures as it makes it.
        let made = devices(&tools::networkd_files().unwrap_or_default());
        new.retain(|link| made.iter().all(|device| device.name() != *link));
        if !new.is_empty()
            && let Err(e) = reconfigure(&new).await
        {
            tracing::warn!("configuring {}: {e}", new.join(", "));
        }
        let links = match list().await {
            Ok(links) => links,
            Err(e) => {
                tracing::debug!("can't read the links: {e}");
                continue;
            }
        };
        let files = tools::networkd_files().unwrap_or_default();
        for link in links {
            if network(&files, &link.name).is_none_or(|n| n.dhcp.is_none()) {
                had.remove(&link.name);
                continue;
            }
            let before = had.insert(link.name.clone(), link.carrier);
            let told = match (link.carrier, link.lease.is_some()) {
                (false, true) => dhcp_client::release(&link.name).await,
                (true, false) if before != Some(true) => dhcp_client::ask(&link.name).await,
                _ => dhcp_client::retry_denied(&link.name).await,
            };
            if let Err(e) = told {
                tracing::debug!("{}'s DHCP client: {e}", link.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_whose_switch_port_is_down_is_down_and_both_are_brought_up() {
        let listed = r#"[{"ifname":"port-lan1","link":"lan1","flags":["NO-CARRIER","BROADCAST","UP","M-DOWN"],
                          "master":"lan","addr_info":[]}]"#;
        let served = Network { bridge: Some("lan".into()), ..Network::default() };

        let port = seen(listed).unwrap().remove(0);

        assert!(!port.up && !port.carrier, "{port:?}");
        assert_eq!(plan(&served, &port, &[UNTAGGED]).ip, ["link set dev lan1 up", "link set dev port-lan1 up"]);
    }

    #[test]
    fn a_nic_plugged_in_again_under_its_name_is_a_new_link() {
        let of = |links: &[(&str, u32)]| links.iter().map(|(l, n)| (l.to_string(), *n)).collect();
        let before = of(&[("lan1", 3), ("usb0", 7)]);

        assert_eq!(new_links(&before, &of(&[("lan1", 3), ("usb0", 7)])), [""; 0]);
        assert_eq!(new_links(&before, &of(&[("lan1", 3)])), [""; 0]);
        assert_eq!(new_links(&before, &of(&[("lan1", 3), ("lan2", 4), ("usb0", 9)])), ["lan2", "usb0"]);
    }
    use crate::render::{
        networkd::Files,
        render,
        tests::{desired, ports},
    };

    /// The renderer's files: port 1 the WAN, port 2 a trunk and port 3 served, Home on VLAN 10.
    fn files() -> Files {
        let mut desired = desired(Some(1), &[2, 3]);
        desired.networks.trunks = vec![2];
        desired.networks.groups = vec![wrenway_hal::GroupNetwork {
            id: "home".into(),
            address: "192.168.42.1".into(),
            prefix: 24,
            vlan: Some(10),
        }];
        render(&desired, &ports()).unwrap().networkd
    }

    fn at(address: &str, prefix: u8, routed: bool) -> Address {
        Address { address: address.parse().unwrap(), prefix, routed }
    }

    fn link(name: &str) -> Seen {
        Seen { name: name.into(), up: true, carrier: true, ..Seen::default() }
    }

    const UNTAGGED: Membership = Membership { vlan: 1, pvid: true, untagged: true };

    fn tagged(vlan: u16) -> Membership {
        Membership { vlan, pvid: false, untagged: false }
    }

    #[test]
    fn the_renderers_files_make_the_bridge_and_then_each_vlans_device_on_it() {
        assert_eq!(
            devices(&files().files),
            [Device::Bridge { name: "lan".into() }, Device::Vlan { name: "lan.10".into(), id: 10, on: "lan".into() }]
        );
    }

    #[test]
    fn every_file_the_renderer_writes_is_understood() {
        let files = files();
        let of = |link: &str| network(&files.files, link).unwrap();

        let lan = of("lan");
        assert_eq!(lan.addresses, [at("192.168.37.1", 24, true), at("192.168.42.1", 24, true)]);
        assert_eq!((lan.tagged, lan.always_up, lan.dhcp), (vec![10], true, None));
        assert_eq!(of("lan.10").addresses, [at("192.168.42.1", 24, false)]);
        let wan = of("wp1");
        assert_eq!(wan.dhcp, Some(dhcp_client::Client { table: 101, deny: Some("192.168.37.1".parse().unwrap()) }));
        assert_eq!((wan.bridge, wan.always_up), (None, false));
        assert_eq!((of("wp2").bridge, of("wp2").tagged), (Some("lan".into()), vec![10]));
        assert_eq!((of("wp3").bridge, of("wp3").tagged), (Some("lan".into()), vec![]));
        assert_eq!(network(&files.files, "eth9"), None);
        assert!(files.links.iter().all(|(name, link)| of(name).file == link.file));
    }

    #[test]
    fn a_new_bridge_gets_its_addresses_with_the_lans_first_and_carries_the_group_vlans_itself() {
        let lan = network(&files().files, "lan").unwrap();

        let plan = plan(&lan, &Seen { up: false, ..link("lan") }, &[UNTAGGED]);

        assert_eq!(
            plan.ip,
            [
                "address add 192.168.37.1/24 brd + dev lan",
                "address add 192.168.42.1/24 brd + dev lan",
                "link set dev lan up"
            ]
        );
        assert_eq!(plan.bridge, ["vlan add dev lan vid 10 self"]);
    }

    #[test]
    fn a_link_that_is_as_its_file_says_isnt_touched_nor_is_an_address_held_on_the_bridge() {
        let files = files().files;
        let lan = network(&files, "lan").unwrap();
        let seen = Seen { addresses: lan.addresses.clone(), ending: vec![at("192.0.2.7", 24, false)], ..link("lan") };
        assert_eq!(plan(&lan, &seen, &[UNTAGGED, tagged(10)]), Plan::default());
        assert_eq!(state(&lan, &seen, None), "configured");

        let trunk = network(&files, "wp2").unwrap();
        let seen = Seen { master: Some("lan".into()), ..link("wp2") };
        assert_eq!(plan(&trunk, &seen, &[UNTAGGED, tagged(10)]), Plan::default());
        assert_eq!(state(&trunk, &seen, None), "configured");
    }

    #[test]
    fn the_lans_address_that_moves_is_put_back_first() {
        let lan = network(&files().files, "lan").unwrap();
        let before = vec![at("192.168.42.1", 24, true), at("192.168.37.1", 24, true)];

        let plan = plan(&lan, &Seen { addresses: before, ..link("lan") }, &[UNTAGGED, tagged(10)]);

        assert_eq!(plan.ip.len(), 4);
        assert_eq!(plan.ip[2], "address add 192.168.37.1/24 brd + dev lan");
    }

    #[test]
    fn a_port_that_joins_the_bridge_gives_up_its_lease_and_one_that_leaves_gets_a_client() {
        let files = files().files;
        let was_wan = Seen { ending: vec![at("198.51.100.7", 24, false)], ..link("wp2") };

        let joins = plan(&network(&files, "wp2").unwrap(), &was_wan, &[]);
        assert_eq!(joins.ip, ["link set dev wp2 master lan", "address del 198.51.100.7/24 dev wp2"]);
        assert_eq!(joins.bridge, ["vlan add dev wp2 vid 10"]);

        let was_served = Seen { master: Some("lan".into()), ..link("wp1") };
        let leaves = plan(&network(&files, "wp1").unwrap(), &was_served, &[UNTAGGED]);
        assert_eq!(leaves, Plan { ip: vec!["link set dev wp1 nomaster".into()], bridge: vec![] });
    }

    #[test]
    fn a_port_that_is_no_trunk_any_more_loses_the_group_vlans() {
        let served = network(&files().files, "wp3").unwrap();
        let seen = Seen { master: Some("lan".into()), ..link("wp3") };

        assert_eq!(plan(&served, &seen, &[UNTAGGED, tagged(10)]).bridge, ["vlan del dev wp3 vid 10"]);
    }

    #[test]
    fn a_link_is_unmanaged_when_it_isnt_as_its_file_says_and_configuring_while_it_waits() {
        let files = files().files;
        let of = |name: &str| network(&files, name).unwrap();
        let waiting = dhcp_client::Seen { running: true, lease: None };

        assert_eq!(state(&of("wp2"), &link("wp2"), None), "unmanaged", "a served port out of the bridge");
        assert_eq!(state(&of("lan"), &Seen { up: false, ..link("lan") }, None), "unmanaged", "the bridge taken down");
        assert_eq!(state(&of("wp1"), &link("wp1"), None), "unmanaged", "a port without its DHCP client");
        assert_eq!(state(&of("wp1"), &link("wp1"), Some(&waiting)), "configuring", "no lease yet");
        let held_down = Seen { up: false, master: Some("lan".into()), ..link("wp2") };
        assert_eq!(state(&of("wp2"), &held_down, None), "configuring", "a port the HAL holds down");
    }

    #[test]
    fn ips_listing_tells_a_links_carrier_and_which_addresses_end() {
        let json = r#"[{"ifname":"wan","flags":["BROADCAST","MULTICAST","UP","LOWER_UP"],"addr_info":[
              {"family":"inet","local":"198.51.100.7","prefixlen":24,"noprefixroute":true,"valid_life_time":3500},
              {"family":"inet6","local":"fe80::1","prefixlen":64,"valid_life_time":4294967295}]},
            {"ifname":"lan1","flags":["NO-CARRIER","BROADCAST","MULTICAST","UP"],"master":"lan","addr_info":[]}]"#;

        let seen = seen(json).unwrap();

        assert_eq!(seen[0].ending, [at("198.51.100.7", 24, false)]);
        assert!(seen[0].addresses.is_empty() && seen[0].carrier);
        assert_eq!((seen[1].up, seen[1].carrier, seen[1].master.as_deref()), (true, false, Some("lan")));
    }

    #[test]
    fn the_bridges_hardware_address_is_the_boxs_own_and_locally_administered() {
        let address = hardware_address("lan", "02:00:00:00:00:01\n");

        assert_eq!(address, hardware_address("lan", "02:00:00:00:00:01"));
        assert_ne!(address, hardware_address("lan", "02:00:00:00:00:02"));
        assert_eq!(u8::from_str_radix(&address[..2], 16).unwrap() & 0b11, 0b10);
        assert_eq!(address.len(), 17);
    }
}
