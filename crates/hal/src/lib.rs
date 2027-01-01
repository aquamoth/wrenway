//! The HAL contract: what the core and every HAL agree on. See `docs/design/hal.md`.
//!
//! - [`Hal`] is the contract as a Rust trait. The core calls it, and every HAL implements it.
//! - [`varlink`] carries it over the HAL's socket. [`varlink::VarlinkHal`] is the core's side: it
//!   implements [`Hal`] by calling the socket. [`varlink::HalServer`] is the HAL's side: it puts
//!   any [`Hal`] on the socket, which is how a HAL program such as the hardware simulator works.
//! - [`mock::MockHal`] (feature `mock`) implements [`Hal`] in-process for the core's unit tests,
//!   and records each call.
//!
//! **Adding an area** (networks, DHCP, …): a file of its own under `areas/` with the area's whole
//! desired state, one `apply_<area>` method on [`Hal`], its interface in `varlink/server/` and its
//! call in `varlink/client.rs`, and the mock's record of it. The core and the HAL ship together, so
//! the contract has one version, [`CONTRACT_VERSION`], checked once at the handshake; raise it when
//! a change would break a HAL built against the old contract.
//!
//! The fields of the types that cross the socket are commented with `//`, not `///`: zlink 0.9 puts
//! field doc comments where `varlinkctl introspect` can't parse the interface description.
//!
//! # Standing rules
//!
//! Every HAL keeps these, whatever the core hands it. They are no area: no call carries them, and
//! a HAL that breaks one breaks the contract all the same.
//!
//! - **The box's own traffic, and the replies to it, always pass**, whatever the reachability area
//!   says. The replies of switches and access points to the core's SNMP reads fall under this. The one
//!   exception is what a plugin sends to the box itself: only its DNS lookups pass.
//! - **Management means the core's served ports, 80 and 443**, a fixed fact: the reachability area
//!   says who on the LAN reaches them. The WAN side reaches none of them.
//! - **NAT, forwarding and the one default route go out the WAN port** the networks area names.
//!   A lease on any other port uses a routing table of its own, so it never carries the box's
//!   traffic.
//! - **The internet check's host is a constant of the HAL**: `github.com` for the alpha. The check
//!   runs over each lease, as [`Upstream`] reports it.
//! - **The speed test's server is a constant of the HAL too**: `speed.cloudflare.com`. It learns the
//!   household's public IP address, when a test ran and how fast the line is, and nothing else.
//! - **A resolver** on the LAN address, and on the appliance's address in each group subnet,
//!   forwards to the DNS servers the WAN lease names, and answers `router.home.arpa` and
//!   `wrenway.home.arpa` with the address it was asked at: the appliance's address in the asking
//!   device's own subnet. It answers the rest of `home.arpa` itself (no such name), and never asks
//!   upstream about it.
//! - **An mDNS responder** answers `router.local` and `wrenway.local` on the LAN and on each group
//!   VLAN, never on the WAN: each device from the appliance's address in the device's own subnet,
//!   with that address alone, since a device takes an mDNS answer only from an address in its own
//!   subnet. It also lists the web UI, as `Wrenway` (`_http._tcp`, port 80, and `_https._tcp`, port
//!   443, at `router.local`), to the devices of the groups with management, and to no others.
//! - **What devices announce of themselves** over mDNS, a name and what they are, is listened for on the
//!   same networks, and each is told
//!   with its device's hardware address ([`Announced`]). Whatever reads them has no privileges. A HAL
//!   that can't listen tells none, and devices keep the names they gave for their leases.
//! - **A group finds the devices of the groups it reaches** ([`Reachability`]), whatever subnet or VLAN
//!   they are on: the HAL passes mDNS and SSDP searches on to those groups, and what a group's
//!   devices tell on to the groups that reach it. No other group hears either.
//! - **RADIUS reaches the appliance from the LAN untagged** (UDP 1812), where the switches and access
//!   points are: the RADIUS server answers only the clients the RADIUS area names ([`Radius`]).
//! - **On a group VLAN, DNS to the appliance lands on its address there**, whichever of its
//!   addresses a device asked, so the resolver answers it as its group's.
//! - **Traffic between the LAN's subnets is routed** through the appliance, never redirected: the
//!   appliance sends no ICMP redirect that would have a device bypass it.
//! - **Presence counts only confirmed neighbours** ([`Presence`]), each with the IPv4 address it
//!   answered at: a hardware address the box only asked for, as a sweep of the subnet does, is
//!   never online.
//! - **Every port is listened on, from the HAL's start** ([`Heard`]): every hardware address a
//!   frame comes in from is reported, with the port it last came in on, before anything else on the
//!   box can drop it. So is the box's own radio, while it serves a Wi-Fi: a device on the box's own
//!   Wi-Fi is reported there, on no port.
//! - **The box's own Wi-Fi is part of the LAN, untagged**: its devices are known by their hardware
//!   addresses, as behind an unmanaged switch. Traffic between two of them passes the box, so the
//!   reachability area holds between them, and a black-holed address is dropped there both ways
//!   and taken off the Wi-Fi.
//! - **Each port says what it runs at** ([`PortSpeed`]): its speed, and the speeds it and the far
//!   end advertise where the NIC tells.
//! - **The clock tells how long ago the box booted** ([`ClockReading`]), by a clock no jump moves, and
//!   which boot it is.
//! - **Each hardware model has a port table**, which numbers its ports as printed on its case; the
//!   handshake names every port in it, plugged in or not. A USB NIC unplugged stays its port.
//! - **No more is observed than the contract carries**: a port's link shows only as its speed, and
//!   the clock says nothing of whether it is synced.
//! - **A phone plugged into the box is no port** ([`MobileConnections`]): it is told by its name and
//!   serial number, sharing its internet or not, and never joins the LAN.
//! - **The DHCP server may keep its own lease file on `/var`**, so leases outlive a reboot.
//! - **A plugin's files and what it keeps stay on `/var`** until the core has them erased ([`Plugins`])
//!   or a factory reset does.
//! - **No plugin runs that the core hasn't named since the box booted**, nor before the HAL has checked
//!   its files against their signed manifest.

