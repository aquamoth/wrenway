//! Derivation: pure functions from the state and the observations to every resource as clients
//! see it, and to the desired state of each HAL area. No I/O, and time is an input when a rule
//! needs it, so everything here is a plain unit test.
//!
//! One kind of change is checked here rather than in `state`: an override of a schedule's block
//! ([`with_override`]), since whether it can be made depends on the blocks, which only derivation
//! works out.

mod accounts;
mod addresses;
mod alarm;
mod confirm_window;
mod devices;
mod dhcp;
mod groups;
mod infrastructure;
mod internet_off;
mod networks;
mod plugins;
mod radius;
mod rate_limits;
mod reachability;
mod reserved_addresses;
mod schedules;
mod setup;
mod speed_tests;
mod wans;
mod wifi;

pub use accounts::account;
pub use addresses::{
    FOLLOW_GRACE, HandedOver, Served, group_subnet, group_words, holds_old, lan_group, newcomers, newcomers_served,
    served, served_from, served_words, subnet_words, subnets,
};
pub use alarm::alarm;
pub use confirm_window::confirm_window;
pub use devices::{device, devices, kept_where_found, knew_first, spec as device_spec};
pub use dhcp::dhcp;
pub use groups::{group, groups};
pub use infrastructure::{
    anomalies, appliance, black_holed, follows, infrastructure, infrastructure_item, links, plan, sets_poe,
    spec as infrastructure_spec, waits_behind, wiring,
};
pub use internet_off::internet_off;
pub use networks::networks;
pub use plugins::{declared as declared_settings, declared_of, filtered_groups, plugin, plugin_configuration, plugins};
pub use radius::{doing_radius, radius};
pub use rate_limits::rate_limits;
pub use reachability::{activating, admitting, reachability};
pub use reserved_addresses::{group_at, placed_for_good, reserved_addresses, reserved_for};
pub use schedules::{blocks, lasting_overrides, runs_at, schedule, schedules, with_override};
pub use setup::setup;
pub use speed_tests::{SpeedTests, speed_tests};
pub use wans::{CABLE, old_address, old_ip_subnets, wans};
pub use wifi::{access_points as wifi_access_points, wifi};

use std::borrow::Cow;

use jiff::{SignedDuration, Zoned};
use wrenway_hal::{Alarm, Dhcp, InternetOff, Networks, Radius, RateLimits, Reachability};

use crate::{
    mobile,
    observations::{Ports, Readings, SeenDevice, SeenInfrastructure},
    open_door::Door,
    recovery,
    state::{DeviceId, Internet, State},
    wan_pick::{self, Wan},
};

/// The desired state of every HAL area: what the core hands the HAL. One field per area, and the
/// clock's alarm, which says when the core must work it all out again.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Desired {
    pub onboard: bool,
    /// The household's Wi-Fi, from Activate on.
    pub wifi: Option<crate::state::WifiSpec>,
    /// Whether the box's own radio serves the setup Wi-Fi: before Activate only. An activated
    /// appliance never opens it, not even with no household Wi-Fi to serve (#486).
    pub setup_wifi: bool,
    /// Whether the box's screen shows the Wi-Fi: the household's whatever serves it, the setup Wi-Fi
    /// where the box's own radio serves it. The owner's setting, on until they turn it off.
    pub wifi_on_screen: bool,
    /// Whether the box's own radio serves the Wi-Fi: always the setup Wi-Fi, the household's until the
    /// owner turns it off there.
    pub wifi_on_router: bool,
    pub networks: Networks,
    /// What the plugins have some access groups refused (#383). The engine keeps it, for it may be a
    /// million names.
    pub name_filters: std::sync::Arc<crate::name_lists::AllMade>,
    pub reachability: Reachability,
    pub rate_limits: RateLimits,
    pub dhcp: Dhcp,
    pub internet_off: InternetOff,
    pub radius: Radius,
    pub alarm: Alarm,
}

