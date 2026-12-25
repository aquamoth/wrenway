//! The task that counts what the devices carry with each server ([`super::Servers`]), on three sockets to
//! the kernel (Linux): the packets the firewall copies, the connections that close, and the list of those
//! that are open, asked for when the core asks. They are open only while some group's sites are counted.
//! One task reads all three, so nothing is counted twice.

use std::{collections::BTreeMap, io, time::Duration};

use tokio::{
    sync::{Mutex, mpsc, oneshot, watch},
    time::{Instant, sleep_until, timeout},
};
use wrenway_hal::ServerCounters;

use super::{
    Servers,
    kernel::{self, Counted, Told},
};
use crate::{
    netlink::socket::{Socket, overran},
    render::servers::COPIED_TO,
};

/// How long the HAL waits before it opens the sockets again, when it couldn't or one failed.
const AGAIN_AFTER: Duration = Duration::from_secs(10);

/// How long the kernel has to say the next thing, once asked, and the task to answer the core, which
/// waits 5 seconds for it.
const ANSWERS_WITHIN: Duration = Duration::from_secs(2);
const TOLD_WITHIN: Duration = Duration::from_secs(4);

/// The most datagrams the task takes in from a socket before it lists the connections. The HAL runs on one
/// thread, and a device that floods could have more come all the time.
const MOST_AT_ONCE: usize = 10_000;

/// Once the core hasn't asked for this long, what was carried is let go: it asks once a minute.
const ASKED_WITHIN: Duration = Duration::from_secs(5 * 60);

/// Whether the kernel counts each connection's bytes, of those opened from then on. It costs next to
/// nothing, so it is left on.
const COUNTS_BYTES: &str = "/proc/sys/net/netfilter/nf_conntrack_acct";

/// Room for what the kernel sends while the task lists the connections: some thousand packets.
const ROOM: libc::c_int = 4 * 1024 * 1024;

/// Whose sites the HAL counts, and the way to its task.
pub struct Counting {
    /// The groups, by the mark their connections have.
    groups: watch::Sender<BTreeMap<u32, String>>,
    ask: mpsc::Sender<Question>,
    /// The task's end: held for as long as it runs, for the next one should it panic.
    asked: Mutex<mpsc::Receiver<Question>>,
}

type Question = oneshot::Sender<Vec<ServerCounters>>;

impl Default for Counting {
    fn default() -> Self {
        let (ask, asked) = mpsc::channel(1);
        Counting { groups: watch::Sender::default(), ask, asked: Mutex::new(asked) }
    }
}

impl Counting {
    /// Counts the sites of `groups`, by the mark their connections have, from now on, and no others'.
    pub fn of(&self, groups: BTreeMap<u32, String>) {
        self.groups.send_if_modified(|now| std::mem::replace(now, groups) != *now);
    }

    /// What each device carried with each server since this was last asked. Nothing while no group's sites
    /// are counted.
    pub async fn carried(&self) -> Result<Vec<ServerCounters>, String> {
        if self.groups.borrow().is_empty() {
            return Ok(Vec::new());
        }
        let (tell, told) = oneshot::channel();
        let ask = async {
            self.ask.send(tell).await.ok()?;
            told.await.ok()
        };
        timeout(TOLD_WITHIN, ask).await.ok().flatten().ok_or("the connections can't be listed now".into())
    }

    /// Counts for as long as the HAL runs.
    pub async fn run(&self) {
        let mut asked = self.asked.lock().await;
        let mut groups = self.groups.subscribe();
        loop {
            if groups.wait_for(|groups| !groups.is_empty()).await.is_err() {
                return;
            }
            if let Err(e) = count(&mut groups, &mut asked).await {
                tracing::warn!("can't count what the devices carry with each server: {e}");
                // Who asks meanwhile is told so at once: the question is dropped.
                let _ = timeout(AGAIN_AFTER, async { while asked.recv().await.is_some() {} }).await;
            }
        }
    }
}

