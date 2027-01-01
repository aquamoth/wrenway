//! The contract, as the Debian HAL answers it.
//!
//! It answers the handshake with its ports and the clock (the time now, and readings on the
//! observation stream when the alarm goes off or the clock jumps), reports what each port sees
//! upstream and whether the internet check passes over each lease, and each lease its DHCP server
//! hands out, and converges the networks area and the DHCP area (the DHCP area's ports form the LAN
//! bridge, which dnsmasq serves), the reachability and internet off areas, in the firewall they
//! share with the networks area, the rate limits area, and the RADIUS area (FreeRADIUS, which needs
//! no other area, and whose accepted requests it reports from the journal). Each group's internet
//! comes back on at its `until` by the HAL's own timer ([`DebianHal::keep_internet_off`]). Each area
//! has a module of its own, and its `apply_*` call here.
//!
//! It hears every hardware address a frame comes in from on its ports ([`DebianHal::hear`]), and
//! says how long ago the box booted with each clock reading.
//!
//! The resolver, a standing rule, follows the networks area (Unbound listens on the LAN address)
//! and the DNS servers the WAN lease names, which the HAL sees each time it looks upstream.
//!
//! A new LAN subnet takes the devices cabled to the box along: the call that moves the LAN under
//! dnsmasq ends by dropping the served ports' links for a moment ([`DebianHal::bounce`]). A device
//! that moved to another access group alone on a port has that port's link dropped at the core's
//! call ([`DebianHal::bounce_port`]).
//!
//! The ports are found again each time the HAL renders or looks upstream ([`DebianHal::ports`]):
//! the handshake names every port in the table, plugged in or not, and a NIC unplugged and plugged
//! in again (a USB NIC) is the same port. While it is gone, only what needs its device waits: its
//! place in the bridge, its black hole chains, its HTB when it is the WAN. When it is back, the new
//! link makes the drift loop read those back and put them in place.
//!
//! Its parts:
//!
//! - this module: the HAL, and the contract's calls, each handing its area to [`areas`];
//! - [`areas`]: what the core has handed this run, rendered together, and each part of the OS
//!   configuration ([`crate::drift::Part`], one per tool) converged once the areas it needs have
//!   been handed. An area is converged under one lock, so two calls never converge at once: each
//!   renders the whole desired state, converges, and reads the area back before it answers. The
//!   internet off area's own timer converges under it too ([`DebianHal::keep_internet_off`]);
//! - [`read_back`]: the drift loop ([`DebianHal::watch_drift`]), which reads every handed part
//!   back on its own, under the same lock, and puts back and reports what drifted;
//! - [`watch`]: what the HAL follows on its own: each port upstream, the probe, hearing, the
//!   leases, the neighbour table and the WAN lease's DNS servers;
//! - [`system`]: turning the box off or restarting it, and following an install;
//! - `plugins`: the plugins area, which a task of its own converges, without the areas' lock
//!   ([`DebianHal::keep_plugins`]) (Linux);
//! - `factory`: finding devices at a factory address from the probe namespace, and the core's
//!   relays to them (Linux).

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use futures_util::stream::BoxStream;
use tokio::sync::{Mutex, Notify};
use wrenway_hal::{
    Alarm, CONTRACT_VERSION, ClockReading, DeviceCounters, Dhcp, Disk, FactoryAnswer, Firmware, Hal, HalError,
    Handshake, InstallPhase, InternetOff, NameFilters, Networks, Observation, Plugins, PortCounters, Radius,
    RateLimits, Reachability, Relay, ServerCounters, SpeedProgress, UpgradeProgress,
};

use crate::{
    clock::Clock,
    drift::Part,
    firmware,
    hearing::Hearing,
    holding::Holding,
    install, interfaces,
    internet_off::Off,
    links,
    listening::Listening,
    observations::Observations,
    openwrt,
    phones::Phones,
    platform,
    ports::{Port, PortTable},
    power::{self, Power},
    probe::OnVlans,
    probe::{HardwareAddress, Heard},
    render,
    render::nftables::Family,
    tools, upstream,
};

pub(crate) use wifi::{RADIOS, UNIT as WIFI};

mod areas;
#[cfg(target_os = "linux")]
mod factory;
#[cfg(target_os = "linux")]
mod plugins;
mod read_back;
mod system;
#[cfg(test)]
mod tests;
mod watch;
mod wifi;

pub use areas::RETRY_EVERY;
use areas::{Areas, QUIET_FIRST, TRAFFIC, WITH_THE_NETWORKS};
use system::{follow_install, follow_upgrade, go_down, start_install, start_upgrade};