/// What the HAL should have, from the state, what the HAL sees, the switches and access points a
/// found (`infrastructure`) and what the appliance keeps of their wiring (`readings`), and `now`: the last reading of the HAL's clock, in the appliance's
/// time zone (`None` while nobody can tell the time), which said the box booted `since_boot`
/// before. `window` is the open confirm window: its deadline joins the alarm, as does the next moment
/// the recovery may open or close ([`recovery::next_change`]), and the next moment a device is due to
/// have followed to the subnet it is served from, by when it was handed over (`handed`); while it is
/// Activate's, Untrusted reaches the management ([`activating`], #300). `door` is the open door: when
/// it closes joins the alarm too, and newcomers are served as its group's meanwhile ([`Door::serve`]).
// Each argument is one thing the areas follow from: grouping them would only hide which.
#[allow(clippy::too_many_arguments)]
pub fn desired(
    state: &State,
    seen: &[SeenDevice],
    infrastructure: &[SeenInfrastructure],
    ports: &Ports,
    readings: &Readings,
    now: Option<&Zoned>,
    since_boot: Option<SignedDuration>,
    window: Option<&crate::store::Window>,
    handed: &HandedOver,
    door: Option<&Door>,
) -> Desired {
    let deadline = window.map(|w| w.deadline);
    let closes = door.map(|door| door.closes_at);
    let admitted = recovery::alone(state, ports, since_boot);
    let recovery = recovery::next_change(state, ports, now.map(Zoned::timestamp), since_boot);
    // A device due to have taken its new address by then is told as followed or not (#197).
    let due = addresses::next_due(state, seen, handed, now);
    let ended = ports.line.leaving.and_then(|leaving| leaving.ends_at(state.end_mobile_after));
    let deadline = [deadline, recovery, due, closes, ended].into_iter().flatten().min();
    let mut dhcp = dhcp(state, ports, seen, infrastructure, admitted.as_deref());
    let mut radius = radius(state, &dhcp, infrastructure, admitted.as_deref());
    if let Some(door) = door {
        door.serve(&mut dhcp, &mut radius, state, seen, infrastructure);
    }
    Desired {
        onboard: false,
        wifi: state.wifi.clone().filter(|_| state.activated),
        setup_wifi: !state.activated,
        // One that nothing serves isn't shown.
        wifi_on_screen: state.wifi.as_ref().is_none_or(|wifi| {
            wifi.on_screen
                && (wifi.on_router || !state.activated || !wifi_access_points(state, infrastructure).is_empty())
        }),
        wifi_on_router: !state.activated || state.wifi.as_ref().is_none_or(|wifi| wifi.on_router),
        // Which of the box's ports lead to a reported switch, its trunks, needs no switch's readings:
        // they only tell what is behind it.
        networks: networks(
            state,
            ports,
            &wiring(state, seen, infrastructure, Some(ports), &Readings::new(), &crate::adoption::Catalog::empty()),
        ),
        name_filters: std::sync::Arc::default(),
        // What the Black hole cuts off goes by the whole wiring, readings and all (#180).
        reachability: Reachability {
            sharing: sharing(state, ports),
            ..admitting(
                activating(
                    reachability(
                        state,
                        seen,
                        infrastructure,
                        &wiring(state, seen, infrastructure, Some(ports), readings, &crate::adoption::Catalog::empty()),
                    ),
                    window.is_some_and(crate::store::Window::activates),
                ),
                state,
                admitted.as_deref(),
            )
        },
        rate_limits: rate_limits(state, seen, infrastructure),
        radius,
        dhcp,
        internet_off: internet_off(state, now),
        alarm: alarm(state, now, deadline),
    }
}

/// The hardware addresses at home of the phones the box has its internet from, or tries during an outage:
/// such a phone gets none of the box's own, or it would share that, and is taken off the home's Wi-Fi.
fn sharing(state: &State, ports: &Ports) -> Vec<String> {
    let tried = mobile::checked(state, ports);
    let shares = |number: u32| ports.line.phone == Some(number) || tried.contains(&number);
    ports.phones.iter().filter(|phone| shares(phone.number)).filter_map(|phone| phone.home_address.clone()).collect()
}

/// The WAN port: the one the owner set by hand, whatever the ports see; until then, the one the WAN
/// pick chose from the leases (`None` while nobody can tell what the ports see). `None`: no WAN.
///
/// Once the appliance is activated the WAN never moves by itself: it is the port fixed at Activate
/// (or set by hand since), and with none, there is no WAN until someone sets one.
pub fn wan_port(state: &State, ports: Option<&Ports>) -> Option<u32> {
    match wan(state, ports)? {
        Wan::Port(port) => Some(port),
        Wan::Mobile => None,
    }
}

/// The WAN, as [`wan_port`] tells the port, or mobile internet alone (#507).
pub fn wan(state: &State, ports: Option<&Ports>) -> Option<Wan> {
    let chosen = state.internet().map(|internet| match internet {
        Internet::Port(port) => Wan::Port(port),
        // Without internet the ports are the home's, and a phone is used, as with mobile internet.
        Internet::Mobile | Internet::Offline => Wan::Mobile,
    });
    if state.activated {
        return chosen;
    }
    chosen.or_else(|| ports.and_then(wan_pick::pick))
}

/// The line the home's internet goes over now: the WAN port, or the number of the phone in use.
pub fn line(state: &State, ports: Option<&Ports>) -> Option<u32> {
    ports.and_then(|ports| ports.line.phone).or_else(|| wan_port(state, ports))
}