pub mod areas;
mod error;
mod factory;
mod firmware;
mod install;
mod observation;
mod plugins;
pub mod restart;
mod speed;
mod time;
pub mod varlink;

#[cfg(feature = "mock")]
pub mod mock;

pub use areas::{
    AccessGroup, Alarm, Dhcp, DhcpGroup, DhcpReservation, GroupNetwork, GroupRateLimit, InternetOff, InternetOffGroup,
    NameAnswer, NameFilter, NameFilters, NameInstead, Networks, PluginRun, Plugins, Radius, RadiusDevice, RateLimits,
    Reachability, and_above, is_a_name,
};
pub use error::HalError;
pub use factory::{FactoryAnswer, Relay, probable_factory_address};
pub use firmware::{FileRefusal, Firmware, OtherSlot, OtherState, UpgradeFile, UpgradeProgress};
pub use install::{Disk, InstallPhase, InstallProgress, SMALLEST_DISK_BYTES, Transport};
pub use observation::{
    Announced, AnnouncedKind, DeviceCounters, DhcpClient, Drift, DroppedVlan, DroppedVlans, Heard, HeardAddress,
    HeldAddress, HeldAddresses, Lease, LldpCapability, LldpNeighbour, LldpNeighbours, MOBILE_FROM, MobileConnection,
    MobileConnections, Observation, PortCounters, PortSpeed, Presence, RadiusRequest, ServerCounters, Upstream,
    UpstreamLease, VlanServer, VlanServers, live_until_behind,
};
pub use plugins::{PluginActivity, PluginOnDisk, PluginRefusal, PluginState, PluginStates};
pub use speed::{SpeedPhase, SpeedProgress};
pub use time::{ClockReading, Time};

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use serde::{Deserialize, Serialize};