/// What the upgrade program last left for the HAL: the slots, and the files on the sticks still
/// plugged in.
fn firmware_now() -> Firmware {
    let read = |path: &str| std::fs::read(path).ok();
    firmware::view(
        read(firmware::SLOTS).and_then(|b| serde_json::from_slice(&b).ok()),
        read(firmware::FILES).and_then(|b| serde_json::from_slice(&b).ok()),
        |device| std::path::Path::new("/sys/class/block").join(device).exists(),
    )
}

/// What the HAL tells the core it is.
pub const PRODUCT: &str = "wrenway-debian-hal";

/// How often the HAL looks at what each port sees upstream.
pub const LOOK_UPSTREAM_EVERY: Duration = Duration::from_secs(1);

/// The Debian HAL. It holds no business logic, and keeps nothing between boots but the unpacked plugins
/// and their data (`plugins`).
pub struct DebianHal {
    /// The port table, fixed for the run.
    table: PortTable,
    /// Which box this is, as the handshake names it ([`crate::box_id`]); empty when nobody can tell.
    box_id: String,
    /// The box's model, as the handshake names it ([`crate::box_id::model`]); empty when nobody can tell.
    model: String,
    /// Where the HAL finds the interfaces on the box now: normally `/sys`.
    sysfs: PathBuf,
    /// The ports as the HAL last found them, each with the name its interface last had.
    ports: std::sync::Mutex<Vec<Port>>,
    /// What the last handshake told of the box's own radio, once there was one.
    told_radio: std::sync::Mutex<Option<wifi::Told>>,
    /// The phones plugged in, and what the core last said of them.
    phones: std::sync::Mutex<Phones>,
    asked_of_phones: std::sync::Mutex<AskedOfPhones>,
    /// The behaviour suite's stand-in for a phone ([`crate::phones::STAND_IN_VARIABLE`]).
    phone_stand_in: Option<String>,
    clock: Clock,
    areas: Arc<Mutex<Areas>>,
    observations: Arc<Observations>,
    /// The offers from another router that the probe heard on the ports it asks on.
    heard: std::sync::Mutex<Heard>,
    /// Which ports the HAL has listened on long enough, since their link came up.
    listening: std::sync::Mutex<Listening>,
    /// The addresses the HAL holds in another DHCP server's range, and what the DHCP area says of it
    /// (#318).
    holding: std::sync::Mutex<Holding>,
    /// The VLANs the probe listens on for another DHCP server, tagged, and whom it heard there (#319).
    on_vlans: std::sync::Mutex<OnVlans>,
    /// Every hardware address heard on the ports since the HAL started, kept here so that a hearing
    /// task started again after a panic goes on from it.
    hearing: std::sync::Mutex<Hearing>,
    /// Tells the probe to ask at once: the bridge may have changed, or a link came up.
    ask_now: Notify,
    /// Whether the LAN bridge reaches sshd too: the debug profile's ([`DebianHal::admitting_ssh`]).
    ssh: bool,
    /// Tells [`Self::keep_internet_off`] the core handed the internet off area again.
    internet_off_handed: Notify,
    /// Whether the box runs live, from the install stick ([`crate::live`]): fixed for the run, since
    /// the box decides it once, at boot.
    live: bool,
    /// Why the card the box runs from couldn't take its layout at this boot ([`crate::live`]).
    card: Option<wrenway_hal::CardProblem>,
    /// The HAL's own Unix socket, beside which its relays' sockets go; none when it listens on TCP.
    socket: Option<PathBuf>,
    /// The plugins area as the core last handed it; none before that, and once a factory reset takes it
    /// back.
    #[cfg(target_os = "linux")]
    plugins_handed: tokio::sync::watch::Sender<Option<crate::plugins::Wanted>>,
    /// What the HAL knows of the plugins.
    #[cfg(target_os = "linux")]
    plugins: std::sync::Mutex<crate::plugins::Now>,
    /// Held while the HAL stops, unpacks, erases or starts plugins.
    #[cfg(target_os = "linux")]
    plugins_at_work: Mutex<()>,
    /// Test-only timer overrides from the HAL's environment (never set in the shipped image).
    reachable_for_ms: Option<u32>,
    dhcp_t1_t2: Option<(u32, u32)>,
    /// What the devices carry with each server, in the groups whose sites are counted.
    #[cfg(target_os = "linux")]
    sites: crate::servers::follow::Counting,
    /// The probe namespace and the relays, from the first probe on.
    #[cfg(target_os = "linux")]
    factory: Arc<factory::Factory>,
}

/// What the networks area says of the phones: which get the internet check, the one in use among them.
#[derive(Debug, Default)]
struct AskedOfPhones {
    checked: BTreeSet<u32>,
}

