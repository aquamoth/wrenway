//! Finding devices at a factory address, and the core's relays to them (#213), from the probe
//! namespace ([`crate::probe_namespace`]), by what [`crate::factory`] decides.
//!
//! The namespace is made at the first probe: one link, a macvlan in bridge mode on the LAN bridge
//! ([`factory::INTERFACE`]), its hardware address local to the bridge (`bridge fdb … self local`),
//! so frames to it never flood the served ports; IPv6 off, no default route, and an address in the
//! probed address's `/24` that nobody answered ARP for. The LAN's own stack never holds one. A link
//! that went with the bridge is made again at the next probe.
//!
//! Each relay is a Unix socket in the HAL's socket directory, beside its Varlink socket, readable
//! by the same group. Each connection to it opens a TCP connection in the namespace, marked with the
//! relay's mark, whose table routes the relay's address through the relay's gateway, pinned to its
//! device's hardware address, and the bytes are copied both ways. The box's firewall sees none of it
//! but on the bridge, where it is the box's own traffic: it passes, as the standing rules say.

use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, SocketAddr},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::net::{TcpSocket, UnixListener, UnixStream};
use wrenway_hal::{FactoryAnswer, HalError, Relay};

use super::{DebianHal, failed};
use crate::{
    factory::{self, INTERFACE, Opened, Relays, To},
    packet::PacketSocket,
    probe::HardwareAddress,
    probe_namespace::{self, Namespace},
    render::BRIDGE,
    tools,
};

/// How long a relay's TCP connection may take to connect.
const CONNECT_WITHIN: Duration = Duration::from_secs(10);

/// How long a relay waits after a connection it couldn't accept before it accepts again.
const ACCEPT_AGAIN_AFTER: Duration = Duration::from_secs(1);

/// How many addresses the namespace tries, from `.254` down, before it gives up.
const TRIES: usize = 8;

/// The probe namespace and the relays, as the HAL keeps them for its run.
#[derive(Default)]
pub(super) struct Factory {
    probing: tokio::sync::Mutex<Probing>,
    relays: std::sync::Mutex<Relays>,
}

/// What the HAL has set up in the probe namespace.
#[derive(Default)]
struct Probing {
    namespace: Option<Arc<Namespace>>,
    link: Option<HardwareAddress>,
    /// A source per factory subnet so probing another one leaves earlier relays usable.
    addresses: BTreeSet<Ipv4Addr>,
    /// The relays' marks whose rule is in the namespace, which keeps it whatever becomes of its link.
    ruled: BTreeSet<u32>,
}

