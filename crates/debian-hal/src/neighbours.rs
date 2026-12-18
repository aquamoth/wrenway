//! The neighbour table over rtnetlink: the entries on the LAN side (the bridge, and each group
//! VLAN's device on it) into [`crate::presence`] and [`crate::host_routes`], and what they say
//! carried out. A thin edge: what an entry means is theirs.
//!
//! It joins the neighbour group first, then lists the table, then applies each report, so no
//! change falls between the two. When the kernel dropped reports (the socket's buffer overran) it
//! lists the table again. Which link an entry is on is found by its interface's name each time, so
//! a bridge or a VLAN device made again is followed.

use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr},
    time::{Duration, Instant},
};

use futures_util::{StreamExt, TryStreamExt};
use rtnetlink::{
    Handle, MulticastGroup,
    packet_core::NetlinkPayload,
    packet_route::{
        AddressFamily, RouteNetlinkMessage,
        neighbour::{NeighbourAddress, NeighbourAttribute, NeighbourExtFlags, NeighbourMessage, NeighbourState},
    },
};

use crate::{
    host_routes::{self, Change, HostRoutes, Link, Route, VlanDevice},
    observations::Observations,
    presence::{self, Action, Entry, Key, Neighbours, State},
    readback::ip,
    render::BRIDGE,
    tools,
};

/// How long the HAL waits before it opens the neighbour table again, when it couldn't.
const AGAIN_AFTER: Duration = Duration::from_secs(1);

/// Follows the neighbour table into `observations` and the host routes, for as long as the HAL runs,
/// waiting `grace` after a device's last entry fails before reporting it offline.
pub async fn follow(observations: &Observations, grace: Duration) {
    let mut neighbours = Neighbours::with_grace(grace);
    let mut routes = HostRoutes::default();
    loop {
        if let Err(e) = follow_once(&mut neighbours, &mut routes, observations).await {
            tracing::warn!("can't follow the neighbour table: {e}");
        }
        tokio::time::sleep(AGAIN_AFTER).await;
    }
}

async fn follow_once(
    neighbours: &mut Neighbours,
    routes: &mut HostRoutes,
    observations: &Observations,
) -> Result<(), String> {
    let (connection, handle, mut reports) =
        rtnetlink::new_multicast_connection(&[MulticastGroup::Neigh]).map_err(|e| e.to_string())?;
    let _connection = AbortOnDrop(tokio::spawn(connection));
    let mut links = Links::default();
    let mut list = true;
    loop {
        if list {
            links = Links::default();
            let mut entries = Vec::new();
            for entry in dump(&handle).await? {
                let link = links.of(entry.interface).await;
                entries.push((Entry { vlan: link.vlan(), ..entry }, link));
            }
            let on_the_lan: Vec<Entry> =
                entries.iter().filter(|(_, link)| *link != Link::Elsewhere).map(|(e, _)| e.clone()).collect();
            let actions = neighbours.dumped(on_the_lan, Instant::now());
            carry_out(&handle, actions, observations).await;
            entries.retain(|(entry, _)| !neighbours.also_tagged(entry));
            let changes = routes.listed(&entries, &routed().await);
            route(changes, &links).await;
            observations.read_neighbours();
            list = false;
        }
        let tick = neighbours.next_tick();
        let (actions, changes) = tokio::select! {
            report = reports.next() => {
                let Some((report, _)) = report else { return Err("the netlink socket closed".into()) };
                match report.payload {
                    NetlinkPayload::InnerMessage(RouteNetlinkMessage::NewNeighbour(message)) => {
                        match entry(&message) {
                            Some(entry) => {
                                let link = links.of(entry.interface).await;
                                let entry = Entry { vlan: link.vlan(), ..entry };
                                let changes = if neighbours.also_tagged(&entry) {
                                    vec![]
                                } else {
                                    routes.seen(&entry, link)
                                };
                                let actions = match link {
                                    Link::Elsewhere => vec![],
                                    _ => neighbours.seen(entry, Instant::now()),
                                };
                                (actions, changes)
                            }
                            None => (vec![], vec![]),
                        }
                    }
                    // Whatever the interface: presence knows only the LAN side's, and a link that went
                    // has no index any more.
                    NetlinkPayload::InnerMessage(RouteNetlinkMessage::DelNeighbour(message)) => match key(&message) {
                        Some(key) => (neighbours.deleted(key, Instant::now()), routes.deleted(key)),
                        None => (vec![], vec![]),
                    },
                    NetlinkPayload::Overrun(_) => {
                        tracing::info!("the kernel dropped neighbour reports: listing the table again");
                        list = true;
                        (vec![], vec![])
                    }
                    _ => (vec![], vec![]),
                }
            }
            () = sleep_until(tick), if tick.is_some() => (neighbours.tick(Instant::now()), vec![]),
        };
        carry_out(&handle, actions, observations).await;
        route(changes, &links).await;
    }
}

