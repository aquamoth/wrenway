//! The events the drift loop follows (Linux): every change to the nftables ruleset, on a
//! `NETLINK_NETFILTER` socket in the `NFNLGRP_NFTABLES` group, and each new link, over rtnetlink.
//! A thin edge: what an event calls for, and who made a change, is [`crate::drift`]'s business.
//!
//! Joining the nftables group needs `CAP_NET_ADMIN`, which the HAL has. When the kernel dropped
//! messages (the socket's buffer overran) the ruleset changed anyway, so that counts as a change
//! too; and the links are listed again.

use std::{io, time::Duration};

use futures_util::{StreamExt, TryStreamExt};
use rtnetlink::{
    MulticastGroup,
    packet_core::NetlinkPayload,
    packet_route::{
        RouteNetlinkMessage,
        link::{LinkAttribute, LinkMessage},
    },
};
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    drift::{self, Event, Links},
    neighbours::AbortOnDrop,
    netlink::socket::{self, Socket},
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
    let mut socket = Socket::netfilter()?.in_group(NFNLGRP_NFTABLES)?;
    loop {
        let change = match socket.receive().await {
            Ok(datagram) => drift::changes(datagram).pop(),
            Err(e) if socket::overran(&e) => None,
            Err(e) => return Err(e),
        };
        let _ = events.send(Event::Nftables(change));
    }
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