/// Counts until no group's sites are counted.
async fn count(
    groups: &mut watch::Receiver<BTreeMap<u32, String>>,
    asked: &mut mpsc::Receiver<Question>,
) -> io::Result<()> {
    let mut kernel = Kernel::open().await?;
    let mut servers = Servers::default();
    servers.of(groups.borrow_and_update().clone());
    kernel.list(&mut servers).await?;
    let mut let_go_at = Instant::now() + ASKED_WITHIN;
    loop {
        tokio::select! {
            copied = kernel.copied.receive() => copied_packets(copied.map(Some), &mut servers).map(drop)?,
            closed = kernel.closed.receive() => closed_connections(closed.map(Some), &mut servers).map(drop)?,
            Some(tell) = asked.recv() => {
                kernel.list(&mut servers).await?;
                let _ = tell.send(servers.carried());
                let_go_at = Instant::now() + ASKED_WITHIN;
            }
            Ok(()) = groups.changed() => {
                let now = groups.borrow_and_update().clone();
                if now.is_empty() {
                    return Ok(());
                }
                // What was carried so far is the groups' that counted until now.
                kernel.list(&mut servers).await?;
                servers.of(now);
            }
            () = sleep_until(let_go_at) => {
                kernel.list(&mut servers).await?;
                servers.carried();
                let_go_at = Instant::now() + ASKED_WITHIN;
            }
        }
    }
}

/// The sockets.
struct Kernel {
    /// The packets the firewall copies.
    copied: Socket,
    /// The connections that close.
    closed: Socket,
    /// The connections that are open, as asked for.
    open: Socket,
}

impl Kernel {
    async fn open() -> io::Result<Self> {
        let mut copied = Socket::netfilter()?.with_room_for(ROOM)?;
        copied.send(&kernel::listen_to(COPIED_TO))?;
        let refused = loop {
            if let Some(number) = kernel::refusal(answer(&mut copied).await?) {
                break number;
            }
        };
        if refused != 0 {
            return Err(io::Error::from_raw_os_error(refused));
        }
        let closed = Socket::netfilter()?.with_room_for(ROOM)?.in_group(kernel::CLOSED)?;
        // There once connection tracking is loaded, which that socket saw to.
        std::fs::write(COUNTS_BYTES, "1")?;
        Ok(Kernel { copied, closed, open: Socket::netfilter()? })
    }

    /// Takes in what came so far, then every connection that is open.
    async fn list(&mut self, servers: &mut Servers) -> io::Result<()> {
        for _ in 0..MOST_AT_ONCE {
            if !copied_packets(self.copied.received(), servers)? {
                break;
            }
        }
        for _ in 0..MOST_AT_ONCE {
            if !closed_connections(self.closed.received(), servers)? {
                break;
            }
        }
        self.open.send(&kernel::list_connections())?;
        let mut open: Vec<Counted> = Vec::new();
        loop {
            for told in kernel::told(answer(&mut self.open).await?) {
                match told {
                    Told::Open(counted) => open.push(counted),
                    Told::End => {
                        servers.listed(&open);
                        return Ok(());
                    }
                    Told::Refused(number) => return Err(io::Error::from_raw_os_error(number)),
                    Told::Closed(_) => {}
                }
            }
        }
    }
}

/// What the kernel answers next on `socket`.
async fn answer(socket: &mut Socket) -> io::Result<&[u8]> {
    timeout(ANSWERS_WITHIN, socket.receive()).await.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?
}

/// Takes in the packets of `received`, and says whether there may be more.
fn copied_packets(received: io::Result<Option<&[u8]>>, servers: &mut Servers) -> io::Result<bool> {
    let datagram = datagram(received)?;
    kernel::copied(datagram.unwrap_or_default()).iter().for_each(|copied| servers.copied(copied));
    Ok(datagram.is_some())
}

/// Takes in the connections `received` says closed, and says whether there may be more.
fn closed_connections(received: io::Result<Option<&[u8]>>, servers: &mut Servers) -> io::Result<bool> {
    let datagram = datagram(received)?;
    for told in kernel::told(datagram.unwrap_or_default()) {
        if let Told::Closed(counted) = told {
            servers.closed(&counted);
        }
    }
    Ok(datagram.is_some())
}

/// What was `received`, if anything. When the kernel dropped some for want of room, an empty datagram: a
/// connection's name or its last minute is lost, and the next ones are as good as before.
fn datagram(received: io::Result<Option<&[u8]>>) -> io::Result<Option<&[u8]>> {
    match received {
        Err(e) if overran(&e) => {
            tracing::debug!("the kernel dropped some of what it had to say of the connections");
            Ok(Some(&[]))
        }
        received => received,
    }
}