/// The one version of the contract. A core refuses a HAL whose handshake names another.
pub const CONTRACT_VERSION: u32 = 64;

/// What a HAL says about itself when the core connects: the contract it speaks, what it is, and the
/// box it runs on.
///
/// Fields added since the first contract have a default, so that the handshake of a HAL built
/// against an older contract still reads, and the core can refuse that HAL by its version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Handshake {
    // At least one local radio supports access point mode: it serves the setup Wi-Fi until Activate,
    // and the household's from then on.
    #[serde(default)]
    pub radio: bool,
    // The box has a Wi-Fi card, but none that serves a Wi-Fi (#504): it only joins others', or it doesn't
    // start. Never with `radio`.
    #[serde(default)]
    pub radio_unusable: bool,
    // That radio serves two networks at once, so the setup Wi-Fi is the Enhanced Open transition
    // pair. One that serves a single network serves the setup Wi-Fi as one open network.
    #[serde(default)]
    pub setup_radio: bool,
    // The household Wi-Fi on the box's own radio offers fast handover (802.11r). False on a radio
    // whose devices can't join while it is announced, which then serves plain WPA2.
    #[serde(default)]
    pub fast_handover: bool,
    // The box's own radio surveys its channels, so it picks its channel itself. One that doesn't
    // runs on a fixed channel.
    #[serde(default)]
    pub channel_survey: bool,
    // The version of this contract that the HAL was built against.
    pub contract_version: u32,
    // What the HAL is, for logs ("wrenway-simulator", a hardware model's HAL, …).
    pub product: String,
    // The box's Ethernet ports, by the numbers printed on it, lowest first. Any of them can be the
    // WAN.
    #[serde(default)]
    pub ports: Vec<u32>,
    // Which box this is, the same on every boot and every install on it, and on no other box: an id
    // of the HAL's own, derived from the box's firmware (its UUID), never the firmware's id
    // itself. A configuration file records it, so a restore can tell a file from another box.
    #[serde(default)]
    pub box_id: String,
    // The box's model, as a person reads it on the box: its maker and product name, as its firmware
    // says them ("Example Corp Example Box"); empty when nobody can tell. A configuration file
    // records it, so a restore from another box can say which box the file came from.
    #[serde(default)]
    pub model: String,
    // Whether the box runs live: from install media (the install stick), its state in memory, so
    // nothing it keeps outlives a power off. False on a box installed on its disk, and on a box
    // that lays out the disk it booted from itself (a Raspberry Pi's card): it never runs live.
    #[serde(default)]
    pub live: bool,
    // On a box that lays out the disk it booted from itself, at its first boot (a Raspberry Pi's
    // card, which is its drive): why it couldn't make its `/var` and its second slot there at this
    // boot, so nothing it keeps outlives a power off. None when it could, and on every other box.
    #[serde(default)]
    pub card: Option<CardProblem>,
    // Whether the box runs plugins. False on a small one (a home router's own hardware, #373): the
    // core then offers none, and never hands it the plugins area.
    #[serde(default)]
    pub plugins: bool,
}

/// Why the card a box runs from couldn't take its `/var` and its second slot at this boot. Nothing
/// was half made: the card holds what it was flashed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum CardProblem {
    // The card is too small for them.
    TooSmall,
    // Making them failed otherwise, or the card couldn't be found.
    Failed,
}

/// The HAL, as the core sees it and as every HAL implements it.
///
/// Every call is asynchronous and can fail on its own. Each `apply_*` call takes the *whole*
/// desired state of one area, never a list of changes, so a HAL converges to it and a rollback is
/// just an older state handed over again.
///
/// It is a trait with `async fn`s through the `async_trait` macro, so that the core can hold "some
/// HAL" (`Arc<dyn Hal>`) without knowing whether it is the mock in a test or a socket in a real run.
///
/// Besides its calls, every HAL keeps the [standing rules](crate#standing-rules).
#[async_trait]
pub trait Hal: Send + Sync {
    /// The first call when the core connects: the contract version and what the HAL is.
    async fn handshake(&self) -> Result<Handshake, HalError>;