impl Factory {
    fn relays(&self) -> std::sync::MutexGuard<'_, Relays> {
        self.relays.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl DebianHal {
    /// Every hardware address that answers ARP for `address` within [`factory::LISTEN_FOR`], asked
    /// from the probe namespace, each with the port it was last heard on: [`factory::MOST_ANSWERS`]
    /// at most. Refused for an address [`factory::probable`] refuses.
    pub(super) async fn probe_factory_at(&self, address: &str) -> Result<Vec<FactoryAnswer>, HalError> {
        let target: Ipv4Addr =
            address.parse().map_err(|_| HalError::Failed(format!("{address:?} isn't an IPv4 address")))?;
        let networks = self.areas.lock().await.networks.clone();
        factory::probable(target, networks.as_ref()).map_err(HalError::Failed)?;
        let mut probing = self.factory.probing.lock().await;
        let (namespace, link, own) = self.ready(&mut probing, target).await.map_err(failed)?;
        let answered =
            arp(&namespace, link, own, target, factory::LISTEN_FOR, &self.own_addresses(link)).await.map_err(failed)?;
        drop(probing);
        self.factory.relays().probed(target, answered.clone());
        let heard = self.hearing().report();
        let answers: Vec<FactoryAnswer> = answered
            .iter()
            .map(|a| FactoryAnswer {
                hardware_address: a.to_string(),
                port: heard.addresses.iter().find(|h| h.hardware_address == a.to_string()).and_then(|h| h.port),
            })
            .collect();
        let said: Vec<String> = answers
            .iter()
            .map(|a| format!("{} on port {}", a.hardware_address, a.port.map_or("?".into(), |p| p.to_string())))
            .collect();
        tracing::info!(
            "probed {target} from {own}: {}",
            if said.is_empty() { "nobody".into() } else { said.join(", ") }
        );
        Ok(answers)
    }

    /// The box's own hardware addresses: every interface's, as `sysfs` lists them, and the probe
    /// namespace's `link`. None of them answers a probe.
    fn own_addresses(&self, link: HardwareAddress) -> BTreeSet<HardwareAddress> {
        let mut own = BTreeSet::from([link]);
        if let Ok(interfaces) = std::fs::read_dir(self.sysfs.join("class/net")) {
            for interface in interfaces.flatten() {
                let address = std::fs::read_to_string(interface.path().join("address")).unwrap_or_default();
                own.extend(address.trim().parse::<HardwareAddress>().ok());
            }
        }
        own
    }

    /// A relay to `address:port` at `hardware_address`: the one open already, or a new socket the HAL
    /// listens on from now on.
    pub(super) async fn relay_to(&self, hardware_address: &str, address: &str, port: u16) -> Result<Relay, HalError> {
        let to = To {
            hardware_address: hardware_address
                .parse()
                .map_err(|_| HalError::Failed(format!("{hardware_address:?} isn't a hardware address")))?,
            address: address.parse().map_err(|_| HalError::Failed(format!("{address:?} isn't an IPv4 address")))?,
            port,
        };
        let hal_socket =
            self.socket.clone().ok_or_else(|| failed("the HAL has no socket directory to relay in".into()))?;
        let opened = self.factory.relays().open(to, Instant::now()).map_err(HalError::Failed)?;
        let name = factory::socket(opened.mark());
        if let Opened::New(mark) = opened {
            let path = hal_socket.with_file_name(&name);
            match listen(&path, &hal_socket) {
                Ok(listener) => {
                    tracing::info!("relaying {name} to {}:{} at {}", to.address, to.port, to.hardware_address);
                    tokio::spawn(relay(self.factory.clone(), listener, mark, path));
                }
                Err(e) => {
                    self.factory.relays().close(mark);
                    return Err(failed(format!("{}: {e}", path.display())));
                }
            }
        }
        Ok(Relay { socket: Some(name), address: None })
    }

    /// The probe namespace, its link and its address, set up to probe `target`: made, the link made
    /// again when it went with the bridge, and an address taken in `target`'s `/24` when the one it
    /// holds isn't.
    async fn ready(
        &self,
        probing: &mut Probing,
        target: Ipv4Addr,
    ) -> Result<(Arc<Namespace>, HardwareAddress, Ipv4Addr), String> {
        let namespace = match &probing.namespace {
            Some(namespace) => namespace.clone(),
            None => {
                let namespace =
                    Arc::new(Namespace::make().map_err(|e| format!("can't make the probe namespace: {e}"))?);
                in_namespace(&namespace, || {
                    probe_namespace::sysctl("ipv6/conf/all/disable_ipv6", "1")?;
                    probe_namespace::sysctl("ipv6/conf/default/disable_ipv6", "1")?;
                    probe_namespace::ip(&["link", "set", "lo", "up"]).map(drop)
                })
                .await?;
                if let Some(dir) = self.socket.as_deref().and_then(Path::parent) {
                    forget_relays(dir);
                }
                probing.namespace = Some(namespace.clone());
                namespace
            }
        };
        let there = in_namespace(&namespace, || Ok(probe_namespace::index(INTERFACE).is_ok())).await?;
        let link = match (there, probing.link) {
            (true, Some(link)) => link,
            _ => {
                let bridge = std::fs::read_to_string(self.sysfs.join("class/net").join(BRIDGE).join("address"))
                    .map_err(|e| format!("the LAN bridge isn't there to probe on: {e}"))?;
                let link = factory::hardware_address(bridge.trim().parse()?);
                let (link_text, thread) = (link.to_string(), namespace.thread().to_string());
                #[rustfmt::skip]
                tools::run("ip", &[
                    "link", "add", INTERFACE, "link", BRIDGE, "address", &link_text, "netns", &thread,
                    "type", "macvlan", "mode", "bridge",
                ]).await?;
                tools::run("bridge", &["fdb", "replace", &link_text, "dev", BRIDGE, "self", "local"]).await?;
                in_namespace(&namespace, || {
                    probe_namespace::sysctl(&format!("ipv6/conf/{INTERFACE}/disable_ipv6"), "1")?;
                    probe_namespace::ip(&["link", "set", INTERFACE, "up"]).map(drop)
                })
                .await?;
                tracing::info!("the probe namespace is on {BRIDGE} as {link}");
                probing.link = Some(link);
                probing.addresses.clear();
                link
            }
        };
        if let Some(own) = probing.addresses.iter().copied().find(|own| factory::fits(*own, target)) {
            return Ok((namespace, link, own));
        }
        let own = self.own_addresses(link);
        for candidate in factory::candidates(target).take(TRIES) {
            let taken = arp(&namespace, link, Ipv4Addr::UNSPECIFIED, candidate, factory::TAKEN_WITHIN, &own).await?;
            if !taken.is_empty() {
                continue;
            }
            let with = format!("{candidate}/24");
            in_namespace(&namespace, move || {
                probe_namespace::ip(&["address", "add", &with, "dev", INTERFACE]).map(drop)
            })
            .await?;
            probing.addresses.insert(candidate);
            return Ok((namespace, link, candidate));
        }
        Err(format!("every address the probe namespace tried in {target}'s subnet answers ARP"))
    }
}

/// Runs `job` in the probe namespace.
async fn in_namespace<T: Send + 'static>(
    namespace: &Namespace,
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    namespace.run(job).await.map_err(|e| e.to_string())?
}

