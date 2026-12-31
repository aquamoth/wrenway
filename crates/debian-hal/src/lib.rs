//! The Debian HAL: the HAL of the first platform, a Debian 13 image on an x86 box. See
//! `docs/design/hal.md`, and "Where the Debian HAL's parts go" in `docs/development/hal.md`.
//!
//! It is a program of its own (`main.rs`), which systemd starts on the core's first connection to
//! the HAL's socket. It holds no business logic, and keeps nothing between boots but the plugins it
//! unpacked and their data, on `/var`, of which none runs before the core names it again. When it
//! starts it changes nothing on the box: after a restart the kernel still holds what it last converged,
//! and the core hands every area over again.
//!
//! Pure parts, unit-tested on Rust values and recorded tool output:
//!
//! - [`ports`]: the port table: which interface is which port.
//! - [`box_id`]: which box this is, derived from its machine ID, for the handshake.
//! - [`render`]: the renderer: the desired state of every area in, the OS configuration out.
//! - [`readback`]: each tool's listing parsed, and compared with what was rendered.
//! - [`upstream`]: what each port sees upstream, folded into `upstream` observations.
//! - [`leases`]: the leases the DHCP server hands out, from its lease file and its lease signals.
//! - [`internet`]: when to run the internet check on each port, and the DNS it asks ([`internet::dns`]).
//! - [`phones`]: the phones plugged into the box that share their mobile internet, and their numbers.
//! - [`at_home`]: whether such a phone is on the home's own network too, by a packet sent out through it.
//! - [`changeover`]: the lines the box has just left for another, and ending what is open on them.
//! - [`internet_off`]: the groups whose internet is off, each until its time, and what a clock jump
//!   means for them.
//! - [`probe`]: another router on a served port, or a port the HAL listens on, from the offers that
//!   answer the HAL's own DHCPDISCOVER, which it never takes.
//! - [`renewal`]: a device on a served port renewing a lease from another network with a server the
//!   box isn't, and the refusal the HAL sends it in that server's name (#188).
//! - [`listening`]: which ports the HAL has listened on long enough, since their link came up, to
//!   tell whether another router is there.
//! - [`holding`]: the address the box holds in another DHCP server's range before Activate, the
//!   lease that server gives a port, asked for, renewed and dropped (#318).
//! - [`presence`]: the neighbour table's entries on the LAN in, `presence` out, and which entries
//!   to make managed or forget.
//! - [`host_routes`]: the devices the box reaches through a group VLAN's device, each by a route of
//!   its own, since the bridge holds the subnet they share.
//! - [`hearing`]: every hardware address a frame comes in from on the ports, and the filter that
//!   lets the HAL hear only someone new, or someone who moved.
//! - [`dropped_vlans`]: the tagged frames the bridge drops on a served port that doesn't carry their
//!   VLAN, what the HAL logs and reports of them, and the filter that lets it hear only those (#192).
//! - [`lldp`]: what each neighbour on the ports says of itself by LLDP, read from its frames, kept for
//!   as long as it stands, and reported as `lldp` (#207).
//! - [`factory`]: finding devices at a factory address by ARP, the address the probe namespace takes
//!   to ask, and the relays to them, each to a device that answered, closed when idle (#213).
//! - [`bpf`]: the classic BPF instructions the packet sockets' filters are made of.
//! - [`link_speed`]: what each port runs at, and what it and the far end advertise.
//! - [`radius_requests`]: each request FreeRADIUS accepted, from its line in the journal.
//! - [`radius_disconnect`]: a RADIUS Disconnect, what `radclient` sends a switch to let a device go,
//!   and what it answered.
//! - [`drift`]: the parts the HAL converges and reads back, when the drift loop reads which back, and
//!   the process behind a change to the ruleset.
//! - [`netlink`]: netlink's own form, its messages and their attributes.
//! - [`servers`]: what each device carries with each server on the internet, by the server's name: read
//!   from the openings of its connections, the answers to its lookups and the kernel's byte counts (#390).
//! - [`disks`]: the box's disks from `lsblk`'s listing, and which one it runs from, for an install.
//! - [`mdns`]: what the mDNS responder (`wrenway-mdns`) answers: `router.local` and `wrenway.local`
//!   to each device from the box's address in the device's own subnet; and [`discovery`]: what it passes
//!   on between the groups' networks, so that a group finds the devices it may connect to (#454).
//! - [`announced`]: the names devices announce for themselves, which `wrenway-mdns` hears and tells the HAL in
//!   a file, and whose each is (#506).
//! - [`install`]: what the HAL and the install program (`wrenway-install`) agree on, and their
//!   decisions: the request, the tools' arguments, the phases as the unit's status, the staging tree.
//! - [`plugins`]: what the HAL, its program for the plugins (`wrenway-plugins`) and their units agree on,
//!   the plugins area checked, and what the HAL knows and tells of each plugin.
//! - [`screen`]: what the box's screen shows of its Wi-Fi: the QR code that joins it, with its name,
//!   drawn into a PNG, and written where the screen finds it, or taken away.
//!
//! Edges, kept thin:
//!
//! - [`converge`]: the convergers, one per tool, each with the smallest change (its plan is pure).
//! - [`tools`]: running `ip`, `nft` and `tc`, and reading what they list.
//! - [`platform`]: which OS the HAL runs on, Debian or OpenWrt (#373), which picks between two sets of
//!   the edges below.
//! - [`services`]: the daemons, under systemd or procd; [`links`]: the links, configured by networkd or
//!   by the HAL itself; [`openwrt`]: OpenWrt's side of both, and its leases, log and power.
//! - `bus`: the system bus, where dnsmasq's lease signals come (Linux).
//! - `packet`: the packet sockets of the probe and of hearing, on `ETH_P_ALL` (Linux).
//! - `neighbours`: the neighbour table over rtnetlink, which presence follows (Linux).
//! - `probe_namespace`: the HAL's own network namespace, held by a thread of its own, where it finds
//!   devices at a factory address and opens the core's relays to them (Linux).
//! - `events`: the changes to the nftables ruleset and the new links, which the drift loop follows
//!   (Linux).
//! - [`interfaces`]: the Ethernet interfaces on the box now, from sysfs, and what each one's link
//!   runs at (Linux).
//! - [`internet::check`]: the internet check itself, over sockets bound to one port (Linux).
//! - [`speed`]: the speed tests: the internet's, over HTTP on sockets bound to the WAN port, and a
//!   node's, with `iperf3` (Linux).
//! - [`clock`]: the time now, and the core's alarm; what the alarm and a clock jump mean (pure,
//!   whatever the timer).
//! - `timerfd`: the timer on the box, a timerfd with cancel-on-set, for the clock and for internet
//!   off (Linux).
//! - [`observations`]: the observation stream.
//! - [`hal`]: the contract as this HAL answers it, area by area.
//! - [`systemd`]: the socket systemd hands over, and `READY=1` and `WATCHDOG=1` back.
//! - [`live`]: whether the box runs live, from the file system on `/var`, read once at the start.
//! - [`power`]: turning the box off and restarting it, and the OS's part of a factory reset, through
//!   PID 1.
//! - [`staging`]: copying the carried snapshot into the install's staging tree, as it is, links too.
//! - `plugin_store`: the plugins on `/var`: a plugin file unpacked there, a version checked again or
//!   listed, and a plugin erased (Linux).
//! - The install program, `wrenway-install` (`src/bin/`): the install itself, in the image's unit.
//! - The mDNS responder, `wrenway-mdns` (`src/bin/`): its sockets, in the image's unit, unprivileged.
//! - The plugins' program, `wrenway-plugins` (`src/bin/`): the one that writes their store, in the
//!   image's unit.
//!
//! The whole HAL is tested by the behaviour suite (`crates/behaviour`), through the contract only.