/// Whether an activated appliance knows none of the box's ports as its internet port: it was
/// activated with no WAN, or restored from a file that names none, or one this box doesn't have
/// (#488). It then serves only the ports its owner is on ([`dhcp`]), until someone sets the WAN.
/// Always `false` before Activate, when the appliance is still looking for it.
pub fn internet_port_unknown(state: &State, ports: &Ports) -> bool {
    let known = match state.internet() {
        Some(Internet::Port(wan)) => ports.all.contains(&wan),
        other => other.is_some(),
    };
    state.activated && !known
}

/// The port setup waits for the internet of, while it goes by a phone's ([`wan_pick::waiting`]).
pub fn waiting(state: &State, ports: &Ports) -> Option<u32> {
    let picks = !state.activated && state.internet().is_none();
    picks.then(|| wan_pick::waiting(ports)).flatten()
}

/// The ports, other than the WAN's, where another router hands out addresses: every port with a
/// lease that isn't the WAN. The appliance can't tell an old router on the LAN side from a modem
/// that isn't the WAN, and needn't: either hands out addresses there. Empty while nobody can tell
/// what the ports see. Such a port is served all the same: until Activate the appliance serves
/// nobody on the LAN untagged while the other router is there ([`servers_on_the_lan`], #318), and
/// from Activate on the other router is blocked there ([`dhcp`], #312), but still named.
pub fn other_routers(state: &State, ports: Option<&Ports>) -> Vec<u32> {
    let wan = wan_port(state, ports).or_else(|| waiting(state, ports?));
    ports.map(|p| p.leases.keys().copied().filter(|p| Some(*p) != wan).collect()).unwrap_or_default()
}

/// Another DHCP server on the LAN, before Activate (#318): one on a port that isn't the WAN, once
/// the WAN is decided ([`other_routers`]), which hands out addresses on the LAN untagged, where the
/// HAL asks. Each with its port, and the hardware address its offers come from when the HAL heard
/// one: the device that carries the warning, and that Activate waits for. Two DHCP servers on one
/// network are never acceptable, so while one is there the appliance serves nobody on the LAN
/// untagged ([`dhcp`]). It is gone, silenced, once the HAL hears no offer from it for a while (35
/// seconds on the Debian HAL), however that came about: adopted, its DHCP turned off, unplugged.
/// From Activate on there is none: #312 blocks every other server instead.
pub fn servers_on_the_lan(state: &State, ports: Option<&Ports>) -> Vec<(u32, Option<String>)> {
    if state.activated {
        return Vec::new();
    }
    let server = |port: &u32| ports?.leases.get(port)?.server_hardware_address.as_ref().map(|a| a.to_ascii_lowercase());
    other_routers(state, ports).into_iter().map(|port| (port, server(&port))).collect()
}

/// The VLANs the appliance uses itself, lowest first: each access group's group VLAN and the
/// Infrastructure network's, as the state has them, before Activate too (#319).
pub fn own_vlans(state: &State) -> Vec<u16> {
    let groups = groups(state, None).into_iter().filter_map(|group| group.spec.vlan);
    let mut vlans: Vec<u16> = groups.chain(state.infrastructure_network.map(|i| i.vlan)).collect();
    vlans.sort();
    vlans.dedup();
    vlans
}

/// Another DHCP server on a VLAN the appliance uses ([`own_vlans`]), before Activate (#319): one the
/// HAL hears tagged on a port that isn't the WAN. The box is likely cabled into someone else's
/// network, which runs that VLAN already, so while one is there the appliance serves nobody at all
/// ([`dhcp`]), warns on the device its offers come from, and refuses Activate. It is gone once the HAL
/// hears no offer from it for a while (35 seconds on the Debian HAL). One on a VLAN the appliance
/// doesn't use is no business of its own. From Activate on there is none: #312 blocks every other
/// server instead.
pub fn servers_on_vlans(state: &State, ports: Option<&Ports>) -> Vec<wrenway_hal::VlanServer> {
    let Some(ports) = ports.filter(|_| !state.activated) else { return Vec::new() };
    let (wan, vlans) = (wan_port(state, Some(ports)), own_vlans(state));
    let ours = |server: &&wrenway_hal::VlanServer| Some(server.port) != wan && vlans.contains(&server.vlan);
    let lowercase = |server: &wrenway_hal::VlanServer| wrenway_hal::VlanServer {
        hardware_address: server.hardware_address.to_ascii_lowercase(),
        ..server.clone()
    };
    ports.vlan_servers.iter().filter(ours).map(lowercase).collect()
}