    /// The clock: the time now. The box runs on UTC: the time zone is the core's, in its store. The
    /// core never reads the time from its own OS, only from here, so that tests can drive time, clock
    /// jumps included.
    async fn now(&self) -> Result<ClockReading, HalError>;

    /// The observation stream: first what the HAL knows now (the current leases, held, never
    /// `granted`, and what each port sees upstream), then each new thing it sees, as it happens. It
    /// ends when the HAL goes away, and when the observer fell behind and missed something
    /// ([`live_until_behind`]): either way the core observes again and hands every area over again.
    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError>;

    /// What the HAL has heard on the box's ports so far, as its latest `heard` observation says
    /// ([`Heard`]); nobody while it doesn't listen yet. The core asks it as it connects, before it
    /// hands any area: a core that starts again finds each switch where the HAL heard it, so the
    /// first networks area it hands keeps the trunks (#204).
    async fn heard_now(&self) -> Result<Heard, HalError>;

    /// A local radio serves setup until activation (no household credentials yet): the Enhanced Open
    /// pair on a radio that serves two networks at once, one open network on one that serves one.
    /// From then on the household's, with what the radio can do: a fixed channel without a channel
    /// survey, plain WPA2 without fast handover. The household's comes with the country the box is in,
    /// as two capital letters (ISO 3166-1), once the owner answered it: the radio follows that
    /// country's rules, and serves on 5 GHz where it has 5 GHz and the country allows its channels
    /// 36 to 48 without radar detection; without a country it stays on 2.4 GHz, on a channel every
    /// country allows. The setup Wi-Fi comes with none. Refused when the household's Wi-Fi doesn't come
    /// up, with what the radio refused, in its own words where it said any.
    ///
    /// With `on_screen`, the box's screen shows the Wi-Fi as a QR code that joins it, with its name:
    /// the household's, with its password, whatever serves it and whether or not the radio took it,
    /// so the core hands it on a box with no radio of its own too, for the screen alone, and the
    /// refusal that brings is no fault; the setup Wi-Fi's, open, while the radio serves it. Without,
    /// the screen shows neither.
    ///
    /// Without `on_router` the radio serves nothing (#504), and the household's Wi-Fi is for the screen
    /// alone, which is no fault. The setup Wi-Fi always comes with it.
    async fn apply_wifi(
        &self,
        _name: Option<String>,
        _password: Option<String>,
        _country: Option<String>,
        _on_screen: bool,
        _on_router: bool,
    ) -> Result<(), HalError> {
        Ok(())
    }

    /// Area: networks. Converge to this whole desired state.
    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError>;

    /// Area: reachability. Converge to this whole desired state.
    async fn apply_reachability(&self, desired: Reachability) -> Result<(), HalError>;

    /// Area: rate limits. Converge to this whole desired state.
    async fn apply_rate_limits(&self, desired: RateLimits) -> Result<(), HalError>;

    /// Area: DHCP. Converge to this whole desired state.
    async fn apply_dhcp(&self, desired: Dhcp) -> Result<(), HalError>;

    /// Drops the link of `port`, one of the ports the DHCP server serves, for 2 seconds, so that the
    /// one device cabled to it asks for an address again at once, as when its cable is pulled and
    /// plugged in again: the core asks it when that device moved to another access group. It answers
    /// once the link is down, and brings it up again by itself. Refused for a port the DHCP server
    /// doesn't serve, such as the WAN.
    async fn bounce_port(&self, port: u32) -> Result<(), HalError>;

    /// Each port's byte counters now (#344), lowest port first: every port of the box whose NIC is
    /// there, with a link or without; a port whose NIC is gone (a USB NIC unplugged) is left out.
    async fn port_counters(&self) -> Result<Vec<PortCounters>, HalError>;