async fn sleep_until(at: Option<Instant>) {
    if let Some(at) = at {
        tokio::time::sleep_until(at.into()).await;
    }
}

/// The table's entries now.
async fn dump(handle: &Handle) -> Result<Vec<Entry>, String> {
    let messages: Vec<NeighbourMessage> =
        handle.neighbours().get().execute().try_collect().await.map_err(|e| format!("can't list it: {e}"))?;
    Ok(messages.iter().filter_map(entry).collect())
}

/// Reports what changed and asks the kernel what presence said. A request that fails is logged.
async fn carry_out(handle: &Handle, actions: Vec<Action>, observations: &Observations) {
    for action in actions {
        match action {
            Action::Report(presence) => observations.presence(presence),
            Action::Manage((interface, ip)) => {
                let mut request = handle.neighbours().add(interface, ip).state(NeighbourState::None).replace();
                request.message_mut().attributes.push(NeighbourAttribute::ExtFlags(NeighbourExtFlags::Managed));
                if let Err(e) = request.execute().await {
                    tracing::warn!("can't make the neighbour entry of {ip} managed: {e}");
                }
            }
            Action::Forget((interface, ip)) => {
                let mut message = NeighbourMessage::default();
                message.header.family = family(ip);
                message.header.ifindex = interface;
                message.attributes.push(NeighbourAttribute::Destination(address(ip)));
                // It may be gone already.
                if let Err(e) = handle.neighbours().del(message).execute().await {
                    tracing::debug!("can't delete the neighbour entry of {ip}: {e}");
                }
            }
        }
    }
}

/// Adds and deletes the host routes, with the bridge's proxy entries, as `changes` say. A request
/// that fails is logged: a route whose VLAN device went is gone already.
async fn route(changes: Vec<Change>, links: &Links) {
    for change in changes {
        let (Change::Add(Route { ip, interface }) | Change::Remove(Route { ip, interface })) = change;
        let (ip, protocol) = (ip.to_string(), host_routes::PROTOCOL.to_string());
        let device = name_of(interface);
        let done = match (change, &device) {
            (Change::Add(_), Some(device)) => {
                let Some(vlan) = links.vlans.get(&interface) else { continue };
                tracing::info!("{ip} is on {device}: routing it there");
                let source = vlan.address.to_string();
                let routed = tools::run(
                    "ip",
                    &[
                        "route",
                        "replace",
                        &format!("{ip}/32"),
                        "dev",
                        device,
                        "proto",
                        &protocol,
                        "scope",
                        "link",
                        "src",
                        &source,
                    ],
                )
                .await;
                let proxied = tools::run("ip", &["neigh", "replace", "proxy", &ip, "dev", BRIDGE]).await;
                routed.and(proxied).map(|_| ())
            }
            (Change::Add(_), None) => continue,
            (Change::Remove(_), _) => {
                tracing::info!("{ip} is no longer on a group VLAN's device: routing it on the bridge");
                if let Some(device) = &device {
                    let _ = tools::run("ip", &["route", "del", &format!("{ip}/32"), "dev", device, "proto", &protocol])
                        .await;
                }
                tools::run("ip", &["neigh", "del", "proxy", &ip, "dev", BRIDGE]).await.map(|_| ())
            }
        };
        if let Err(e) = done {
            tracing::debug!("host route of {ip}: {e}");
        }
    }
}

/// The host routes the box has now, by the protocol they carry: perhaps some from before a restart.
async fn routed() -> Vec<Route> {
    let protocol = host_routes::PROTOCOL.to_string();
    let Ok(json) = tools::run("ip", &["-j", "route", "show", "table", "main", "proto", &protocol]).await else {
        return Vec::new();
    };
    #[derive(serde::Deserialize)]
    struct Listed {
        dst: String,
        dev: String,
    }
    let listed: Vec<Listed> = serde_json::from_str(&json).unwrap_or_default();
    listed.into_iter().filter_map(|l| Some(Route { ip: l.dst.parse().ok()?, interface: index_of(&l.dev)? })).collect()
}

