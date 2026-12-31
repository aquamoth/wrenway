//! `wrenway-sim`: the hardware simulator. See `docs/development.md`.
//!
//! It stands in for the HAL on the HAL's socket, so the real core, REST API and web UI run with
//! no hardware and no VM. With no subcommand it runs; the other subcommands talk to a running one
//! through its control socket. Every subcommand exits 0 when it worked and 1 when it didn't.

mod browsers;
mod control;
mod hal;
mod phones;
mod plugins;
mod slots;
mod world;

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

use clap::{Parser, Subcommand};
use wrenway_hal::{
    CONTRACT_VERSION, Hal,
    varlink::{Endpoint, HalServer},
};

use control::{
    areas::AreasProxy, clock::ClockProxy, devices::DevicesProxy, firmware::FirmwareProxy, install::InstallProxy,
    makers::MakersProxy, name_filters::NameFiltersProxy, plugins::PluginsProxy, ports::PortsProxy,
    releases::ReleasesProxy, snmp::SnmpProxy, speed_tests::SpeedTestsProxy,
};

/// The hardware simulator: a stand-in for the HAL, for development. Run it with no subcommand,
/// then drive it with the subcommands from another terminal.
#[derive(Debug, Parser)]
#[command(name = "wrenway-sim", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// The HAL's socket, which the core connects to: a Unix socket (unix:PATH, or just PATH) or TCP
    /// on the loopback (tcp:127.0.0.1:PORT). A Unix socket by default, and TCP on Windows.
    #[arg(long, global = true, value_name = "SOCKET", default_value_t = Endpoint::development_default())]
    socket: Endpoint,

    /// The simulator's control socket, which its subcommands (or `varlinkctl`) talk to, written as
    /// --socket is.
    #[arg(long, global = true, value_name = "SOCKET", default_value_t = default_control())]
    control: Endpoint,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the simulator (the same as no subcommand). It prints each desired state the core hands it.
    Run {
        /// Answer the handshake with this contract version, to see a core refuse a HAL it
        /// doesn't support.
        #[arg(long, value_name = "VERSION", default_value_t = CONTRACT_VERSION)]
        contract_version: u32,
        /// Where the core serves HTTPS (its `--https`), which a device's browser reaches (`browse`).
        #[arg(long, value_name = "ADDRESS", default_value_t = default_core_https())]
        core_https: SocketAddr,
        /// The port switches, access points and printers answer SNMP on (`snmp`): the core's
        /// `--snmp-port`. Not 161, which needs privileges to bind.
        #[arg(long, value_name = "PORT", default_value_t = wrenway_snmp::DEVELOPMENT_PORT)]
        snmp_port: u16,
        /// The port a GS1900 (`gs1900`) serves its web UI on over HTTPS: the core's
        /// `--switch-https-port`. Not 443, which needs privileges to bind.
        #[arg(long, value_name = "PORT", default_value_t = 1443)]
        switch_https_port: u16,
        /// The port a GS1900 or a GS108T serves its web UI on over plain HTTP: the core's `--switch-http-port`.
        #[arg(long, value_name = "PORT", default_value_t = 1080)]
        switch_http_port: u16,
        /// The port a Zyxel NWA (`zyxel-nwa`) serves its CLI on over SSH: the core's
        /// `--access-point-ssh-port`. Not 22, which needs privileges to bind.
        #[arg(long, value_name = "PORT", default_value_t = 1022)]
        access_point_ssh_port: u16,
        /// How long ago the box booted as the simulator starts: 0s, 90s, 2m, PT2M. An hour unless
        /// given, so the recovery, which only the first ten minutes after boot may open, stays out of
        /// the way of what isn't about it.
        #[arg(long, value_name = "DURATION", default_value = "1h")]
        since_boot: String,
        /// Which box this is, as the handshake names it: another id is another box, as a
        /// configuration file from one restored onto another shows.
        #[arg(long, value_name = "ID", default_value = DEFAULT_BOX)]
        box_id: String,
        /// Run live, as a box booted from the install stick: its state in memory. The handshake says
        /// so.
        #[arg(long)]
        live: bool,
        /// Run as a box whose card couldn't take its `/var` and its second slot (a Raspberry Pi's):
        /// too small for them, or it failed. It never runs live. The handshake says why.
        #[arg(long, value_enum, value_name = "PROBLEM")]
        card: Option<CardKind>,
        /// How many Ethernet ports the box has, numbered from 1, as its handshake names them: 1 is a
        /// box with a single port.
        #[arg(long, value_name = "COUNT", default_value_t = world::DEFAULT_PORTS, value_parser = clap::value_parser!(u32).range(1..))]
        ports: u32,
        /// The box's own radio, as its handshake tells of it: none; one that serves the setup Wi-Fi's
        /// two networks at once (pair); or one that serves a single network at a time, as a Raspberry
        /// Pi's does (one-network); or a Wi-Fi card that can't serve a Wi-Fi (unusable).
        #[arg(long, value_enum, default_value = "none")]
        radio: RadioKind,
        /// The version the box runs, kept, its other slot empty: the simulator's own unless given.
        #[arg(long, value_name = "VERSION", default_value = env!("CARGO_PKG_VERSION"))]
        firmware: String,
        /// The folder the example plugin is published in, for a core started with --plugins-from on it,
        /// and unpacked in: the simulator's own, made anew as it starts.
        #[arg(long, value_name = "DIR", default_value_os_t = default_plugins())]
        plugins: PathBuf,
        /// Run as a box too small for plugins, whatever --plugins says: it takes none. The handshake
        /// says so.
        #[arg(long)]
        no_plugins: bool,
        /// The folder the releases of Wrenway are published in, for a core started with --releases-from on
        /// it: made anew as the simulator starts, with none in it (release publish).
        #[arg(long, value_name = "DIR", default_value_os_t = default_releases())]
        releases: PathBuf,
        /// The folder the firmware of switches and access points is published in, for a core started with
        /// --device-firmware-from on it: made anew as the simulator starts, with none in it
        /// (device-firmware).
        #[arg(long, value_name = "DIR", default_value_os_t = default_device_firmware())]
        device_firmware: PathBuf,
        /// The folder the lists of names a plugin has refused are published in, for a core started with
        /// --name-lists-from on it: made anew as the simulator starts, with a made-up name on each
        /// (name-lists).
        #[arg(long, value_name = "DIR", default_value_os_t = default_name_lists())]
        name_lists: PathBuf,
    },
    /// A device asks for an address and gets a lease, which the simulator reports to the core.
    Lease {
        /// The device's hardware address, such as 02:00:00:00:00:01.
        hardware_address: String,
        /// The name the device gives for itself.
        #[arg(long)]
        hostname: Option<String>,
        /// The port of the box it is plugged into, which moves it there. Left out, it stays
        /// where it is, or is plugged into port 1 when new.
        #[arg(long)]
        port: Option<u32>,
        /// The switch or access point it is plugged into instead, by its hardware address (one `snmp`
        /// runs): --port is then that switch's port, and without --port it is on the access point's
        /// Wi-Fi.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        on: Option<String>,
        /// On an access point's Wi-Fi, the signal it is heard at, in dBm, which the access point lists
        /// with its Wi-Fi clients: -50 unless given. Given again, it changes.
        #[arg(long, value_name = "DBM", allow_hyphen_values = true)]
        signal: Option<i32>,
        /// Its address comes from the subnet the box serves it from now, as a real device's does: its
        /// group's from Activate on (Untrusted's for one the core hasn't placed yet), the LAN's before.
        /// Without it, the address is on this computer's
        /// loopback so that a browser can come from it (`browse`); with it, none can.
        #[arg(long)]
        in_subnet: bool,
        /// The vendor class its DHCP client sends (option 60), such as "MSFT 5.0" or
        /// "android-dhcp-14", from now on (#224).
        #[arg(long, value_name = "CLASS")]
        vendor_class: Option<String>,
        /// The options its DHCP client asks for (option 55), by code, in its order, comma-separated,
        /// such as 1,121,3,6,15,119,252, from now on (#224).
        #[arg(long, value_name = "CODES", value_delimiter = ',')]
        asks_for: Option<Vec<u8>>,
    },
    /// A device is on the network at an address it didn't get from the box: another DHCP server handed
    /// it out (#321), or it was set by hand. The simulator reports it online there, with no lease. It
    /// asks the box for an address with `lease`.
    Online {
        /// The device's hardware address, such as 02:00:00:00:00:01.
        hardware_address: String,
        /// Its IPv4 address, such as 192.168.1.50.
        ip_address: String,
        /// The port of the box it is plugged into, as with `lease`.
        #[arg(long)]
        port: Option<u32>,
        /// The switch or access point it is plugged into instead, as with `lease`.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        on: Option<String>,
    },
    /// A device announces a name for itself on the network, and what it is, as a printer or a TV does over mDNS (#506).
    Announce {
        /// Its hardware address, such as 02:00:00:00:00:01.
        hardware_address: String,
        /// The name, such as "Kitchen printer".
        name: String,
        /// What it is, where it tells.
        #[arg(long, value_enum)]
        kind: Option<AnnouncedAs>,
    },
    /// A device leaves the network: it is offline until it asks for an address again (`lease`). A
    /// switch, an access point or a printer (`snmp`) leaves as when it is unplugged: it stops
    /// answering SNMP too, until `snmp` starts it again.
    Leave {
        /// Its hardware address, such as 02:00:00:00:00:01.
        hardware_address: String,
    },
    /// A device joins the box's own Wi-Fi (`run --radio`), from wherever it was: the box hears it on
    /// its radio from now, until `lease --port` or `lease --on` plugs it in somewhere. It asks for
    /// its address with `lease`, before or after.
    Join {
        /// Its hardware address, such as 02:00:00:00:00:01.
        hardware_address: String,
    },
    /// What a device hears of the access points: it answers so when an OpenWrt access point it is on
    /// (`openwrt --wifi-router`, `lease --on`) asks it, as when someone measures the Wi-Fi with it. Until
    /// then it answers nothing.
    Hears {
        /// The device's hardware address, such as 02:00:00:00:00:01.
        hardware_address: String,
        /// Each radio it hears, on 2.4 or 5 GHz, with its signal in dBm:
        /// 02:00:00:00:00:23/5=-61. None: it hears nothing.
        #[arg(value_name = "ACCESS_POINT/BAND=DBM", value_parser = heard_radio)]
        radios: Vec<control::devices::HeardRadio>,
    },
    /// A browser on a device that has a lease: a port on 127.0.0.1 that reaches the core as that
    /// device, from its address. Open https://localhost:PORT in a browser of its own. It prints
    /// the port's address as JSON.
    Browse {
        /// The device's hardware address, such as 02:00:00:00:00:01.
        hardware_address: String,
    },
    /// A device looks a name up: what the box's resolver answers it, by the name filters the core handed
    /// for the access group it is in. It prints it as JSON.
    LookUp {
        /// The device's hardware address, such as 02:00:00:00:00:01.
        hardware_address: String,
        /// The name, such as www.example.com.
        name: String,
    },
    /// What the lists of names have, from the next time the core fetches them: adult.example.com on that of
    /// adult sites, vpn.example.com and search.example.com on the others.
    NameLists {
        /// As many made-up adult sites more: site-1.adult.example and up.
        #[arg(long, value_name = "COUNT", default_value_t = 0, value_parser = clap::value_parser!(u32).range(..=2_000_000))]
        made_up: u32,
        /// None of them can be fetched instead.
        #[arg(long, conflicts_with = "made_up")]
        unreachable: bool,
    },
    /// A cable to a router that hands out addresses goes into a port, and its DHCP server gives the
    /// appliance a lease, which the simulator reports to the core. It may be the modem, a router
    /// upstream, or an old router left on the LAN side.
    Upstream {
        /// The port, by its number on the box.
        port: u32,
        /// The internet comes through it at once.
        #[arg(long)]
        internet: bool,
        /// The leased address, with the first of its /24 as the gateway: one in the LAN subnet
        /// (`show` has it in `networks`) makes the core pick another before Activate. Left out,
        /// port N gets 198.51.100.(100 + N).
        #[arg(long, value_name = "IP_ADDRESS")]
        address: Option<String>,
        /// The hardware address its offers come from, such as 02:00:00:00:01:01: the core names the
        /// router or access point with it as the one handing out addresses on the LAN before Activate.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        server: Option<String>,
        /// The router answers on this VLAN behind the port instead, tagged, as someone else's network
        /// that runs it (#319): the core stops all its DHCP before Activate while it is one the router
        /// uses. The port's lease on the LAN untagged stays as it is; `--internet` and `--address`
        /// don't go with it. Its offers come from `--server`, or 02:00:00:00:01:<port in hex>.
        #[arg(long, value_name = "VLAN_ID", conflicts_with_all = ["internet", "address"])]
        vlan: Option<u16>,
    },
    /// The cable on a port is pulled: its upstream and its lease are gone, on its VLANs too.
    Unplug {
        /// The port, by its number on the box.
        port: u32,
    },
    /// A phone is plugged into the box's USB (#507), or is as said here from now on. The core uses its
    /// mobile internet, once it shares it, while the internet cable has none. It prints every phone
    /// plugged in as JSON.
    Phone {
        /// Its model, such as "Pixel 7a": a phone with another is another phone.
        name: String,
        /// It shares its internet (USB tethering is on).
        #[arg(long)]
        shares: bool,
        /// Its mobile internet doesn't work.
        #[arg(long)]
        no_internet: bool,
        /// It is on the home's own Wi-Fi too, with this hardware address: that of a device the core knows
        /// (`lease`). The HAL sees it once the internet goes over the phone.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        at_home: Option<String>,
        /// Bits per second that come in over it, for as long as it shares its internet.
        #[arg(long, value_name = "BPS", default_value_t = 0)]
        receives: u64,
        /// Bits per second that go out over it.
        #[arg(long, value_name = "BPS", default_value_t = 0)]
        sends: u64,
        /// It is pulled out.
        #[arg(long, conflicts_with_all = ["shares", "no_internet", "at_home", "receives", "sends"])]
        unplug: bool,
    },
    /// The internet beyond a port's upstream comes up or goes down.
    Internet {
        /// The port, by its number on the box.
        port: u32,
        state: UpOrDown,
    },
    /// Something with a fixed address answers SNMP from its own address on the computer's loopback,
    /// as a switch, an access point or a printer does. It never asks for an address, but it is on
    /// the network, so the core hears it online at that address, and reads it there, until it
    /// leaves (`leave`). It prints what answers as JSON.
    Snmp {
        kind: SnmpKind,
        /// Its address on the computer's loopback, such as 127.0.3.10.
        ip_address: String,
        /// Its hardware address, such as 02:00:00:00:00:21.
        hardware_address: String,
        /// The name it gives for itself.
        #[arg(long)]
        name: String,
        /// Its make and model, as it describes itself.
        #[arg(long)]
        model: String,
        /// The port of the box it is plugged into. Left out, where it was before, or port 1.
        #[arg(long)]
        port: Option<u32>,
        /// The switch or access point it is plugged into instead, by its hardware address (one `snmp`
        /// runs already): --port is then that switch's port, and without --port it is on the access
        /// point's Wi-Fi, as an extender is.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        on: Option<String>,
        /// On an access point's Wi-Fi, the signal it is heard at, in dBm, which the access point lists
        /// with its Wi-Fi clients: -50 unless given.
        #[arg(long, value_name = "DBM", allow_hyphen_values = true)]
        signal: Option<i32>,
        /// How many Ethernet ports a switch has: 8 unless told.
        #[arg(long)]
        ports: Option<u32>,
        /// A switch's port towards the box: its last unless told.
        #[arg(long)]
        uplink: Option<u32>,
        /// A switch or an access point that doesn't speak LLDP: its neighbours don't hear it, nor it
        /// them. Its forwarding table still tells who is behind each port.
        #[arg(long)]
        no_lldp: bool,
    },
    /// A GS1900-10HP as it comes from the factory answers SNMP from its own address on the computer's
    /// loopback, as `snmp switch` has one answer (10 ports, its uplink port 10), and serves its web UI
    /// there on --switch-https-port and --switch-http-port: the core offers to adopt it, and adopts it
    /// through both. It prints what answers as JSON.
    Gs1900 {
        /// Its address on the computer's loopback, such as 127.0.3.30.
        ip_address: String,
        /// Its hardware address, such as 02:00:00:00:00:30.
        hardware_address: String,
        /// The port of the box it is plugged into. Left out, where it was before, or port 1.
        #[arg(long)]
        port: Option<u32>,
        /// The switch it is plugged into instead, by its hardware address: --port is then that
        /// switch's port.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        on: Option<String>,
        /// The firmware it tells it runs, such as V2.90(AAZI.4). Left out, V2.90(AAZI.3).
        #[arg(long, value_name = "VERSION")]
        firmware: Option<String>,
    },
    /// A GS108T v1 on port 8, found at its fallback address until adopted.
    Gs108t {
        /// Its address on the computer's loopback, such as 127.0.3.30.
        ip_address: String,
        /// Its hardware address, such as 02:00:00:00:00:30.
        hardware_address: String,
        /// The port of the box it is plugged into. Left out, where it was before, or port 1.
        #[arg(long)]
        port: Option<u32>,
        /// The switch it is plugged into instead, by its hardware address: --port is then that
        /// switch's port.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        on: Option<String>,
        /// Its first SNMP management station is taken but never added: its adoption fails at
        /// "Enable monitoring", and Try again adopts it.
        #[arg(long)]
        ignore_station_once: bool,
        /// It takes its lease on the Infrastructure network but isn't heard there until
        /// `release-lease`: its adoption waits at "Wait for device on management network" meanwhile.
        #[arg(long)]
        hold_lease: bool,
    },
    /// An OpenWrt switch at its first boot is plugged in: at its factory address, 192.168.1.1, it asks
    /// for no address and answers no SNMP, but the core finds it there through the simulator's HAL
    /// (with every reading of the switches, and soon after it is first heard), relays to it, and offers
    /// to adopt it over its ubus, which it serves over HTTPS on --switch-https-port at an address of
    /// the computer's loopback of its own (4 ports, lan4 its uplink). Adopted, it is at its lease
    /// there. It prints where it is as JSON.
    Openwrt {
        /// Its hardware address, such as 02:00:00:00:00:31.
        hardware_address: String,
        /// The port of the box it is plugged into. Left out, where it was before, or port 1.
        #[arg(long)]
        port: Option<u32>,
        /// The switch it is plugged into instead, by its hardware address: --port is then that
        /// switch's port.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        on: Option<String>,
        /// It is a Wi-Fi router with OpenWrt, with one radio and a WAN socket (5 ports): adopted, the
        /// core can measure its speed (`speed-test`).
        #[arg(long)]
        wifi_router: bool,
    },
    /// A Zyxel NWA50AX PRO at its factory settings is plugged in: it asks for a lease with its
    /// hostname, NWA50AX-PRO, at an address of the computer's loopback of its own, where it serves its
    /// CLI over SSH on --access-point-ssh-port, and the core offers to adopt it with the password on
    /// its label. It prints where it is as JSON.
    ZyxelNwa {
        /// Its hardware address, such as 02:00:00:00:00:61.
        hardware_address: String,
        /// The password on its label.
        #[arg(long, default_value = "label-password")]
        label: String,
        /// The port of the box it is plugged into. Left out, where it was before, or port 1.
        #[arg(long)]
        port: Option<u32>,
        /// The switch it is plugged into instead, by its hardware address: --port is then that
        /// switch's port.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        on: Option<String>,
    },
    /// A GS108T plugged in with --hold-lease is heard at its lease, at last.
    ReleaseLease {
        /// The switch, by its hardware address.
        hardware_address: String,
    },
    /// Restart a GS1900, GS108T or OpenWrt switch with the settings it saved.
    /// A GS108T keeps every change even if adoption stopped halfway.
    PowerCycle {
        /// The switch, by its hardware address.
        hardware_address: String,
    },
    /// A device that takes power is plugged into a port of a GS1900 (`gs1900`) with PoE (#237): the
    /// port powers it while its PoE is on. It prints the port as JSON.
    Poe {
        /// The GS1900, by its hardware address.
        hardware_address: String,
        /// Its port, by its number.
        port: u32,
        /// The device's class, 0 to 4. Left out, the device is unplugged.
        class: Option<u8>,
    },
    /// A port of a GS1900 (`gs1900`) or a GS108T (`gs108t`) carries traffic (#340): its byte counters
    /// rise by as much from now on, and the core tells the rate at its next readings. It prints the
    /// port as JSON.
    Traffic {
        /// The switch, by its hardware address.
        hardware_address: String,
        /// Its port, by its number.
        port: u32,
        /// Bits per second it receives: what comes in from the far end. 0 stops it.
        in_bps: u64,
        /// Bits per second it sends.
        out_bps: u64,
    },
    /// A port runs at a speed, as its NIC tells: the core hears it at once. It prints what the port
    /// reports as JSON.
    Speed {
        /// The port, by its number on the box.
        port: u32,
        /// The speed it runs at, in Mbit/s. Left out, it has no link.
        speed: Option<u32>,
        /// The fastest speed both it and the far end advertise, in Mbit/s: they advertise every
        /// speed up to it. Left out, the NIC tells none, as a virtual one.
        #[arg(long, value_name = "MBPS")]
        can: Option<u32>,
        /// A port of the switch with this hardware address (one `snmp` runs) instead of the box's:
        /// its agent tells the speed from then on, and --can over MAU-MIB.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        on: Option<String>,
    },
    /// A port of the box carries traffic (#344): its byte counters rise by as much from now on, and
    /// the core tells the rate at its next readings. It prints the port as JSON.
    PortTraffic {
        /// The port, by its number on the box.
        port: u32,
        /// Bits per second it receives: what comes in from the far end. 0 stops it.
        in_bps: u64,
        /// Bits per second it sends.
        out_bps: u64,
    },
    /// A device uses the internet (#386): its byte counters rise by as much from now on, in the access
    /// group the core has it in, and the core tells the rate at its next readings. It prints the
    /// device as JSON.
    DeviceTraffic {
        /// The device, by its hardware address.
        hardware_address: String,
        /// Bits per second it receives from the internet: its download. 0 stops it.
        received_bps: u64,
        /// Bits per second it sends to the internet: its upload.
        sent_bps: u64,
    },
    /// A device receives this much from one server on the internet and sends this much to it, in bits
    /// per second, from now on (#390), on top of `device-traffic`: the core tells the site it is of once
    /// it counts the sites of the device's access group. It prints it as JSON.
    SiteTraffic {
        /// The device, by its hardware address.
        hardware_address: String,
        /// The server's name, such as `www.example.com`; an IPv4 address for one nobody can name.
        server: String,
        /// Bits per second it receives from it. 0 stops it.
        received_bps: u64,
        /// Bits per second it sends to it.
        sent_bps: u64,
    },
    /// What the speed tests measure from now on (#417), when someone runs one: 250 Mbit/s down, 100 up
    /// and 9 ms to the internet, and 940 both ways to a switch or an access point, unless told.
    SpeedTest {
        /// `internet`, or a switch's or an access point's hardware address.
        #[arg(value_name = "internet|HARDWARE_ADDRESS")]
        target: String,
        /// The download, in Mbit/s: toward the home, or from the box to the switch or access point.
        #[arg(required_unless_present = "fails")]
        down: Option<u32>,
        /// The upload, in Mbit/s.
        #[arg(required_unless_present = "fails")]
        up: Option<u32>,
        /// The delay to the internet, in milliseconds.
        #[arg(long, value_name = "MS", default_value_t = 9)]
        delay: u32,
        /// It fails instead, for why, as the HAL says it, its code first: "no_answer: nothing answers".
        #[arg(long, value_name = "WHY", conflicts_with_all = ["down", "up", "delay"])]
        fails: Option<String>,
    },
    /// A switch the box can't reach is plugged into a port, as one still set up for someone else's
    /// network: it has no address on the LAN, and the box hears it only by its LLDP and its frames
    /// tagged with a VLAN the port doesn't carry. It prints what the box heard as JSON.
    Unreachable {
        /// Its management's hardware address.
        hardware_address: String,
        /// The port of the box it is plugged into.
        #[arg(long)]
        port: u32,
        /// The VLAN its management asks for an address on, tagged, such as 10. Left out, it sends
        /// nothing tagged.
        #[arg(long)]
        vlan: Option<u16>,
        /// Its name, as its LLDP gives it.
        #[arg(long)]
        name: Option<String>,
        /// It speaks no LLDP: the box hears only its tagged frames (--vlan).
        #[arg(long)]
        no_lldp: bool,
    },
    /// A port of a switch (one `snmp` runs) is set to carry VLANs, as the owner sets one up by hand:
    /// from then on the switch tells its VLAN settings over Q-BRIDGE-MIB, every port not set as
    /// switches come (the LAN untagged, nothing else). It prints what the port is set to as JSON.
    Vlan {
        /// The switch's port.
        port: u32,
        /// The switch, by its hardware address.
        #[arg(long, value_name = "HARDWARE_ADDRESS")]
        on: String,
        /// The VLAN an untagged frame that arrives on it goes in: 1, the LAN, unless told.
        #[arg(long)]
        pvid: Option<u16>,
        /// The VLANs it carries tagged, such as 10,20,30,40: none unless told.
        #[arg(long, value_delimiter = ',', value_name = "VLANS")]
        tagged: Option<Vec<u16>>,
        /// The VLANs it carries untagged: its PVID unless told.
        #[arg(long, value_delimiter = ',', value_name = "VLANS")]
        untagged: Option<Vec<u16>>,
    },
    /// A switch or access point (one `snmp` runs) is set up with an SNMP community, as the owner
    /// sets one up by hand: from then on it answers that community, read-only unless --write, and
    /// no longer answers `public` unless --public. Until then it answers `public`, read-write, as
    /// many come. It prints what it is set up with as JSON.
    Community {
        /// The switch or access point, by its hardware address.
        hardware_address: String,
        /// The community it answers.
        community: String,
        /// The community can change its settings, as a read-write one.
        #[arg(long)]
        write: bool,
        /// It still answers `public`, read-write, as it came.
        #[arg(long)]
        public: bool,
    },
    /// A switch or access point (one `snmp` runs) has its management moved onto VLAN, as the owner
    /// does by its last step: from then on the HAL hears it answer on that VLAN. With no VLAN it is
    /// back on the LAN untagged, as switches come. It prints where its management is as JSON.
    Management {
        /// The switch or access point, by its hardware address.
        hardware_address: String,
        /// The VLAN its management is on, such as 99: the LAN untagged when left out.
        vlan: Option<u16>,
    },
    /// A disk is put in the box: an NVMe disk, in the next slot on the board, which the HAL lists while
    /// the box runs live (`run --live`). It prints the disk as JSON.
    Disk {
        /// Its model, as printed on it.
        model: String,
        /// Its size: bytes, or GB or TB as printed on disks (500GB, 1TB).
        size: String,
        /// Its serial number; one of the simulator's own unless given.
        #[arg(long)]
        serial: Option<String>,
    },
    /// The install stick is pulled, once an install made a disk ready: the box restarts from that
    /// disk, installed, no longer live.
    Stick { state: StickState },
    /// A USB stick holding one upgrade file is plugged into the box (in), or every such stick is
    /// pulled (out). The HAL lists each file, as the box takes it or with why not, until it is out.
    /// It prints the box's firmware as JSON.
    UpgradeStick {
        #[command(subcommand)]
        action: UpgradeStickAction,
    },
    /// The trial of the version the box runs ends: passed, the version is kept; failed, the box
    /// restarts, back on the version before it. Refused while no trial runs. It prints the box's
    /// firmware as JSON.
    Trial { outcome: TrialOutcome },
    /// The releases of Wrenway on offer, from the next time the core asks for the list.
    Release {
        #[command(subcommand)]
        action: ReleaseAction,
    },
    /// The firmware the makers of switches and access points have out (#416), from the next time the core
    /// looks: as one's sheet opens, or at night. And how the upgrades of one the simulator runs go.
    DeviceFirmware {
        #[command(subcommand)]
        action: DeviceFirmwareAction,
    },
    /// What is on offer of the example plugin, from the next time the core asks for the list: its versions
    /// up to 1.0.0 (as the simulator starts), 1.1.0 or 1.2.0, which never works; others, beside it one that
    /// takes 100 MiB of memory and one for a Raspberry Pi; family-filter, Family filter (HaGeZi) in its
    /// place, as a box runs it; newer-wrenway, versions for a newer Wrenway alone; withdrawn, another
    /// plugin took its place; or unreachable, no list.
    PluginList {
        #[arg(value_name = "VERSION|others|family-filter|newer-wrenway|withdrawn|unreachable")]
        listing: String,
    },
    /// How the example plugin does from now on, whichever version runs, started again to do so: it works,
    /// stops, hangs, or says hostile things; or as-packed, as each version's own file says. Or refused:
    /// the box takes none of its files, until told as-packed.
    Plugin { does: PluginDoes },
    /// The plugins' disk has this much free: under 64 MiB, the core stops the plugins.
    PluginRoom {
        #[arg(value_name = "MIB")]
        mib: u32,
    },
    /// The plugins may use this much memory together: one that doesn't fit doesn't run.
    PluginMemory {
        #[arg(value_name = "MIB")]
        mib: u32,
    },
    /// Print, as JSON, the desired state the core last handed each area (null: not yet), and what
    /// answers SNMP (`snmp`).
    Show,
    /// The HAL found an area changed behind its back, and put it back: the core hears the drift at
    /// once and logs it. Nothing else changes. It prints the drift as JSON.
    Drift {
        /// The area, by its hook's name (networks, reachability, internet_off, rate_limits, dhcp,
        /// radius), or standing for the HAL's standing rules.
        area: String,
        /// What changed, in the HAL's words, for the core's log.
        detail: String,
        /// The HAL couldn't put it back.
        #[arg(long)]
        unrepaired: bool,
    },
    /// The switch or access point at CLIENT asked the box's RADIUS server for HARDWARE_ADDRESS, and was
    /// answered, as when it authenticates a device by its hardware address (MAB): the core hears the
    /// request at once, and the switch does RADIUS from then on. Refused unless CLIENT is one of the
    /// RADIUS area's clients, which the box answers alone. It prints the request as JSON.
    Radius {
        /// The switch or access point, by the address it asks from (its `snmp` address).
        client: String,
        /// The hardware address it asked for.
        hardware_address: String,
        /// The port of the switch it heard the device on (`NAS-Port`).
        #[arg(long)]
        port: Option<u32>,
    },
    /// The box's clock, which runs on UTC. With TIME it jumps there and runs on, and the core hears
    /// it at once. With --since-boot the box booted that long ago, and the core hears that too. It
    /// prints the clock as JSON.
    Clock {
        /// Where the clock jumps to: RFC 3339 (2030-01-07T20:59:30Z, or with an offset), or a time
        /// without an offset, in UTC (2030-01-07T20:59:30).
        time: Option<String>,
        /// How long ago the box booted, from now on: 90s, 2m, 1h 5m or PT2M. It runs on from there.
        #[arg(long)]
        since_boot: Option<String>,
    },
}