    /// Area: counters. Each device's bytes to and from the internet since the box started (#384), by
    /// hardware address and then by the access group its traffic passed as: a device that moved to
    /// another group is there once for each, and a group that is gone is left out. Every device that used the internet since is there, one
    /// the core never named too. What the box routes between two groups and its own traffic with a
    /// device aren't counted. Refused until the reachability area has been handed.
    async fn device_counters(&self) -> Result<Vec<DeviceCounters>, HalError>;

    /// Area: counters. What each device of a group whose `sites` is on ([`AccessGroup::sites`]) carried
    /// to and from each server on the internet since this was last asked, or since the group's sites are
    /// counted: each device, group and server once, those that carried nothing left out. Each answer is told
    /// once: the HAL keeps nothing of it. The core asks once a minute while any group's sites are counted.
    /// A connection that was open before they were may be told by its server's address, or not at all.
    /// Refused until the reachability area has been handed.
    async fn server_counters(&self) -> Result<Vec<ServerCounters>, HalError>;

    /// Takes `hardware_address` off the box's own Wi-Fi, so that the device joins again and asks for
    /// an address again at once: the core asks it when a device there moved to another access group.
    /// It answers once the radio was told. Refused for a hardware address that isn't one, on a box
    /// with no radio of its own, and for a device that isn't on its Wi-Fi now.
    async fn drop_from_wifi(&self, hardware_address: String) -> Result<(), HalError>;

    /// Area: internet off. Converge to this whole desired state.
    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError>;

    /// Area: name filters. Converge to this whole desired state: it answers once the resolver answers by it
    /// and the firewall, once it was handed the reachability area, keeps the filtered groups to that
    /// resolver. Refused for a name or an address that isn't one, and when the resolver doesn't start with
    /// it: it then answers everyone as before the call.
    async fn apply_name_filters(&self, desired: NameFilters) -> Result<(), HalError>;

    /// Area: RADIUS. Converge to this whole desired state. The HAL reports each request it accepts on
    /// the observation stream.
    async fn apply_radius(&self, desired: Radius) -> Result<(), HalError>;

    /// Area: plugins. Converge to this whole desired state, beside the call: it answers once the area is
    /// taken, for unpacking and starting take their time, and what comes of it is told on the
    /// observation stream ([`PluginStates`]). No plugin holds up the HAL: one that can't be unpacked,
    /// checked or started is only told as refused or restarting, and one that was refused is tried again
    /// when the area comes with another number ([`Plugins::serial`]). Refused whole for an id or a version
    /// that isn't one, for a plugin that is named twice, and by a box that runs none
    /// ([`Handshake::plugins`]).
    async fn apply_plugins(&self, desired: Plugins) -> Result<(), HalError>;

    /// Writes all that the plugin `id` keeps into `file`, an empty file the core made, as a tar, for a
    /// backup. The plugin is held still meanwhile, so what is written is of one moment, and runs on after.
    /// The file stays empty for a plugin that keeps nothing. Answers once it is written.
    async fn save_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError>;

    /// Puts what [`Hal::save_plugin_data`] wrote into `file` in place of all that the plugin `id` keeps, on
    /// this box or another. The plugin is stopped first, and runs again once the area is next handed; its
    /// next version to run need not be here yet. Done again, as after a power cut, it comes to the same.
    async fn restore_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError>;

    /// Sends a RADIUS Disconnect-Request (RFC 5176) to the switch or access point at `client`, one of
    /// the RADIUS area's clients, on UDP port 3799: `Calling-Station-Id` names `hardware_address`
    /// (RFC 3580's spelling, `02-00-00-00-00-01`), signed with the area's secret. A switch then
    /// authenticates the device again, and the RADIUS server's answer puts it on its VLAN now; an
    /// access point disconnects it, and it rejoins. The core asks it when that device moved to
    /// another access group. It answers once the request is sent, not when the switch answers it:
    /// the HAL only logs what the switch answered. Refused for an address that isn't one of the
    /// RADIUS area's clients, or a hardware address that isn't one, and before the area is handed.
    async fn radius_disconnect(&self, client: String, hardware_address: String) -> Result<(), HalError>;