/// Whether `state` forgot device `seen` ([`State::forgotten_devices`]): someone forgot this
/// generation of it. One heard again since is the next generation, a new device under the same id
/// (#165), which `state` doesn't forget.
pub fn forgot_device(state: &State, seen: &SeenDevice) -> bool {
    state.forgotten_devices.get(&seen.id) == Some(&seen.generation)
}

/// Whether `state` forgot switch or access point `seen`, as [`forgot_device`] tells for a device.
pub fn forgot_infrastructure(state: &State, seen: &SeenInfrastructure) -> bool {
    state.forgotten_infrastructure.get(&seen.id) == Some(&seen.generation)
}

/// The device `id` is part of: the one it was merged into when the owner said the two are one
/// machine ([`State::merged_devices`], #287), or else `id` itself.
pub fn machine<'a>(state: &'a State, id: &'a DeviceId) -> &'a DeviceId {
    state.merged_devices.get(id).unwrap_or(id)
}

/// The devices of `seen` that `state` knows: every one but those someone forgot
/// ([`forgot_device`]), whose observations the store keeps for a rollback. Every derivation from the
/// devices seen reads them through this, so a forgotten device is listed nowhere and placed
/// nowhere: the HAL treats it as any hardware address it isn't handed, in Untrusted.
///
/// **A device merged into another is part of it** (#287): it is listed nowhere of its own, and its
/// hardware addresses are the other's too, after the other's own, so every derivation places each
/// of them as the machine's: its access group, its DHCP, its rules and its places on the network.
/// The machine is seen as long as any part of it was, and its latest address is the one leased
/// last, by any part of it. The store keeps what it observed of each part, so a rollback to before
/// the merge, or splitting a part off, has them apart again as they were.
pub fn known_devices<'a>(state: &State, seen: &'a [SeenDevice]) -> Cow<'a, [SeenDevice]> {
    if state.forgotten_devices.is_empty() && state.merged_devices.is_empty() {
        return Cow::Borrowed(seen);
    }
    let known: Vec<&SeenDevice> = seen.iter().filter(|s| !forgot_device(state, s)).collect();
    let is_known = |id: &DeviceId| known.iter().any(|s| s.id == *id);
    // A part whose machine isn't known (forgotten apart, which nothing does) stands on its own.
    let part_of = |s: &SeenDevice| state.merged_devices.get(&s.id).filter(|m| is_known(m));
    let mut machines: Vec<SeenDevice> = known.iter().filter(|s| part_of(s).is_none()).map(|s| (*s).clone()).collect();
    let mut parts: Vec<&SeenDevice> = known.iter().copied().filter(|s| part_of(s).is_some()).collect();
    parts.sort_by_key(|s| s.first_seen);
    for part in parts {
        let Some(machine) = machines.iter_mut().find(|m| Some(&m.id) == part_of(part)) else { continue };
        fold(machine, part);
    }
    Cow::Owned(machines)
}

/// Device `id` as `state` knows it ([`known_devices`]): `None` when it was forgotten, merged into
/// another, or never seen.
pub fn known_device(state: &State, seen: &[SeenDevice], id: &DeviceId) -> Option<SeenDevice> {
    known_devices(state, seen).iter().find(|s| s.id == *id).cloned()
}

/// `machine` with `part`, a device merged into it, as part of it.
fn fold(machine: &mut SeenDevice, part: &SeenDevice) {
    for address in &part.hardware_addresses {
        if !machine.hardware_addresses.contains(address) {
            machine.hardware_addresses.push(address.clone());
        }
    }
    if part.last_seen > machine.last_seen {
        machine.last_seen = part.last_seen;
        if part.ip_address.is_some() {
            machine.ip_address = part.ip_address.clone();
        }
    }
    if machine.ip_address.is_none() {
        machine.ip_address = part.ip_address.clone();
    }
    if machine.hostname.is_none() {
        machine.hostname = part.hostname.clone();
    }
    if machine.told.announced_name.is_none() {
        machine.told.announced_name = part.told.announced_name.clone();
    }
    machine.told.announced_kind = machine.told.announced_kind.or(part.told.announced_kind);
}

/// The switches and access points of `infrastructure` that `state` knows, as [`known_devices`]: every
/// one but those someone forgot ([`forgot_infrastructure`]).
pub fn known_infrastructure<'a>(
    state: &State,
    infrastructure: &'a [SeenInfrastructure],
) -> Cow<'a, [SeenInfrastructure]> {
    match state.forgotten_infrastructure.is_empty() {
        true => Cow::Borrowed(infrastructure),
        false => Cow::Owned(infrastructure.iter().filter(|s| !forgot_infrastructure(state, s)).cloned().collect()),
    }
}