/// What a device announces it is.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum AnnouncedAs {
    Tv,
    Speaker,
    Printer,
}

impl From<AnnouncedAs> for wrenway_hal::AnnouncedKind {
    fn from(kind: AnnouncedAs) -> Self {
        match kind {
            AnnouncedAs::Tv => Self::Tv,
            AnnouncedAs::Speaker => Self::Speaker,
            AnnouncedAs::Printer => Self::Printer,
        }
    }
}

/// What answers SNMP, by what it says of itself.
/// The box's own radio (`run --radio`).
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum RadioKind {
    None,
    Pair,
    OneNetwork,
    Unusable,
}

impl From<RadioKind> for world::Radio {
    fn from(kind: RadioKind) -> Self {
        match kind {
            RadioKind::None => world::Radio::None,
            RadioKind::Pair => world::Radio::Pair,
            RadioKind::OneNetwork => world::Radio::OneNetwork,
            RadioKind::Unusable => world::Radio::Unusable,
        }
    }
}

/// Why the box's card couldn't take its layout (`run --card`).
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum CardKind {
    TooSmall,
    Failed,
}

impl From<CardKind> for wrenway_hal::CardProblem {
    fn from(kind: CardKind) -> Self {
        match kind {
            CardKind::TooSmall => wrenway_hal::CardProblem::TooSmall,
            CardKind::Failed => wrenway_hal::CardProblem::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum SnmpKind {
    Switch,
    AccessPoint,
    Printer,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum StickState {
    Out,
}

#[derive(Debug, Subcommand)]
enum UpgradeStickAction {
    /// A stick holding one upgrade file is plugged in.
    In {
        /// The version the file holds, such as 1.2.0.
        version: String,
        /// Its name on the stick: wrenway-VERSION-sim.img.zst unless given.
        #[arg(long)]
        name: Option<String>,
        /// Why the box doesn't take it, whatever its version. A file of the version running is
        /// refused as running, an older one as older, by themselves.
        #[arg(long, value_enum)]
        refused: Option<RefusedKind>,
    },
    /// Every stick holding upgrade files is pulled.
    Out,
}

/// Why the box doesn't take an upgrade file (`upgrade-stick in --refused`).
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum RefusedKind {
    Unreadable,
    NotSigned,
    AnotherPlatform,
    AnotherProfile,
    AnotherLayout,
    Older,
    Running,
}

impl From<RefusedKind> for wrenway_hal::FileRefusal {
    fn from(kind: RefusedKind) -> Self {
        match kind {
            RefusedKind::Unreadable => wrenway_hal::FileRefusal::Unreadable,
            RefusedKind::NotSigned => wrenway_hal::FileRefusal::NotSigned,
            RefusedKind::AnotherPlatform => wrenway_hal::FileRefusal::AnotherPlatform,
            RefusedKind::AnotherProfile => wrenway_hal::FileRefusal::AnotherProfile,
            RefusedKind::AnotherLayout => wrenway_hal::FileRefusal::AnotherLayout,
            RefusedKind::Older => wrenway_hal::FileRefusal::Older,
            RefusedKind::Running => wrenway_hal::FileRefusal::Running,
        }
    }
}

#[derive(Debug, Subcommand)]
enum ReleaseAction {
    /// A version is published: 1.2.0 for a release, 1.2.0-nightly.3 or 1.2.0-canary.3 for those builds.
    Publish {
        version: String,
        /// When it was published (RFC 3339): now unless given.
        #[arg(long, value_name = "TIME")]
        published_at: Option<String>,
        /// Its file isn't the one the list names.
        #[arg(long)]
        damaged: bool,
    },
    /// A version is out of the list again.
    Withdraw { version: String },
    /// There is no list, until the next release is published.
    Unreachable,
}

#[derive(Debug, Subcommand)]
enum DeviceFirmwareAction {
    /// OpenWrt releases a version, such as 25.12.7.
    Openwrt {
        version: String,
        /// When it was published (RFC 3339): long ago unless given.
        #[arg(long, value_name = "TIME")]
        published_at: Option<String>,
    },
    /// Zyxel publishes a version, such as "V7.12(ACGE.1)", for a model.
    Zyxel {
        version: String,
        #[arg(long, default_value = "NWA50AX PRO")]
        model: String,
        /// The day it was published, as Zyxel's page writes it, such as "October 22, 2026".
        #[arg(long)]
        day: Option<String>,
    },
    /// How the upgrades of an OpenWrt switch or a Zyxel NWA go from now on.
    Goes {
        /// Its hardware address.
        hardware_address: String,
        /// well; refused, it doesn't take the image; back, it restarts on the version it had; or broken,
        /// it never answers again.
        #[arg(value_name = "well|refused|back|broken")]
        how: String,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum TrialOutcome {
    Passed,
    Failed,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum UpOrDown {
    Up,
    Down,
}

/// How the example plugin does.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum PluginDoes {
    Works,
    Stops,
    Hangs,
    Hostile,
    AsPacked,
    Refused,
}

/// `target/simulator-plugins` in the checkout this simulator was built from.
fn default_plugins() -> PathBuf {
    in_target("simulator-plugins")
}

/// `target/simulator-releases`, beside it.
fn default_releases() -> PathBuf {
    in_target("simulator-releases")
}

/// `target/simulator-device-firmware`, beside it.
fn default_device_firmware() -> PathBuf {
    in_target("simulator-device-firmware")
}

/// `target/simulator-name-lists`, beside it.
fn default_name_lists() -> PathBuf {
    in_target("simulator-name-lists")
}

fn in_target(folder: &str) -> PathBuf {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_dir.ancestors().nth(2).unwrap_or(crate_dir).join("target").join(folder)
}

/// Where the core serves HTTPS unless it is told otherwise.
fn default_core_https() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 8443))
}

/// The control socket unless told otherwise: `simulator.sock` beside the HAL's, or
/// `tcp:127.0.0.1:8442` on Windows.
fn default_control() -> Endpoint {
    Endpoint::development("simulator.sock", wrenway_varlink::DEVELOPMENT_CONTROL_PORT)
}

/// `02:00:00:00:00:23/5=-61`: a radio a device hears (`hears`).
fn heard_radio(told: &str) -> Result<control::devices::HeardRadio, String> {
    let parts = told.split_once('=').and_then(|(radio, signal)| Some((radio.split_once('/')?, signal)));
    let ((access_point, band), signal) = parts.ok_or("give ACCESS_POINT/BAND=DBM")?;
    let five_ghz = match band {
        "5" => true,
        "2.4" => false,
        _ => return Err("the band is 2.4 or 5".into()),
    };
    let signal_dbm = signal.parse().ok().filter(|dbm| (-110..0).contains(dbm)).ok_or("the signal is -110 to -1 dBm")?;
    Ok(control::devices::HeardRadio { access_point: access_point.into(), five_ghz, signal_dbm })
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a Tokio runtime");
    match runtime.block_on(run(cli)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wrenway-sim: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The box the simulator is, unless `run --box-id` names another.
const DEFAULT_BOX: &str = "5133a5f1b7e04c9e8d6f2a0c3b4e5d61";

async fn run(cli: Cli) -> Result<(), String> {
    let run = Command::Run {
        contract_version: CONTRACT_VERSION,
        core_https: default_core_https(),
        snmp_port: wrenway_snmp::DEVELOPMENT_PORT,
        switch_https_port: 1443,
        switch_http_port: 1080,
        access_point_ssh_port: 1022,
        since_boot: "1h".into(),
        box_id: DEFAULT_BOX.into(),
        live: false,
        card: None,
        ports: world::DEFAULT_PORTS,
        radio: RadioKind::None,
        firmware: env!("CARGO_PKG_VERSION").into(),
        plugins: default_plugins(),
        no_plugins: false,
        releases: default_releases(),
        device_firmware: default_device_firmware(),
        name_lists: default_name_lists(),
    };
    match cli.command.unwrap_or(run) {
        Command::Run {
            contract_version,
            core_https,
            snmp_port,
            switch_https_port,
            switch_http_port,
            access_point_ssh_port,
            since_boot,
            box_id,
            live,
            card,
            ports: box_ports,
            radio,
            firmware,
            plugins,
            no_plugins,
            releases,
            device_firmware,
            name_lists,
        } => {
            let since_boot = since_boot
                .parse::<jiff::SignedDuration>()
                .ok()
                .filter(|d| !d.is_negative())
                .ok_or_else(|| format!("--since-boot: not a duration: {since_boot}"))?;
            let says = Says {
                contract_version,
                box_id,
                live,
                card: card.map(Into::into),
                ports: box_ports,
                radio: radio.into(),
                firmware,
                plugins: (!no_plugins).then_some(plugins),
                releases,
                device_firmware,
                name_lists,
            };
            let ports = Ports {
                snmp: snmp_port,
                switch_https: switch_https_port,
                switch_http: switch_http_port,
                access_point_ssh: access_point_ssh_port,
            };
            serve(cli.socket, cli.control, says, core_https, ports, since_boot).await
        }
        Command::Snmp { kind, ip_address, hardware_address, name, model, port, on, signal, ports, uplink, no_lldp } => {
            let kind = match kind {
                SnmpKind::Switch => wrenway_snmp::Kind::Switch,
                SnmpKind::AccessPoint => wrenway_snmp::Kind::AccessPoint,
                SnmpKind::Printer => wrenway_snmp::Kind::Printer,
            }
            .name();
            let mut conn = control::connect(&cli.control).await?;
            let answered = conn
                .answer(
                    kind,
                    &ip_address,
                    &hardware_address,
                    &name,
                    &model,
                    port.filter(|_| on.is_none()),
                    on.as_deref(),
                    port.filter(|_| on.is_some()),
                    ports,
                    uplink,
                    Some(!no_lldp),
                    signal,
                )
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&answered.answering).expect("JSON"));
            Ok(())
        }
        Command::Gs1900 { ip_address, hardware_address, port, on, firmware } => {
            let mut conn = control::connect(&cli.control).await?;
            let answered = conn
                .gs1900(
                    &ip_address,
                    &hardware_address,
                    port.filter(|_| on.is_none()),
                    on.as_deref(),
                    port.filter(|_| on.is_some()),
                    firmware.as_deref(),
                )
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&answered.answering).expect("JSON"));
            Ok(())
        }
        Command::Gs108t { ip_address, hardware_address, port, on, ignore_station_once, hold_lease } => {
            let mut conn = control::connect(&cli.control).await?;
            let answered = conn
                .gs108t(
                    &ip_address,
                    &hardware_address,
                    port.filter(|_| on.is_none()),
                    on.as_deref(),
                    port.filter(|_| on.is_some()),
                    Some(ignore_station_once),
                    Some(hold_lease),
                )
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&answered.answering).expect("JSON"));
            Ok(())
        }
        Command::Openwrt { hardware_address, port, on, wifi_router } => {
            let mut conn = control::connect(&cli.control).await?;
            let plugged = conn
                .openwrt(
                    &hardware_address,
                    Some(wifi_router),
                    port.filter(|_| on.is_none()),
                    on.as_deref(),
                    port.filter(|_| on.is_some()),
                )
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&plugged).expect("JSON"));
            Ok(())
        }
        Command::ZyxelNwa { hardware_address, label, port, on } => {
            let mut conn = control::connect(&cli.control).await?;
            let plugged = conn
                .zyxel_nwa(
                    &hardware_address,
                    &label,
                    port.filter(|_| on.is_none()),
                    on.as_deref(),
                    port.filter(|_| on.is_some()),
                )
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&plugged).expect("JSON"));
            Ok(())
        }
        Command::ReleaseLease { hardware_address } => {
            let mut conn = control::connect(&cli.control).await?;
            let released = conn
                .release_lease(&hardware_address)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&released).expect("JSON"));
            Ok(())
        }
        Command::PowerCycle { hardware_address } => {
            let mut conn = control::connect(&cli.control).await?;
            let cycled =
                conn.power_cycle(&hardware_address).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&cycled).expect("JSON"));
            Ok(())
        }
        Command::Poe { hardware_address, port, class } => {
            let mut conn = control::connect(&cli.control).await?;
            let powered = conn
                .powered(&hardware_address, port, class)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&powered).expect("JSON"));
            Ok(())
        }
        Command::Traffic { hardware_address, port, in_bps, out_bps } => {
            let mut conn = control::connect(&cli.control).await?;
            let carried = conn
                .traffic(&hardware_address, port, in_bps, out_bps)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&carried).expect("JSON"));
            Ok(())
        }
        Command::Lease { hardware_address, hostname, port, on, signal, in_subnet, vendor_class, asks_for } => {
            let mut conn = control::connect(&cli.control).await?;
            let leased = conn
                .lease(
                    &hardware_address,
                    hostname.as_deref(),
                    port.filter(|_| on.is_none()),
                    on.as_deref(),
                    port.filter(|_| on.is_some()),
                    signal,
                    Some(in_subnet),
                    vendor_class.as_deref(),
                    asks_for.as_deref(),
                )
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&leased.lease).expect("JSON"));
            Ok(())
        }
        Command::Online { hardware_address, ip_address, port, on } => {
            let mut conn = control::connect(&cli.control).await?;
            let present = conn
                .online(
                    &hardware_address,
                    &ip_address,
                    port.filter(|_| on.is_none()),
                    on.as_deref(),
                    port.filter(|_| on.is_some()),
                )
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&present.presence).expect("JSON"));
            Ok(())
        }
        Command::Leave { hardware_address } => {
            let mut conn = control::connect(&cli.control).await?;
            let present =
                conn.leave(&hardware_address).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&present.presence).expect("JSON"));
            Ok(())
        }
        Command::Announce { hardware_address, name, kind } => {
            let mut conn = control::connect(&cli.control).await?;
            conn.announce(&hardware_address, &name, kind.map(Into::into))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            Ok(())
        }
        Command::Join { hardware_address } => {
            let mut conn = control::connect(&cli.control).await?;
            conn.join(&hardware_address).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
            Ok(())
        }
        Command::Hears { hardware_address, radios } => {
            let mut conn = control::connect(&cli.control).await?;
            let told = conn.hears(&hardware_address, &radios).await.map_err(|e| e.to_string())?;
            told.map_err(|e| format!("{e:?}"))
        }
        Command::Browse { hardware_address } => {
            let mut conn = control::connect(&cli.control).await?;
            let browsing =
                conn.browse(&hardware_address).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&browsing.browser).expect("JSON"));
            Ok(())
        }
        Command::LookUp { hardware_address, name } => {
            let mut conn = control::connect(&cli.control).await?;
            let answered = conn.look_up(&hardware_address, &name).await.map_err(|e| e.to_string())?;
            let answered = answered.map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&answered).expect("JSON"));
            Ok(())
        }
        Command::NameLists { made_up, unreachable } => {
            let mut conn = control::connect(&cli.control).await?;
            let said = if unreachable { conn.lose_lists().await } else { conn.publish_lists(made_up).await };
            println!("{}", said.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?.now);
            Ok(())
        }
        Command::Upstream { port, vlan: Some(vlan), server, .. } => {
            let mut conn = control::connect(&cli.control).await?;
            let on_vlans =
                conn.vlan_server(port, vlan, server).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&on_vlans.vlan_servers).expect("JSON"));
            Ok(())
        }
        Command::Upstream { port, internet, address, server, vlan: None } => {
            let mut conn = control::connect(&cli.control).await?;
            print_upstream(conn.upstream(port, Some(internet), address, server).await)
        }
        Command::Unplug { port } => {
            let mut conn = control::connect(&cli.control).await?;
            print_upstream(conn.unplug(port).await)
        }
        Command::Phone { name, shares, no_internet, at_home, receives, sends, unplug } => {
            let mut conn = control::connect(&cli.control).await?;
            let how = control::ports::PhoneNow { plugged_in: !unplug, shares, internet: !no_internet, at_home };
            let plugged = conn
                .phone(&name, how, receives, sends)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&plugged.phones).expect("JSON"));
            Ok(())
        }
        Command::Internet { port, state } => {
            let mut conn = control::connect(&cli.control).await?;
            print_upstream(conn.internet(port, matches!(state, UpOrDown::Up)).await)
        }
        Command::Speed { port, speed, can, on } => {
            let mut conn = control::connect(&cli.control).await?;
            let running = conn
                .speed(port, speed, can, on.as_deref())
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&running.port_speed).expect("JSON"));
            Ok(())
        }
        Command::PortTraffic { port, in_bps, out_bps } => {
            let mut conn = control::connect(&cli.control).await?;
            let carrying = conn
                .port_traffic(port, in_bps, out_bps)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&carrying).expect("JSON"));
            Ok(())
        }
        Command::DeviceTraffic { hardware_address, received_bps, sent_bps } => {
            let mut conn = control::connect(&cli.control).await?;
            let using = conn
                .device_traffic(&hardware_address, received_bps, sent_bps)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&using).expect("JSON"));
            Ok(())
        }
        Command::SiteTraffic { hardware_address, server, received_bps, sent_bps } => {
            let mut conn = control::connect(&cli.control).await?;
            let using = conn
                .site_traffic(&hardware_address, &server, received_bps, sent_bps)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&using).expect("JSON"));
            Ok(())
        }
        Command::Unreachable { hardware_address, port, vlan, name, no_lldp } => {
            let mut conn = control::connect(&cli.control).await?;
            let heard = conn
                .unreachable(port, &hardware_address, Some(!no_lldp), name.as_deref(), vlan)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&heard).expect("JSON"));
            Ok(())
        }
        Command::Vlan { port, on, pvid, tagged, untagged } => {
            let mut conn = control::connect(&cli.control).await?;
            let set = conn
                .vlan(&on, port, pvid, tagged, untagged)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&set).expect("JSON"));
            Ok(())
        }
        Command::Community { hardware_address, community, write, public } => {
            let mut conn = control::connect(&cli.control).await?;
            let set = conn
                .community(&hardware_address, &community, Some(write), Some(public))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&set).expect("JSON"));
            Ok(())
        }
        Command::Management { hardware_address, vlan } => {
            let mut conn = control::connect(&cli.control).await?;
            let set = conn
                .management(&hardware_address, vlan)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&set).expect("JSON"));
            Ok(())
        }
        Command::Disk { model, size, serial } => {
            let mut conn = control::connect(&cli.control).await?;
            let added = conn
                .add_disk(&model, &size, serial.as_deref())
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&added.disk).expect("JSON"));
            Ok(())
        }
        Command::Stick { state: StickState::Out } => {
            let mut conn = control::connect(&cli.control).await?;
            let pulled = conn.stick_out().await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({ "installed_on": pulled.installed_on }))
                    .expect("JSON")
            );
            Ok(())
        }
        Command::UpgradeStick { action } => {
            let mut conn = control::connect(&cli.control).await?;
            let told = match action {
                UpgradeStickAction::In { version, name, refused } => {
                    conn.plug_stick(&version, name.as_deref(), refused.map(Into::into)).await
                }
                UpgradeStickAction::Out => conn.unplug_sticks().await,
            };
            let told = told.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&told.firmware).expect("JSON"));
            Ok(())
        }
        Command::SpeedTest { target, down, up, delay, fails } => {
            let mut conn = control::connect(&cli.control).await?;
            let bits = |mbps: Option<u32>| u64::from(mbps.unwrap_or_default()) * 1_000_000;
            let set = match fails {
                Some(why) => conn.fails(&target, &why).await,
                None => conn.measures(&target, bits(down), bits(up), delay * 1000).await,
            };
            println!("{}", set.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?.target);
            Ok(())
        }
        Command::Trial { outcome } => {
            let mut conn = control::connect(&cli.control).await?;
            let passed = matches!(outcome, TrialOutcome::Passed);
            let told = conn.end_trial(passed).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&told.firmware).expect("JSON"));
            Ok(())
        }
        Command::Release { action } => {
            let mut conn = control::connect(&cli.control).await?;
            let told = match action {
                ReleaseAction::Publish { version, published_at, damaged } => {
                    conn.publish(&version, published_at.as_deref(), Some(damaged)).await
                }
                ReleaseAction::Withdraw { version } => conn.withdraw(&version).await,
                ReleaseAction::Unreachable => conn.go_away().await,
            };
            println!("{}", told.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?.now);
            Ok(())
        }
        Command::DeviceFirmware { action } => {
            let mut conn = control::connect(&cli.control).await?;
            let told = match action {
                DeviceFirmwareAction::Openwrt { version, published_at } => {
                    conn.publish_openwrt(&version, published_at.as_deref()).await
                }
                DeviceFirmwareAction::Zyxel { version, model, day } => {
                    conn.publish_zyxel(&model, &version, day.as_deref()).await
                }
                DeviceFirmwareAction::Goes { hardware_address, how } => conn.upgrades_go(&hardware_address, &how).await,
            };
            println!("{}", told.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?.now);
            Ok(())
        }
        Command::PluginList { listing } => {
            let mut conn = control::connect(&cli.control).await?;
            print_done(conn.list(&listing).await)
        }
        Command::Plugin { does } => {
            let mut conn = control::connect(&cli.control).await?;
            let program = match does {
                PluginDoes::Works => "works",
                PluginDoes::Stops => "stops",
                PluginDoes::Hangs => "hangs",
                PluginDoes::Hostile => "hostile",
                PluginDoes::Refused => return print_done(conn.refuse(Some(wrenway_hal::PluginRefusal::Damaged)).await),
                PluginDoes::AsPacked => {
                    print_done(conn.refuse(None).await)?;
                    return print_done(conn.behave(None).await);
                }
            };
            print_done(conn.behave(Some(program)).await)
        }
        Command::PluginRoom { mib } => {
            let mut conn = control::connect(&cli.control).await?;
            print_done(conn.room(mib).await)
        }
        Command::PluginMemory { mib } => {
            let mut conn = control::connect(&cli.control).await?;
            print_done(conn.memory(mib).await)
        }
        Command::Show => {
            let mut conn = control::connect(&cli.control).await?;
            let shown = conn.show().await.map_err(|e| e.to_string())?.map_err(|()| "show failed".to_string())?;
            // One object: each area, and what answers SNMP beside them.
            let mut printed = serde_json::to_value(&shown.areas).expect("JSON");
            printed["snmp"] = serde_json::to_value(&shown.snmp).expect("JSON");
            printed["reboots"] = shown.reboots.into();
            printed["bounced"] = serde_json::to_value(&shown.bounced).expect("JSON");
            printed["disconnected"] = serde_json::to_value(&shown.disconnected).expect("JSON");
            printed["dropped_from_wifi"] = serde_json::to_value(&shown.dropped_from_wifi).expect("JSON");
            printed["live"] = shown.live.into();
            printed["disks"] = serde_json::to_value(&shown.disks).expect("JSON");
            printed["installed_on"] = serde_json::to_value(&shown.installed_on).expect("JSON");
            printed["plugin_states"] = serde_json::to_value(&shown.plugin_states).expect("JSON");
            println!("{}", serde_json::to_string_pretty(&printed).expect("JSON"));
            Ok(())
        }
        Command::Drift { area, detail, unrepaired } => {
            let mut conn = control::connect(&cli.control).await?;
            let reported = conn
                .drift(&area, &detail, Some(!unrepaired))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&reported.drift).expect("JSON"));
            Ok(())
        }
        Command::Radius { client, hardware_address, port } => {
            let mut conn = control::connect(&cli.control).await?;
            let asked = conn
                .radius(&client, &hardware_address, port)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&asked.request).expect("JSON"));
            Ok(())
        }
        Command::Clock { time, since_boot } => {
            let mut conn = control::connect(&cli.control).await?;
            let read = conn
                .set(time.as_deref(), since_boot.as_deref())
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:?}"))?;
            println!("{}", serde_json::to_string_pretty(&read.clock).expect("JSON"));
            Ok(())
        }
    }
}