pub mod announced;
pub mod at_home;
pub mod box_id;
pub mod bpf;
#[cfg(target_os = "linux")]
pub mod bus;
pub mod changeover;
pub mod clock;
pub mod converge;
pub mod discovery;
pub mod disks;
pub mod drift;
pub mod dropped_vlans;
#[cfg(target_os = "linux")]
pub mod events;
pub mod factory;
pub mod firmware;
pub mod hal;
pub mod hearing;
pub mod holding;
pub mod host_routes;
pub mod install;
pub mod interfaces;
pub mod internet;
pub mod internet_off;
pub mod leases;
pub mod link_speed;
pub mod links;
pub mod listening;
pub mod live;
pub mod lldp;
pub mod mdns;
#[cfg(target_os = "linux")]
pub mod neighbours;
pub mod netlink;
pub mod observations;
pub mod openwrt;
#[cfg(target_os = "linux")]
pub mod packet;
pub mod phones;
pub mod platform;
#[cfg(target_os = "linux")]
pub mod plugin_store;
pub mod plugins;
pub mod ports;
pub mod power;
pub mod presence;
pub mod probe;
#[cfg(target_os = "linux")]
pub mod probe_namespace;
pub mod radius_disconnect;
pub mod radius_requests;
pub mod readback;
pub mod render;
pub mod renewal;
#[cfg(unix)]
pub mod screen;
pub mod servers;
pub mod services;
#[cfg(unix)]
pub mod speed;
pub mod staging;
#[cfg(unix)]
pub mod systemd;
#[cfg(target_os = "linux")]
pub mod timerfd;
pub mod tools;
pub mod upgrade;
pub mod upstream;