impl From<&Networks> for AskedOfPhones {
    fn from(networks: &Networks) -> Self {
        let in_use = networks.wan.filter(|line| *line >= wrenway_hal::MOBILE_FROM);
        AskedOfPhones { checked: networks.checked.iter().copied().chain(in_use).collect() }
    }
}

impl DebianHal {
    /// The HAL of a box with the ports in `table`, whose interfaces it finds in `sysfs` (normally
    /// [`interfaces::SYSFS`]). Making it changes nothing on the box: the HAL waits for the core.
    pub fn new(table: PortTable, sysfs: impl Into<PathBuf>) -> Self {
        let sysfs = sysfs.into();
        let ports = table.resolve(&interfaces::found(&sysfs).unwrap_or_default());
        DebianHal {
            table,
            box_id: String::new(),
            model: String::new(),
            sysfs,
            ports: std::sync::Mutex::new(ports),
            told_radio: Default::default(),
            phones: std::sync::Mutex::default(),
            asked_of_phones: std::sync::Mutex::default(),
            phone_stand_in: None,
            clock: Clock::default(),
            areas: Arc::default(),
            observations: Arc::default(),
            heard: std::sync::Mutex::default(),
            listening: std::sync::Mutex::default(),
            holding: std::sync::Mutex::default(),
            on_vlans: std::sync::Mutex::default(),
            hearing: std::sync::Mutex::default(),
            ask_now: Notify::new(),
            ssh: false,
            internet_off_handed: Notify::new(),
            live: false,
            card: None,
            socket: None,
            #[cfg(target_os = "linux")]
            plugins_handed: Default::default(),
            #[cfg(target_os = "linux")]
            plugins: Default::default(),
            #[cfg(target_os = "linux")]
            plugins_at_work: Default::default(),
            reachable_for_ms: None,
            dhcp_t1_t2: None,
            #[cfg(target_os = "linux")]
            sites: Default::default(),
            #[cfg(target_os = "linux")]
            factory: Arc::default(),
        }
    }

    /// The same HAL, listening on the Unix socket `socket`, beside which its relays' sockets go.
    pub fn on_socket(self, socket: PathBuf) -> Self {
        DebianHal { socket: Some(socket), ..self }
    }

    /// The same HAL, naming the box `box_id` and its `model` in its handshake.
    pub fn on_box(self, box_id: String, model: String) -> Self {
        DebianHal { box_id, model, ..self }
    }

    /// The same HAL, letting the LAN bridge reach sshd too: the debug profile's, whose HAL is
    /// started with `--ssh`.
    pub fn admitting_ssh(self) -> Self {
        DebianHal { ssh: true, ..self }
    }

    /// The same HAL, saying in its handshake whether the box runs live ([`crate::live::of`]).
    pub fn running_live(self, live: bool) -> Self {
        DebianHal { live, ..self }
    }

    /// The same HAL, saying in its handshake why the card the box runs from couldn't take its
    /// layout ([`crate::live::of`]).
    pub fn with_card(self, card: Option<wrenway_hal::CardProblem>) -> Self {
        DebianHal { card, ..self }
    }

    /// The same HAL, with the LAN neighbour reachable time set to `ms` milliseconds instead of
    /// [`crate::presence::REACHABLE_FOR_MS`]. Used by the behaviour suite only.
    pub fn with_reachable_for_ms(self, ms: u32) -> Self {
        DebianHal { reachable_for_ms: Some(ms), ..self }
    }

    /// The same HAL, with DHCP options 58 (T1) and 59 (T2) set to `t1_t2` seconds when `Some`.
    /// Used by the behaviour suite only.
    pub fn with_dhcp_t1_t2(self, t1_t2: Option<(u32, u32)>) -> Self {
        DebianHal { dhcp_t1_t2: t1_t2, ..self }
    }

    /// The same HAL, taking an interface for a phone's ([`crate::phones::STAND_IN_VARIABLE`]).
    /// Used by the behaviour suite only.
    pub fn with_phone_stand_in(self, phone_stand_in: Option<String>) -> Self {
        DebianHal { phone_stand_in, ..self }
    }

    /// Every line the internet may come in on: the ports, and each phone plugged in since the HAL started
    /// ([`crate::phones`]). A phone is no port, so whatever is about the LAN side takes [`Self::ports`].
    pub fn lines(&self) -> Vec<Port> {
        let mut lines = self.ports();
        lines.extend(self.phones().lines());
        lines
    }