/// Prints what the simulator does with plugins from now on.
fn print_done(
    answer: zlink::Result<Result<control::plugins::Done, control::plugins::PluginsError>>,
) -> Result<(), String> {
    println!("{}", answer.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?.now);
    Ok(())
}

/// Prints what a port sees upstream now, as the simulator reported it, as JSON.
fn print_upstream(
    answer: zlink::Result<Result<control::ports::Reported, control::ports::PortsError>>,
) -> Result<(), String> {
    let reported = answer.map_err(|e| e.to_string())?.map_err(|e| format!("{e:?}"))?;
    println!("{}", serde_json::to_string_pretty(&reported.upstream).expect("JSON"));
    Ok(())
}

/// What the simulated box says of itself in its handshake.
struct Says {
    contract_version: u32,
    box_id: String,
    live: bool,
    /// Why its card couldn't take its layout.
    card: Option<wrenway_hal::CardProblem>,
    /// How many Ethernet ports it has.
    ports: u32,
    radio: world::Radio,
    /// The version it runs (`run --firmware`).
    firmware: String,
    /// Where its plugins are published (`run --plugins`); `None` on a box that takes none
    /// (`run --no-plugins`).
    plugins: Option<PathBuf>,
    /// Where the releases of Wrenway are published (`run --releases`).
    releases: PathBuf,
    /// Where the firmware of switches and access points is published (`run --device-firmware`).
    device_firmware: PathBuf,
    /// Where the lists of names are published (`run --name-lists`).
    name_lists: PathBuf,
}