    /// The devices at a factory or fallback address: each that answered an ARP request for
    /// `address`, an IPv4 address, on the LAN untagged within about a second, by its hardware
    /// address, with the box's port it was heard on where the HAL can tell. Several fresh devices
    /// may all answer for the same address, eight at most counted. The HAL asks from a stack of its
    /// own, never the LAN's, which never holds an address in `address`'s subnet for it: nothing
    /// anyone on the LAN sees changes but the ARP exchange. The answers are the HAL's latest probe
    /// of `address`, which [`Hal::relay`] goes by. Refused unless `address` satisfies
    /// [`probable_factory_address`]: an RFC 1918 private host address (neither `.0` nor `.255` in
    /// its `/24`) outside every subnet the box serves on its LAN side, the LAN's or a group's, as
    /// the networks area last handed has them.
    async fn probe_factory(&self, address: String) -> Result<Vec<FactoryAnswer>, HalError>;

    /// A relay to `address:port` at `hardware_address` alone, over TCP: where the core connects
    /// ([`Relay`], [`Relay::endpoint`]) for a stream that reaches that device and no other at that
    /// address, from the same stack as [`Hal::probe_factory`]. It is no proxy into the network: it is
    /// refused unless `hardware_address` answered for `address` in the HAL's latest probe of it. A
    /// relay outlives the call: the HAL closes one that carried nothing for 10 minutes, and the same
    /// hardware address, address and port again give the same relay while it is open. What the core
    /// sends through it, TLS included, is the core's: the HAL only carries the bytes.
    async fn relay(&self, hardware_address: String, address: String, port: u16) -> Result<Relay, HalError>;

    /// The clock's alarm: when to wake the core next, with a clock reading on the observation
    /// stream. It replaces the alarm before it.
    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError>;

    /// The OS's part of a factory reset: erase what the OS keeps of the household, such as the DHCP
    /// server's leases and the logs, and forget the leases it knows. The core erases its own store and
    /// certificate, and then powers the box off ([`Hal::power_off`]). Calling it again does no harm.
    async fn factory_reset(&self) -> Result<(), HalError>;

    /// Turns the box off. It answers once the box has started going down, which stops the core too.
    async fn power_off(&self) -> Result<(), HalError>;

    /// Restarts the box. It answers once the box has started going down: the core stops with it, and
    /// the box starts again with everything it keeps.
    async fn reboot(&self) -> Result<(), HalError>;

    /// The disks of the box an install could use, with the facts the core names them by and decides
    /// by ([`Disk::can_take_an_install`]): every whole, writable disk, the one the box runs from among
    /// them (`boot`). A HAL that isn't live lists none, and so does one that can't tell which disk it
    /// runs from: it never guesses.
    async fn disks(&self) -> Result<Vec<Disk>, HalError>;

    /// Installs the system onto `disk` (a [`Disk::id`] from [`Hal::disks`]), erasing it whole, in the
    /// layout of ADR 0001: a fresh EFI system partition, slot A copied from the install media, an
    /// empty slot B and a fresh `/var`, every partition with a fresh id but slot A's. `carry` names
    /// the directory the core wrote its snapshot into: the HAL puts it at the same place on the new
    /// `/var`, so the installed core starts on it. It registers the disk in the firmware's boot menu.
    ///
    /// It streams its phases, in order, ending at [`InstallPhase::RemoveMedia`]: then the HAL waits
    /// for the install media to be pulled and restarts the box at once, from its disk, and the stream
    /// ends as the box goes down. A failure ends the stream with an error, and leaves the live box
    /// running. Refused unless the box runs live, and for a disk that can't take an install.
    async fn install(
        &self,
        disk: &str,
        carry: &str,
    ) -> Result<BoxStream<'static, Result<InstallPhase, HalError>>, HalError>;