/// Who answers an ARP request for `target` from `link`, as `sender`, within `within`: asked twice, a
/// moment apart, in case one is lost. Each hardware address once, none of `own` (the box's), and
/// [`factory::MOST_ANSWERS`] at most: the probe stops hearing once it has them.
async fn arp(
    namespace: &Namespace,
    link: HardwareAddress,
    sender: Ipv4Addr,
    target: Ipv4Addr,
    within: Duration,
    own: &BTreeSet<HardwareAddress>,
) -> Result<Vec<HardwareAddress>, String> {
    let (fd, index) = in_namespace(namespace, || {
        let socket = probe_namespace::arp_socket(INTERFACE).map_err(|e| format!("the probe's ARP socket: {e}"))?;
        Ok((socket, probe_namespace::index(INTERFACE).map_err(|e| e.to_string())?))
    })
    .await?;
    let socket = PacketSocket::from_fd(fd).map_err(|e| format!("the probe's ARP socket: {e}"))?;
    let request = factory::request(link, sender, target);
    let deadline = tokio::time::Instant::now() + within;
    let mut again = Some(tokio::time::Instant::now() + within / 3);
    socket.send(index, &request).await.map_err(|e| format!("the probe's ARP request: {e}"))?;
    let mut answered = factory::Answers::default();
    while !answered.full() {
        let wake = again.map_or(deadline, |at| at.min(deadline));
        tokio::select! {
            received = socket.receive() => {
                let (_, frame) = received.map_err(|e| format!("the probe's ARP socket: {e}"))?;
                if let Some(who) = factory::reply(&frame, target, own) {
                    answered.hear(who);
                }
            }
            () = tokio::time::sleep_until(wake) => match again.take() {
                Some(_) => socket.send(index, &request).await.map_err(|e| format!("the probe's ARP request: {e}"))?,
                None => break,
            },
        }
    }
    Ok(answered.into_vec())
}

/// Listens at `path`, its file readable and writable by the group of the HAL's own socket,
/// `hal_socket`, as the core is. A socket file left there is replaced.
fn listen(path: &Path, hal_socket: &Path) -> std::io::Result<UnixListener> {
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    match std::fs::metadata(hal_socket) {
        Ok(hal) => {
            if let Err(e) = std::os::unix::fs::chown(path, None, Some(hal.gid())) {
                tracing::warn!("{}: can't give it the group of {}: {e}", path.display(), hal_socket.display());
            }
        }
        Err(e) => tracing::warn!("{}: {e}", hal_socket.display()),
    }
    Ok(listener)
}