    /// Each port with the interface that is it now, found again each time: a NIC unplugged and
    /// plugged in again (a USB NIC) keeps its port, and the name its interface had. When the
    /// interfaces can't be listed, the ports stand as the HAL last found them.
    pub fn ports(&self) -> Vec<Port> {
        let mut last = self.ports.lock().unwrap_or_else(|p| p.into_inner());
        match interfaces::found(&self.sysfs) {
            Ok(found) => {
                let ports = self.table.resolve_after(&found, &last);
                for (before, now) in last.iter().zip(&ports) {
                    match (&before.interface, &now.interface) {
                        (Some(name), None) => tracing::info!("port {}: {name} is gone", now.number),
                        (None, Some(name)) => tracing::info!("port {}: {name} is there", now.number),
                        _ => {}
                    }
                }
                *last = ports;
            }
            Err(e) => tracing::warn!("can't list the network interfaces: {e}"),
        }
        last.clone()
    }

    /// Counts what the devices carry with each server, for as long as the HAL runs, in the groups whose
    /// sites the reachability area counts ([`crate::servers`]).
    #[cfg(target_os = "linux")]
    pub async fn count_sites(&self) {
        self.sites.run().await
    }

    /// Its clock, which the program runs on the box's timer ([`Clock::run`]).
    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    /// Logs what the HAL leaves as it is as it starts, until the core hands the networks area:
    /// networkd's files and the VLANs on the bridge's ports ([`left_alone`]).
    #[cfg(target_os = "linux")]
    pub async fn log_left_alone(&self) {
        let files = match tools::networkd_files() {
            Ok(files) => files,
            Err(e) => return tracing::warn!("can't read networkd's files as the HAL starts: {e}"),
        };
        let listing = tools::run("bridge", &["-j", "vlan", "show"]).await;
        // No bridge yet, at the first start since boot, lists nothing.
        let vlans = listing.and_then(|json| crate::readback::ip::bridge_vlans(&json)).unwrap_or_default();
        tracing::info!("{}", left_alone(&files, &vlans));
    }
}

/// What the HAL leaves as it is as it starts, until the core hands the networks area, as it logs it:
/// how many of networkd's `files` there are, and the VLANs besides the LAN's each of the bridge's
/// ports carries (its trunks), from `vlans` (`bridge -j vlan show`). With no file, nothing is set up
/// yet: the first start since boot.
pub fn left_alone(
    files: &std::collections::BTreeMap<String, String>,
    vlans: &std::collections::BTreeMap<String, Vec<crate::readback::ip::Membership>>,
) -> String {
    if files.is_empty() {
        return "nothing of networkd's is in place yet: the core's networks area sets it up".into();
    }
    let trunks: Vec<String> = vlans
        .iter()
        .filter(|(link, _)| link.as_str() != render::BRIDGE)
        .filter_map(|(link, carried)| {
            let tagged: Vec<String> = carried.iter().filter(|m| m.vlan != 1).map(|m| m.vlan.to_string()).collect();
            (!tagged.is_empty()).then(|| format!("{link} carries {}", tagged.join(", ")))
        })
        .collect();
    let trunks = match trunks.is_empty() {
        true => "no port carries a group VLAN".to_string(),
        false => trunks.join("; "),
    };
    format!(
        "until the core hands the networks area, networkd's {} files and the VLANs on the bridge's ports stay as \
         they are: {trunks}",
        files.len()
    )
}

/// The addresses in the black hole `now` that weren't `before`, as `iw` names them.
fn newly_black_holed(before: &[String], now: &[String]) -> BTreeSet<String> {
    let addresses = |list: &[String]| -> BTreeSet<String> { list.iter().map(|a| a.to_ascii_lowercase()).collect() };
    addresses(now).difference(&addresses(before)).cloned().collect()
}

/// A convergence that failed, logged.
fn failed(e: String) -> HalError {
    tracing::error!("{e}");
    HalError::Failed(e)
}

/// Refuses what is about plugins on a box that runs none.
fn no_plugins_here() -> Result<(), HalError> {
    match crate::plugins::run_here() {
        true => Ok(()),
        false => Err(HalError::Failed("no_plugins: this box runs no plugins".into())),
    }
}