    /// The box's system version and its upgrades now: what each slot holds, and the upgrade files on
    /// the USB sticks plugged in ([`Firmware`]). A HAL without upgrades says the box isn't upgradeable.
    async fn firmware(&self) -> Result<Firmware, HalError> {
        Ok(Firmware::default())
    }

    /// Writes the upgrade file `file` into the other slot, checked as it is written, and restarts the
    /// box into it once, on trial (`docs/design/upgrades.md`). `file` is an [`UpgradeFile::id`] from
    /// [`Hal::firmware`], or the absolute path of a file the core fetched to the box's disk, which the
    /// HAL checks as one on a stick, and leaves to the core to delete.
    /// It streams how much is written, and ends as the box restarts. A failure ends the stream with an
    /// error and leaves the box running as it was, the other slot empty. Refused for a file the box
    /// doesn't take, while the box runs a trial, and on a box that isn't upgradeable.
    async fn upgrade(&self, _file: &str) -> Result<BoxStream<'static, Result<UpgradeProgress, HalError>>, HalError> {
        Err(HalError::Failed("not_upgradeable: this box takes no upgrades".into()))
    }

    /// Goes back to the version the box ran before, with its configuration as it was then: the
    /// other slot's, while it is [`OtherState::Previous`]. On a box running a trial it is a restart,
    /// which falls back; otherwise the box restarts into the other slot on trial, as an upgrade does,
    /// without copying its configuration over. It answers once the box has started going down.
    /// Refused when there is no previous version.
    async fn go_back(&self) -> Result<(), HalError> {
        Err(HalError::Failed("no_previous: there is no previous version".into()))
    }

    /// Cancels the upgrade being written: it stops soon after, its stream ending with an error, and
    /// the box runs on as it was, the other slot empty, as after any failure. Refused once the new
    /// version is written whole, as the box restarts into it, and while no upgrade is written.
    async fn cancel_upgrade(&self) -> Result<(), HalError> {
        Err(HalError::Failed("not_writing: no upgrade is being written".into()))
    }

    /// Measures how fast the box reaches the internet over the WAN port (#417): the delay, then the
    /// download, then the upload, each about 8 seconds at most, against a server that is a constant of
    /// the HAL. It fills the line, so the core asks only when the owner did, one test at a time.
    ///
    /// It streams how fast it runs, at least once a second, and ends after the upload, or with an
    /// error; what a phase measured before stands. Dropping the stream stops the test, within a second
    /// or so. Refused without internet on the WAN (`no_internet`).
    async fn internet_speed(&self) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        Err(HalError::Failed("no_speed_test: this box measures no speed".into()))
    }

    /// Measures one direction between the box and the iperf3 server that a switch or an access point
    /// runs at `address`:`port` (#417): from it to the box with `upload`, from the box to it without, for
    /// about 5 seconds. The box is the client, so no port of it opens. It streams and stops as
    /// [`Hal::internet_speed`] does, and ends once the direction is measured. Refused for an address
    /// that isn't IPv4.
    async fn node_speed(
        &self,
        _address: &str,
        _port: u16,
        _upload: bool,
    ) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        Err(HalError::Failed("no_speed_test: this box measures no speed".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_handshake_of_a_hal_of_an_older_contract_still_reads_so_it_can_be_refused_by_its_version() {
        let first = serde_json::json!({ "contract_version": 2, "product": "an older HAL" });
        let before_the_setup_group =
            serde_json::json!({ "contract_version": 8, "product": "an older HAL", "ports": [1, 2] });

        let first: Handshake = serde_json::from_value(first).unwrap();
        let before_the_setup_group: Handshake = serde_json::from_value(before_the_setup_group).unwrap();

        assert_eq!((first.contract_version, first.ports), (2, vec![]));
        assert_eq!((before_the_setup_group.contract_version, before_the_setup_group.ports), (8, vec![1, 2]));
    }
}
