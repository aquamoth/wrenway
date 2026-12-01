//! The neighbour table over rtnetlink: the entries on the LAN bridge into [`crate::presence`], and
//! what it says carried out. A thin edge: what an entry means is presence's business.
//!
//! It joins the neighbour group first, then lists the table, then applies each report, so no
//! change falls between the two. When the kernel dropped reports (the socket's buffer overran) it
//! lists the table again. Only entries on the LAN bridge count, found by its name each time, so a
//! bridge made again is followed.

use std::{
    net::IpAddr,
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
    observations::Observations,
    presence::{self, Action, Entry, Key, Neighbours, State},
    render::BRIDGE,
};

/// How long the HAL waits before it opens the neighbour table again, when it couldn't.
const AGAIN_AFTER: Duration = Duration::from_secs(1);

/// Follows the neighbour table into `observations`, for as long as the HAL runs.
pub async fn follow(observations: &Observations) {
    let mut neighbours = Neighbours::default();
    loop {
        if let Err(e) = follow_once(&mut neighbours, observations).await {
            tracing::warn!("can't follow the neighbour table: {e}");
        }
        tokio::time::sleep(AGAIN_AFTER).await;
    }
}

async fn follow_once(neighbours: &mut Neighbours, observations: &Observations) -> Result<(), String> {
    let (connection, handle, mut reports) =
        rtnetlink::new_multicast_connection(&[MulticastGroup::Neigh]).map_err(|e| e.to_string())?;
    let _connection = AbortOnDrop(tokio::spawn(connection));
    let mut list = true;
    loop {
        if list {
            let entries = dump(&handle).await?;
            let actions = neighbours.dumped(entries, Instant::now());
            carry_out(&handle, actions, observations).await;
            observations.read_neighbours();
            list = false;
        }
        let tick = neighbours.next_tick();
        let actions = tokio::select! {
            report = reports.next() => {
                let Some((report, _)) = report else { return Err("the netlink socket closed".into()) };
                match report.payload {
                    NetlinkPayload::InnerMessage(RouteNetlinkMessage::NewNeighbour(message)) if on_the_lan(&message) => {
                        entry(&message).map_or(vec![], |entry| neighbours.seen(entry, Instant::now()))
                    }
                    // Whatever the interface: presence knows only the LAN's, and a bridge that went
                    // has no index any more.
                    NetlinkPayload::InnerMessage(RouteNetlinkMessage::DelNeighbour(message)) => {
                        key(&message).map_or(vec![], |key| neighbours.deleted(key, Instant::now()))
                    }
                    NetlinkPayload::Overrun(_) => {
                        tracing::info!("the kernel dropped neighbour reports: listing the table again");
                        list = true;
                        vec![]
                    }
                    _ => vec![],
                }
            }
            () = sleep_until(tick), if tick.is_some() => neighbours.tick(Instant::now()),
        };
        carry_out(&handle, actions, observations).await;
    }
}

async fn sleep_until(at: Option<Instant>) {
    if let Some(at) = at {
        tokio::time::sleep_until(at.into()).await;
    }
}

/// The table's entries on the LAN bridge now.
async fn dump(handle: &Handle) -> Result<Vec<Entry>, String> {
    let messages: Vec<NeighbourMessage> =
        handle.neighbours().get().execute().try_collect().await.map_err(|e| format!("can't list it: {e}"))?;
    Ok(messages.iter().filter(|m| on_the_lan(m)).filter_map(entry).collect())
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

/// The LAN bridge's interface index now, if it is there.
fn lan_index() -> Option<u32> {
    let path = format!("{}/class/net/{BRIDGE}/ifindex", crate::interfaces::SYSFS);
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Whether `message` is about an entry on the LAN bridge.
fn on_the_lan(message: &NeighbourMessage) -> bool {
    lan_index() == Some(message.header.ifindex)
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
    Some(Entry { interface, ip, state, hardware_address, managed })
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