#[async_trait]
impl Hal for DebianHal {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        let radio = wifi::told(&self.sysfs).await;
        *self.told_radio.lock().unwrap_or_else(|p| p.into_inner()) = Some(radio);
        Ok(Handshake {
            radio: radio.radio,
            radio_unusable: radio.unusable,
            setup_radio: radio.pair,
            fast_handover: radio.fast_handover,
            channel_survey: radio.survey,
            contract_version: CONTRACT_VERSION,
            product: PRODUCT.into(),
            ports: self.table.numbers(),
            box_id: self.box_id.clone(),
            model: self.model.clone(),
            live: self.live,
            card: self.card,
            plugins: crate::plugins::run_here(),
        })
    }

    async fn now(&self) -> Result<ClockReading, HalError> {
        Ok(self.clock.now())
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        // The clock's readings are about their moment, so a new observer hears only those after it.
        // The stream stays open until the HAL goes away, or the core falls behind.
        Ok(self.observations.observe(self.clock.readings()).await)
    }

    async fn heard_now(&self) -> Result<wrenway_hal::Heard, HalError> {
        Ok(self.observations.heard_so_far())
    }

    /// Brings the box's own Wi-Fi to the network asked, and the screen to show it or not, then
    /// converges the firewall again: the black hole hooks each interface the radio has now.
    async fn apply_wifi(
        &self,
        name: Option<String>,
        password: Option<String>,
        country: Option<String>,
        on_screen: bool,
        on_router: bool,
    ) -> Result<(), HalError> {
        wifi::apply(&self.sysfs, name.as_deref(), password.as_deref(), country.as_deref(), on_screen, on_router)
            .await
            .map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        self.converge(&mut areas, &[Part::Firewall]).await
    }

    /// Each port's byte counters, and each phone's, from its NIC's kernel statistics: one whose NIC is gone
    /// has none.
    async fn port_counters(&self) -> Result<Vec<PortCounters>, HalError> {
        let counted = |port: &Port| {
            let cable = interfaces::under(&self.sysfs, port.interface.as_ref()?);
            let (received_bytes, sent_bytes) = interfaces::counters(&self.sysfs, &cable)?;
            Some(PortCounters { port: port.number, received_bytes, sent_bytes })
        };
        Ok(self.lines().iter().filter_map(counted).collect())
    }

    /// Each device's byte counts, from the sets the firewall counts them in ([`render::counters`]).
    /// The reachability area names the groups their marks are read by.
    async fn device_counters(&self) -> Result<Vec<DeviceCounters>, HalError> {
        let areas = self.areas.lock().await;
        let Some(reachability) = &areas.reachability else {
            return Err(HalError::Failed("the reachability area hasn't been handed yet".into()));
        };
        let up = tools::nft_set(Family::Inet, render::counters::UP).await.map_err(HalError::Failed)?;
        let down = tools::nft_set(Family::Bridge, render::counters::DOWN).await.map_err(HalError::Failed)?;
        let groups = reachability.groups.iter().map(|g| g.id.as_str());
        render::counters::devices(&up, &down, groups).map_err(HalError::Failed)
    }

    /// What each device carried with each server since this was last asked, in the groups whose sites the
    /// reachability area counts ([`crate::servers`]).
    async fn server_counters(&self) -> Result<Vec<ServerCounters>, HalError> {
        if self.areas.lock().await.reachability.is_none() {
            return Err(HalError::Failed("the reachability area hasn't been handed yet".into()));
        }
        #[cfg(target_os = "linux")]
        return self.sites.carried().await.map_err(HalError::Failed);
        #[cfg(not(target_os = "linux"))]
        Ok(Vec::new())
    }

    /// Takes a device off the box's own Wi-Fi, so that it joins again.
    async fn drop_from_wifi(&self, hardware_address: String) -> Result<(), HalError> {
        let address: HardwareAddress = hardware_address
            .parse()
            .map_err(|_| HalError::Failed(format!("{hardware_address:?} isn't a hardware address")))?;
        if crate::interfaces::radio(&self.sysfs).is_empty() {
            return Err(HalError::Failed("this box has no radio of its own".into()));
        }
        match wifi::drop_station(&self.sysfs, &address.to_string()).await {
            true => Ok(()),
            false => Err(HalError::Failed(format!("{address} isn't on the box's Wi-Fi"))),
        }
    }

    /// Converges the networks area, then the DHCP server, the firewall and the shaping as far as
    /// the areas they wait for have been handed, and the resolver. A LAN the HAL can't carry is
    /// refused, and the last networks area stands: an address that isn't an IPv4 address, a prefix
    /// length out of range, group subnets that overlap, or a group VLAN out of range or two groups'.
    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError> {
        render::group_vlans(&desired).map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        *self.asked_of_phones() = AskedOfPhones::from(&desired);
        let Areas { networks, changeover, .. } = &mut *areas;
        changeover.handed(networks.as_ref(), &desired, Instant::now());
        *networks = Some(desired);
        self.converge(&mut areas, &WITH_THE_NETWORKS).await?;
        // The resolver follows the LAN address, and the DNS servers the WAN lease names now.
        if let Ok(links) = links::list().await {
            let wan = areas.networks.as_ref().and_then(|n| n.wan);
            areas.forwarders = upstream::wan_dns(&self.lines(), wan, &links);
        }
        self.converge_resolver(&mut areas).await?;
        self.bounce(&mut areas).await;
        Ok(())
    }

    /// Converges the firewall: who reaches what, the pause, the black hole, and the captive groups'
    /// redirects to the resolver's captive listener and the doorway. It waits for the networks area,
    /// changing nothing before it. A state the firewall can't carry is refused, and the last one
    /// stands: an address that isn't one, or is in two groups. Activate is one such call, and one
    /// convergence: the rules are loaded again in one transaction, with no restart of anything.
    /// A device this call puts in the black hole is then taken off the box's own Wi-Fi, if it is on
    /// it.
    async fn apply_reachability(&self, desired: Reachability) -> Result<(), HalError> {
        render::nftables::ruleset(None::<&str>, &Default::default(), &desired).map_err(HalError::Failed)?;
        render::black_hole::table(&Default::default(), &desired.black_hole, &Default::default())
            .map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        let before = areas.reachability.as_ref().map(|r| r.black_hole.clone()).unwrap_or_default();
        let newly = newly_black_holed(&before, &desired.black_hole);
        #[cfg(target_os = "linux")]
        self.sites.of(render::servers::counted(&desired));
        areas.reachability = Some(desired);
        self.converge(&mut areas, &TRAFFIC).await?;
        for address in newly {
            wifi::drop_station(&self.sysfs, &address).await;
        }
        self.converge_discovery(&mut areas).await
    }

    /// Converges the shaping (each throttled device's class on the LAN bridge and the WAN port) and
    /// the firewall's maps that sort its traffic into them. It waits for the networks area, and the
    /// maps for the reachability area, changing nothing before them. A state the HAL can't carry is
    /// refused, and the last one stands: an address that isn't one, a device in two throttled
    /// groups, or a limit of 0.
    async fn apply_rate_limits(&self, desired: RateLimits) -> Result<(), HalError> {
        render::rate_limits::throttled(&desired).map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        areas.rate_limits = Some(desired);
        self.converge(&mut areas, &TRAFFIC).await
    }

    /// The DHCP area's ports form the LAN bridge, and dnsmasq serves the bridge from the rest of the
    /// LAN subnet. Both wait for the networks area, which holds the subnet.
    ///
    /// Before Activate, once another DHCP server is heard on a port the area serves, the box answers
    /// nobody on the LAN untagged (#318): dnsmasq is quieted and that server's answers blocked first,
    /// and only then does the port join the bridge, so that the two never serve one network. Once one
    /// is heard on a VLAN the box uses (#319), it answers nobody at all, dnsmasq quieted first too. The
    /// probe listens on the VLANs the area lists, at once.
    async fn apply_dhcp(&self, desired: Dhcp) -> Result<(), HalError> {
        render::dnsmasq::Leases::of(&desired).map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        let quiet = render::dnsmasq::Quiet::of(&desired);
        let quiets = quiet != areas.dhcp.as_ref().map(render::dnsmasq::Quiet::of).unwrap_or_default()
            && quiet != render::dnsmasq::Quiet::No;
        self.holding().handed(&desired.hold_addresses, quiet != render::dnsmasq::Quiet::No);
        if self.on_vlans().handed(&desired.listen_vlans) {
            self.ask_now.notify_one();
        }
        areas.dhcp = Some(desired);
        if quiets {
            self.converge(&mut areas, &QUIET_FIRST).await?;
        }
        self.converge(&mut areas, &WITH_THE_NETWORKS).await?;
        self.bounce(&mut areas).await;
        Ok(())
    }

    /// Drops the link of a served port for 2 seconds ([`DebianHal::bounce_port`]), answering once it
    /// is down.
    async fn bounce_port(&self, port: u32) -> Result<(), HalError> {
        DebianHal::bounce_port(self, port).await
    }

    /// Turns the internet of each group listed off, and of every other group on, in the firewall it
    /// shares with the reachability area, open connections included: the connections a group's
    /// devices opened carry its mark. A group whose `until` has come is on at once, and each other
    /// group's comes back on at its `until` by the HAL's own timer. Waits, like the reachability
    /// area, for the networks and reachability areas, changing nothing before them. A group named
    /// twice is refused, and the last state stands.
    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError> {
        let off = Off::handed(&desired, self.clock.now().now.0).map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        areas.internet_off = Some(off);
        self.internet_off_handed.notify_one();
        self.converge(&mut areas, &TRAFFIC).await
    }

    /// Has Unbound answer each filtered group by its filters, on a listener of its own, and the firewall send
    /// the group's DNS there and refuse it other resolvers ([`render::name_filters`]). The resolver waits
    /// for the networks area and the firewall for the reachability area, as ever.
    async fn apply_name_filters(&self, desired: NameFilters) -> Result<(), HalError> {
        self.filter_names(desired).await
    }

    /// Converges FreeRADIUS: its clients and their secret, and the VLAN for each hardware address. It
    /// waits for no other area. A state FreeRADIUS can't carry is refused, and the last one stands: a
    /// client that isn't an IPv4 address, a hardware address that isn't one or is listed twice, a VLAN
    /// out of range, or a secret it can't read back as written.
    async fn apply_radius(&self, desired: Radius) -> Result<(), HalError> {
        render::radius::render(&desired).map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        areas.radius = Some(desired);
        self.converge_radius(&mut areas).await
    }

    /// Hands the area to the plugins' own task ([`DebianHal::keep_plugins`]) and answers at once: what
    /// comes of each plugin is on the observation stream. An id or a version that isn't one, a plugin
    /// named twice, and a file without an absolute path are refused, and the last area stands.
    async fn apply_plugins(&self, desired: Plugins) -> Result<(), HalError> {
        no_plugins_here()?;
        let wanted = crate::plugins::Wanted::of(&desired).map_err(HalError::Failed)?;
        #[cfg(target_os = "linux")]
        self.plugins_handed.send_replace(Some(wanted));
        #[cfg(not(target_os = "linux"))]
        drop(wanted);
        Ok(())
    }

    /// As [`DebianHal::save_data`] does it.
    async fn save_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        no_plugins_here()?;
        #[cfg(target_os = "linux")]
        return self.save_data(id, file).await;
        #[cfg(not(target_os = "linux"))]
        Err(HalError::Failed(format!("can't save {id} to {file}: the Debian HAL runs on Linux only")))
    }

    /// As [`DebianHal::restore_data`] does it.
    async fn restore_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        no_plugins_here()?;
        #[cfg(target_os = "linux")]
        return self.restore_data(id, file).await;
        #[cfg(not(target_os = "linux"))]
        Err(HalError::Failed(format!("can't restore {id} from {file}: the Debian HAL runs on Linux only")))
    }

    /// Sends a RADIUS Disconnect with `radclient` ([`DebianHal::radius_disconnect`]), answering once
    /// it is sent.
    async fn radius_disconnect(&self, client: String, hardware_address: String) -> Result<(), HalError> {
        DebianHal::radius_disconnect(self, &client, &hardware_address).await
    }

    /// ARPs `address` from the probe namespace, made at the first probe ([`crate::factory`]).
    async fn probe_factory(&self, address: String) -> Result<Vec<FactoryAnswer>, HalError> {
        #[cfg(target_os = "linux")]
        return self.probe_factory_at(&address).await;
        #[cfg(not(target_os = "linux"))]
        Err(HalError::Failed(format!("can't probe {address}: the Debian HAL runs on Linux only")))
    }

    /// A Unix socket beside the HAL's own, relaying into the probe namespace ([`crate::factory`]).
    async fn relay(&self, hardware_address: String, address: String, port: u16) -> Result<Relay, HalError> {
        #[cfg(target_os = "linux")]
        return self.relay_to(&hardware_address, &address, port).await;
        #[cfg(not(target_os = "linux"))]
        Err(HalError::Failed(format!("can't relay to {address}:{port} at {hardware_address}: Linux only")))
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        self.clock.set_alarm(desired);
        Ok(())
    }

    /// Erases the DHCP server's leases and the journal (the image's unit does), and forgets the
    /// leases it knows, so a core that connects later hears none.
    async fn factory_reset(&self) -> Result<(), HalError> {
        if platform::openwrt() {
            openwrt::power::factory_reset().await.map_err(failed)?;
        } else {
            let args = power::factory_reset();
            let reset = tools::run("systemctl", &args);
            #[cfg(target_os = "linux")]
            let reset = self.without_plugins(reset);
            reset.await.map_err(failed)?;
        }
        self.observations.leases_in_file(vec![]);
        tracing::info!("factory reset: the leases and the journal are erased");
        Ok(())
    }

    async fn power_off(&self) -> Result<(), HalError> {
        tracing::info!("powering off, as the core asked");
        go_down(Power::Off).await
    }

    async fn reboot(&self) -> Result<(), HalError> {
        tracing::info!("rebooting, as the core asked");
        go_down(Power::Reboot).await
    }

    /// The box's disks, while it runs live from the stick ([`crate::disks`]); none when it doesn't.
    async fn disks(&self) -> Result<Vec<Disk>, HalError> {
        if !self.live {
            return Ok(vec![]);
        }
        tools::disks().await.map_err(failed)
    }

    /// Starts the image's install unit through PID 1 ([`crate::install`]) and follows its status.
    async fn install(
        &self,
        disk: &str,
        carry: &str,
    ) -> Result<BoxStream<'static, Result<InstallPhase, HalError>>, HalError> {
        if !self.live {
            return Err(failed("not_live: the box doesn't run live from the install stick".into()));
        }
        let disks = tools::disks().await.map_err(failed)?;
        if !disks.iter().any(|d| d.id == disk && d.can_take_an_install()) {
            return Err(failed(format!("no_such_disk: no disk {disk:?} can take an install")));
        }
        let request = install::Request { disk: disk.to_owned(), carry: carry.to_owned() };
        let json = serde_json::to_string(&request).map_err(|e| failed(e.to_string()))?;
        std::fs::write(install::REQUEST, json).map_err(|e| failed(format!("{}: {e}", install::REQUEST)))?;
        let (before, _, _) = tools::unit_state(install::UNIT).await.map_err(failed)?;
        start_install().await?;
        tracing::warn!("installing onto {disk}, as the core asked");
        Ok(follow_install(before))
    }

    /// The slots and the upgrade files, as the upgrade program last left them ([`crate::firmware`]).
    async fn firmware(&self) -> Result<Firmware, HalError> {
        Ok(firmware_now())
    }

    /// Starts the image's upgrade unit through PID 1 with the file to write, and follows its status.
    async fn upgrade(&self, file: &str) -> Result<BoxStream<'static, Result<UpgradeProgress, HalError>>, HalError> {
        if let Some(why) = firmware::refuse_upgrade(&firmware_now(), file) {
            return Err(failed(why));
        }
        let before = start_upgrade(&firmware::Request::Upgrade { file: file.to_owned() }).await?;
        tracing::warn!("upgrading from {file}, as the core asked");
        Ok(follow_upgrade(before))
    }

    /// Asks the upgrade program to stop, while it writes.
    async fn cancel_upgrade(&self) -> Result<(), HalError> {
        system::cancel_upgrade().await
    }

    /// Starts the image's upgrade unit through PID 1 to go back, and answers once it has asked the
    /// box to restart.
    async fn go_back(&self) -> Result<(), HalError> {
        if let Some(why) = firmware::refuse_going_back(&firmware_now()) {
            return Err(failed(why));
        }
        let before = start_upgrade(&firmware::Request::Back).await?;
        tracing::warn!("going back to the previous version, as the core asked");
        use futures_util::StreamExt;
        let mut following = follow_upgrade(before);
        loop {
            match tokio::time::timeout(Duration::from_secs(60), following.next()).await {
                Ok(Some(Ok(_))) => continue,
                Ok(Some(Err(e))) => return Err(e),
                Ok(None) => return Ok(()),
                Err(_) => return Err(failed("going back took too long".into())),
            }
        }
    }
    /// Measures the internet over the lease on the line in use ([`crate::speed`]).
    async fn internet_speed(&self) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        let wan = self.areas.lock().await.networks.as_ref().and_then(|n| n.wan);
        let links = links::list().await.map_err(failed)?;
        let held = upstream::held(&self.lines(), &links).into_iter().find(|h| Some(h.port) == wan);
        let held = held.ok_or_else(|| HalError::Failed("no_internet: the line in use has no address".into()))?;
        tracing::info!("measuring the internet over line {}, as the core asked", held.port);
        #[cfg(target_os = "linux")]
        return Ok(crate::speed::internet(held.interface, held.dns));
        #[cfg(not(target_os = "linux"))]
        Err(HalError::Failed("no_speed_test: the Debian HAL measures speed on Linux only".into()))
    }

    /// Measures one direction with `iperf3`, to a node that serves one ([`crate::speed`]).
    async fn node_speed(
        &self,
        address: &str,
        port: u16,
        upload: bool,
    ) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        let at: std::net::Ipv4Addr =
            address.parse().map_err(|_| HalError::Failed(format!("{address:?} isn't an IPv4 address")))?;
        tracing::info!("measuring the speed {} {at}, as the core asked", if upload { "from" } else { "to" });
        #[cfg(target_os = "linux")]
        return Ok(crate::speed::node(at, port, upload));
        #[cfg(not(target_os = "linux"))]
        Err(HalError::Failed(format!("no_speed_test: can't measure {at}:{port}: Linux only")))
    }
}
