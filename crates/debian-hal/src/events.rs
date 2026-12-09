//! The events the drift loop follows (Linux): every change to the nftables ruleset, on a
//! `NETLINK_NETFILTER` socket in the `NFNLGRP_NFTABLES` group, and each new link, over rtnetlink.
//! A thin edge: what an event calls for, and who made a change, is [`crate::drift`]'s business.
//!
//! Joining the nftables group needs `CAP_NET_ADMIN`, which the HAL has. When the kernel dropped
//! messages (the socket's buffer overran) the ruleset changed anyway, so that counts as a change
//! too; and the links are listed again.

use std::{
    io,
    mem::{size_of, zeroed},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::Duration,
};

use futures_util::{StreamExt, TryStreamExt};
use rtnetlink::{
    MulticastGroup,
    packet_core::NetlinkPayload,
    packet_route::{
        RouteNetlinkMessage,
        link::{LinkAttribute, LinkMessage},
    },
};
use tokio::{
    io::{Interest, unix::AsyncFd},
    sync::mpsc::UnboundedSender,
};

use crate::{
    drift::{self, Event, Links},
    neighbours::AbortOnDrop,
};

/// How long the HAL waits before it opens a socket again, when it couldn't or it failed.
const AGAIN_AFTER: Duration = Duration::from_secs(1);

/// The nftables multicast group of `NETLINK_NETFILTER` (`NFNLGRP_NFTABLES`).
const NFNLGRP_NFTABLES: libc::c_int = 7;

/// Sends an [`Event::Nftables`] for each change to the ruleset, for as long as the HAL runs.
pub async fn follow_nftables(events: &UnboundedSender<Event>) {
    loop {
        if let Err(e) = follow_nftables_once(events).await {
            tracing::warn!("can't follow the nftables ruleset's changes: {e}");
        }
        tokio::time::sleep(AGAIN_AFTER).await;
    }
}

async fn follow_nftables_once(events: &UnboundedSender<Event>) -> io::Result<()> {
    let socket = open_nftables()?;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let received = socket
            .async_io(Interest::READABLE, |fd| {
                // SAFETY: `buffer` is ours to write, for its length.
                let length = unsafe { libc::recv(fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len(), 0) };
                if length < 0 { Err(io::Error::last_os_error()) } else { Ok(length as usize) }
            })
            .await;
        let change = match received {
            Ok(length) => drift::changes(&buffer[..length]).pop(),
            Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => None,
            Err(e) => return Err(e),
        };
        let _ = events.send(Event::Nftables(change));
    }
}

/// A `NETLINK_NETFILTER` socket in the nftables group.
fn open_nftables() -> io::Result<AsyncFd<OwnedFd>> {
    // SAFETY: plain system calls on a descriptor this function owns; each result is checked.
    let fd = unsafe {
        let fd = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            libc::NETLINK_NETFILTER,
        );
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(fd)
    };
    // SAFETY: an all-zero `sockaddr_nl` is valid: the kernel picks the port.
    let mut address: libc::sockaddr_nl = unsafe { zeroed() };
    address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
    // SAFETY: `address` is a `sockaddr_nl` of the size given.
    let bound = unsafe {
        libc::bind(fd.as_raw_fd(), (&raw const address).cast(), size_of::<libc::sockaddr_nl>() as libc::socklen_t)
    };
    if bound < 0 {
        return Err(io::Error::last_os_error());
    }
    let group = NFNLGRP_NFTABLES;
    // SAFETY: `group` is a `c_int`, as the option takes, and outlives the call.
    let joined = unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_NETLINK,
            libc::NETLINK_ADD_MEMBERSHIP,
            (&raw const group).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if joined < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: an `OwnedFd` keeps its descriptor open, and the same, until it is dropped.
    unsafe { AsyncFd::register(fd) }.map_err(|e| e.into_parts().1)
}

/// Sends an [`Event::NewLink`] for each link that appears, for as long as the HAL runs.
pub async fn follow_links(events: &UnboundedSender<Event>) {
    loop {
        if let Err(e) = follow_links_once(events).await {
            tracing::warn!("can't follow the links: {e}");
        }
        tokio::time::sleep(AGAIN_AFTER).await;
    }
}

async fn follow_links_once(events: &UnboundedSender<Event>) -> Result<(), String> {
    let (connection, handle, mut reports) =
        rtnetlink::new_multicast_connection(&[MulticastGroup::Link]).map_err(|e| e.to_string())?;
    let _connection = AbortOnDrop(tokio::spawn(connection));
    // Joined first, then listed, so that no link falls between the two.
    let listed: Vec<LinkMessage> =
        handle.link().get().execute().try_collect().await.map_err(|e| format!("can't list them: {e}"))?;
    let mut links = Links::listed(listed.iter().map(|l| l.header.index));
    while let Some((report, _)) = reports.next().await {
        match report.payload {
            NetlinkPayload::InnerMessage(RouteNetlinkMessage::NewLink(link)) if links.reported(link.header.index) => {
                let name = link.attributes.iter().find_map(|a| match a {
                    LinkAttribute::IfName(name) => Some(name.clone()),
                    _ => None,
                });
                let name = name.unwrap_or_else(|| format!("link {}", link.header.index));
                tracing::debug!("{name} appeared");
                let _ = events.send(Event::NewLink(name));
            }
            NetlinkPayload::InnerMessage(RouteNetlinkMessage::DelLink(link)) => links.gone(link.header.index),
            NetlinkPayload::Overrun(_) => {
                // A link may have come meanwhile: read back as for one, and list them again.
                let _ = events.send(Event::NewLink("a link the kernel's dropped reports named".into()));
                return Err("the kernel dropped link reports".into());
            }
            _ => {}
        }
    }
    Err("the netlink socket closed".into())
}