/// Which link each interface index is, as far as the host routes and presence care: the group VLANs'
/// devices found so far, with their addresses.
#[derive(Default)]
struct Links {
    vlans: BTreeMap<u32, VlanDevice>,
}

impl Links {
    /// The link the interface `index` is now: the bridge, a group VLAN's device (`lan.<id>`) that
    /// holds an address, or anything else.
    async fn of(&mut self, index: u32) -> Link {
        if let Some(vlan) = self.vlans.get(&index) {
            return Link::Vlan(*vlan);
        }
        let Some(name) = name_of(index) else { return Link::Elsewhere };
        if name == BRIDGE {
            return Link::Bridge;
        }
        let Some(id) = name.strip_prefix(BRIDGE).and_then(|rest| rest.strip_prefix('.')?.parse::<u16>().ok()) else {
            return Link::Elsewhere;
        };
        let Ok(json) = tools::run("ip", &["-j", "address", "show", "dev", &name]).await else { return Link::Elsewhere };
        let held: Option<(Ipv4Addr, u8)> =
            ip::links(&json).ok().and_then(|links| links.first().and_then(|l| l.ipv4.first().copied()));
        match held {
            Some((address, prefix)) => {
                let vlan = VlanDevice { index, id, address, prefix };
                self.vlans.insert(index, vlan);
                Link::Vlan(vlan)
            }
            // Not configured yet: looked at again with its next entry.
            None => Link::Elsewhere,
        }
    }
}

/// The name of the interface `index` now, if it is there.
fn name_of(index: u32) -> Option<String> {
    let mut name = [0 as libc::c_char; libc::IF_NAMESIZE];
    // SAFETY: the buffer holds IF_NAMESIZE bytes, as if_indextoname needs.
    let found = unsafe { libc::if_indextoname(index, name.as_mut_ptr()) };
    if found.is_null() {
        return None;
    }
    // SAFETY: if_indextoname wrote a NUL-terminated name into the buffer.
    let name = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) };
    Some(name.to_string_lossy().into_owned())
}

/// The index of the interface named `name` now, if it is there.
fn index_of(name: &str) -> Option<u32> {
    let name = std::ffi::CString::new(name).ok()?;
    // SAFETY: a NUL-terminated name.
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    (index != 0).then_some(index)
}

/// The entry `message` reports, when it is an IP address's.
fn entry(message: &NeighbourMessage) -> Option<Entry> {
    let (interface, ip) = key(message)?;
    let mut hardware_address = None;
    let mut managed = false;
    for attribute in &message.attributes {
        match attribute {
            NeighbourAttribute::LinkLayerAddress(bytes) => hardware_address = presence::hardware_address(bytes),
            NeighbourAttribute::ExtFlags(flags) => managed = flags.contains(NeighbourExtFlags::Managed),
            _ => {}
        }
    }
    let state = State::from_nud(message.header.state.into());
    Some(Entry { interface, vlan: None, ip, state, hardware_address, managed })
}

/// The interface and IP address `message` is about, when it is an IP address's.
fn key(message: &NeighbourMessage) -> Option<Key> {
    if !matches!(message.header.family, AddressFamily::Inet | AddressFamily::Inet6) {
        return None;
    }
    message.attributes.iter().find_map(|attribute| match attribute {
        NeighbourAttribute::Destination(NeighbourAddress::Inet(ip)) => Some((message.header.ifindex, IpAddr::V4(*ip))),
        NeighbourAttribute::Destination(NeighbourAddress::Inet6(ip)) => Some((message.header.ifindex, IpAddr::V6(*ip))),
        _ => None,
    })
}

fn family(ip: IpAddr) -> AddressFamily {
    match ip {
        IpAddr::V4(_) => AddressFamily::Inet,
        IpAddr::V6(_) => AddressFamily::Inet6,
    }
}

fn address(ip: IpAddr) -> NeighbourAddress {
    match ip {
        IpAddr::V4(v4) => NeighbourAddress::Inet(v4),
        IpAddr::V6(v6) => NeighbourAddress::Inet6(v6),
    }
}

/// A netlink connection's task, stopped when whoever follows it stops.
pub(crate) struct AbortOnDrop(pub(crate) tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