/// The ports its switches answer on: SNMP, and their web UIs over HTTPS and HTTP.
struct Ports {
    snmp: u16,
    switch_https: u16,
    switch_http: u16,
    access_point_ssh: u16,
}

/// Serves the HAL's socket and the control socket until Ctrl-C or SIGTERM, or until the core turns
/// the box off.
async fn serve(
    socket: Endpoint,
    control: Endpoint,
    says: Says,
    core_https: SocketAddr,
    ports: Ports,
    since_boot: jiff::SignedDuration,
) -> Result<(), String> {
    let world = world::World::new(core_https, ports.snmp)
        .with_switch_web(ports.switch_https, ports.switch_http)
        .with_access_point_ssh(ports.access_point_ssh);
    let world = Arc::new(world);
    world.set_since_boot(since_boot);
    let Says {
        contract_version,
        box_id,
        live,
        card,
        ports: box_ports,
        radio,
        firmware,
        plugins,
        releases,
        device_firmware,
        name_lists,
    } = says;
    world.set_live(live);
    world.set_firmware(&firmware);
    world.set_ports(box_ports);
    world.set_radio(radio);
    // The core is told the folder itself.
    let plugins = plugins
        .map(|plugins| {
            let failed = |e: std::io::Error| format!("--plugins {}: {e}", plugins.display());
            std::fs::create_dir_all(&plugins).map_err(failed)?;
            let plugins = std::path::absolute(&plugins).map_err(failed)?;
            world.takes_plugins(&plugins).map_err(failed)?;
            Ok::<_, String>(plugins)
        })
        .transpose()?;
    let failed = |e: std::io::Error| format!("--releases {}: {e}", releases.display());
    let releases = std::path::absolute(&releases).map_err(failed)?;
    world.publishes_releases(&releases).map_err(failed)?;
    let failed = |e: std::io::Error| format!("--device-firmware {}: {e}", device_firmware.display());
    let device_firmware = std::path::absolute(&device_firmware).map_err(failed)?;
    world.publishes_device_firmware(&device_firmware).map_err(failed)?;
    let failed = |e: std::io::Error| format!("--name-lists {}: {e}", name_lists.display());
    let name_lists = std::path::absolute(&name_lists).map_err(failed)?;
    world.publishes_name_lists(&name_lists).map_err(failed)?;
    let hal: Arc<dyn Hal> =
        Arc::new(hal::SimHal { world: world.clone(), contract_version, box_id, card, plugins: plugins.is_some() });
    let hal_server = HalServer::bind(hal.clone(), &socket).await.map_err(|e| format!("{socket}: {e}"))?;
    // Where it listens, with the port it took for a TCP port 0: a restarted box listens there again.
    let socket = hal_server.endpoint().clone();
    let control_listener = control.bind().await.map_err(|e| format!("{control}: {e}"))?;
    println!("HAL socket: {socket}");
    println!("control socket: {}", control_listener.endpoint());
    match plugins {
        Some(plugins) => println!("plugins: start the core with --plugins-from {}", plugins.display()),
        None => println!("plugins: the box takes none"),
    }
    println!("releases: start the core with --releases-from {}", releases.display());
    println!("device firmware: start the core with --device-firmware-from {}", device_firmware.display());
    println!("lists of names: start the core with --name-lists-from {}", name_lists.display());
    let control_server = zlink::Server::new(control_listener, control::Control::new(world.clone()));

    // The box: its HAL serves until the core asks it to turn off. A restart closes the HAL's socket,
    // and every connection to it, and opens it again on a fresh HAL.
    let the_box = async {
        let mut server = hal_server;
        loop {
            let mut asked = world.power_asked();
            server.run_until(asked_of_the_power(&mut asked)).await.map_err(|e| e.to_string())?;
            if *asked.borrow() == world::Power::Off {
                println!("powered off");
                return Ok(());
            }
            world.booted();
            server = HalServer::bind(hal.clone(), &socket).await.map_err(|e| format!("{socket}: {e}"))?;
            println!("rebooted: HAL socket {socket}");
        }
    };

    // Everything runs on this one thread: a zlink server can't move between threads. So does the
    // alarm, which wakes the core when the clock reaches the time it asked for. A Unix socket's file
    // is removed as its server stops.
    tokio::select! {
        r = the_box => r,
        r = control_server.run() => r.map_err(|e| e.to_string()),
        () = world.run_alarm() => Ok(()),
        () = stopped() => Ok(()),
    }
}

/// Once the core asked to restart the box or turn it off, and the answer has had time to reach it.
async fn asked_of_the_power(asked: &mut tokio::sync::watch::Receiver<world::Power>) {
    while asked.changed().await.is_ok() {
        if *asked.borrow_and_update() != world::Power::On {
            break;
        }
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
}

/// Ctrl-C, or SIGTERM on Unix. (Windows has no SIGTERM: a program stopped there is ended at once,
/// which the core takes as a HAL that went away.)
async fn stopped() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("a SIGTERM handler");
        tokio::select! {
            _ = interrupt => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = interrupt.await;
}