/// Removes the relays' sockets a HAL before this one left in `dir`.
fn forget_relays(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_some_and(factory::is_socket) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The relay with `mark`: each connection to `listener` carried to its device, until it is idle for
/// [`factory::IDLE`]. Then its socket goes, and its device's pin, and only then its mark, so a new
/// relay that takes the mark never loses its socket or its pin to this one's closing.
async fn relay(factory: Arc<Factory>, listener: UnixListener, mark: u32, path: PathBuf) {
    loop {
        // Looked at again at least once a minute, since a connection that ends moves it.
        let soon = Instant::now() + Duration::from_secs(60);
        let wake = factory.relays().closes_at(mark).map_or(soon, |closes| closes.min(soon));
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    factory.relays().connected(mark);
                    let factory = factory.clone();
                    tokio::spawn(async move {
                        if let Err(e) = carry(&factory, mark, stream).await {
                            tracing::warn!("relay {mark}: {e}");
                        }
                        factory.relays().ended(mark, Instant::now());
                    });
                }
                Err(e) => {
                    // Out of file descriptors, say: tried again in a moment, not at once.
                    tracing::warn!("relay {mark}: {e}");
                    tokio::time::sleep(ACCEPT_AGAIN_AFTER).await;
                }
            },
            () = tokio::time::sleep_until(wake.into()) => {
                // Nothing else takes a connection for it meanwhile: this is its only listener.
                if factory.relays().idle(mark, Instant::now()) {
                    break;
                }
            }
        }
    }
    let _ = std::fs::remove_file(&path);
    drop(listener);
    unpin(&factory, mark).await;
    factory.relays().close(mark);
    tracing::info!("closed relay {mark}: idle for {} minutes", factory::IDLE.as_secs() / 60);
}

/// Carries one connection to the relay with `mark` to its device, both ways, until either end closes.
async fn carry(factory: &Factory, mark: u32, mut stream: UnixStream) -> Result<(), String> {
    let to = factory.relays().to(mark).ok_or("closed")?;
    let namespace = pin(factory, mark, to).await?;
    let fd = in_namespace(&namespace, move || probe_namespace::tcp_socket(mark).map_err(|e| e.to_string())).await?;
    let socket = TcpSocket::from_std_stream(std::net::TcpStream::from(fd));
    let at = SocketAddr::from((to.address, to.port));
    let mut tcp = tokio::time::timeout(CONNECT_WITHIN, socket.connect(at))
        .await
        .map_err(|_| format!("{at} at {} didn't answer within {CONNECT_WITHIN:?}", to.hardware_address))?
        .map_err(|e| format!("{at} at {}: {e}", to.hardware_address))?;
    tokio::io::copy_bidirectional(&mut stream, &mut tcp).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Routes the relay with `mark`'s connections to `to`'s device alone: its address through its
/// gateway, in its table, the gateway pinned to the device's hardware address. The probe namespace
/// as it is now, which a later probe sets up again when its link went with the bridge.
async fn pin(factory: &Factory, mark: u32, to: To) -> Result<Arc<Namespace>, String> {
    let mut probing = factory.probing.lock().await;
    let namespace = probing.namespace.clone().ok_or("no probe namespace")?;
    let (gateway, table) = (factory::gateway(mark).to_string(), factory::table(mark).to_string());
    let (address, device) = (format!("{}/32", to.address), to.hardware_address.to_string());
    let source = probing
        .addresses
        .iter()
        .find(|a| factory::fits(**a, to.address))
        .ok_or("no source address for this relay")?
        .to_string();
    let ruled = !probing.ruled.insert(mark);
    in_namespace(&namespace, move || {
        #[rustfmt::skip]
        probe_namespace::ip(&[
            "neighbour", "replace", &gateway, "lladdr", &device, "dev", INTERFACE, "nud", "permanent",
        ])?;
        #[rustfmt::skip]
        probe_namespace::ip(&[
            "route", "replace", &address, "via", &gateway, "dev", INTERFACE, "onlink", "src", &source, "table", &table,
        ])?;
        if !ruled {
            probe_namespace::ip(&["rule", "add", "fwmark", &mark.to_string(), "table", &table])?;
        }
        Ok(())
    })
    .await
    .inspect_err(|_| {
        probing.ruled.remove(&mark);
    })?;
    Ok(namespace)
}

/// Takes the relay with `mark`'s pin away, so its gateway reaches no device until a relay has it
/// again.
async fn unpin(factory: &Factory, mark: u32) {
    let probing = factory.probing.lock().await;
    let Some(namespace) = probing.namespace.clone() else { return };
    let gateway = factory::gateway(mark).to_string();
    let unpinned = in_namespace(&namespace, move || {
        probe_namespace::ip(&["neighbour", "delete", &gateway, "dev", INTERFACE]).map(drop)
    })
    .await;
    if let Err(e) = unpinned {
        tracing::debug!("relay {mark}: {e}");
    }
}
