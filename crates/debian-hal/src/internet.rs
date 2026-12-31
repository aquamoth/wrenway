//! The internet check over each line's lease: DNS resolves a check host, and HTTPS opens to it
//! with a certificate the OS trust store verifies. Either of two hosts does, run by two companies, so
//! that one of them being down is never taken for the internet being down (#507). A captive upstream (a
//! certificate the store doesn't know) or a dead modem (no answer) is no internet.
//!
//! The check goes out over sockets bound to the port's interface, never through the default route,
//! and asks the DNS servers the port's own lease named, so it needs nothing else on the box (not
//! the resolver). A bound socket looks up the port's own routing table through the rule the
//! renderer writes for it ([`crate::render::BOUND`]).
//!
//! When to check is pure ([`Schedule`]): at once on a new lease, then every
//! [`PASSING_EVERY`] while it passes and every [`FAILING_EVERY`] while it fails; a phone's, which uses its
//! mobile data, every [`PHONE_PASSING_EVERY`] while it passes, and only while the core says so. The check itself
//! ([`check`]) is a thin edge, on Linux only.
//!
//! A clock far off (a dead battery) fails the certificate's verification. The first port with a
//! lease still becomes the WAN, timesyncd syncs over it, and the next check passes.

pub mod dns;

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use crate::upstream::{Held, LeaseId};

/// The host the check resolves and opens HTTPS to: the host of the release manifest.
pub const CHECK_HOST: &str = "github.com";

/// The host it tries when [`CHECK_HOST`] doesn't answer: another company's, on another network.
pub const OTHER_HOST: &str = "www.cloudflare.com";

/// How long [`CHECK_HOST`] has before [`OTHER_HOST`] is tried beside it.
pub const OTHER_AFTER: Duration = Duration::from_secs(2);

/// How long the whole check may take.
pub const WITHIN: Duration = Duration::from_secs(5);

/// How soon a port is checked again after its check passed.
pub const PASSING_EVERY: Duration = Duration::from_secs(10);

/// How soon a phone in use is, when that is longer.
pub const PHONE_PASSING_EVERY: Duration = Duration::from_secs(30);

/// What [`PASSING_EVERY`] is called in the HAL's environment, in seconds, for the behaviour suite.
/// The image never sets it.
pub const PASSING_EVERY_VARIABLE: &str = "WRENWAY_HAL_INTERNET_PASSING_EVERY";

/// How soon a port is checked again after its check failed.
pub const FAILING_EVERY: Duration = Duration::from_secs(5);

/// What [`FAILING_EVERY`] is called in the HAL's environment, in seconds, for the behaviour suite.
/// The image never sets it.
pub const FAILING_EVERY_VARIABLE: &str = "WRENWAY_HAL_INTERNET_FAILING_EVERY";

/// The interval in `value`, or `default` when unset or not a positive whole number of seconds.
pub fn every(value: Option<&str>, default: Duration) -> Duration {
    match value.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(seconds) if seconds > 0 => Duration::from_secs(seconds),
        _ => default,
    }
}

/// How long each DNS server has to answer.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(2);

/// How long the HTTPS connection has to open, and then its TLS handshake has to finish.
pub const OPEN_WITHIN: Duration = Duration::from_secs(3);

/// When each port's lease is checked next.
#[derive(Debug)]
pub struct Schedule {
    planned: BTreeMap<u32, Planned>,
    passing_every: Duration,
    failing_every: Duration,
}

impl Default for Schedule {
    fn default() -> Self {
        Self::with_intervals(PASSING_EVERY, FAILING_EVERY)
    }
}

#[derive(Debug)]
struct Planned {
    lease: LeaseId,
    /// When it is checked next; none while a check runs.
    next: Option<Instant>,
}

impl Schedule {
    /// A schedule repeating passing checks every `passing_every` and failing ones every
    /// `failing_every`.
    pub fn with_intervals(passing_every: Duration, failing_every: Duration) -> Self {
        Schedule { planned: BTreeMap::new(), passing_every, failing_every }
    }

    /// The leases among `held` to check at `now`, each taken as running until it [`ended`]. A new
    /// lease is checked at once; a port that holds no lease is forgotten.
    ///
    /// [`ended`]: Schedule::ended
    pub fn due(&mut self, held: &[Held], now: Instant) -> Vec<Held> {
        self.planned.retain(|port, _| held.iter().any(|h| h.port == *port));
        let mut due = Vec::new();
        for h in held {
            let lease = LeaseId::from(&h.lease);
            let planned = self.planned.entry(h.port).or_insert(Planned { lease, next: Some(now) });
            if planned.lease != lease {
                *planned = Planned { lease, next: Some(now) };
            }
            if planned.next.is_some_and(|next| next <= now) {
                planned.next = None;
                due.push(h.clone());
            }
        }
        due
    }

    /// The check of `lease` on `port` ended at `now`, and `passed` or not. One of a lease the port
    /// no longer holds changes nothing.
    pub fn ended(&mut self, port: u32, lease: LeaseId, passed: bool, now: Instant) {
        if let Some(planned) = self.planned.get_mut(&port).filter(|p| p.lease == lease) {
            let passing_every = match port >= wrenway_hal::MOBILE_FROM && self.passing_every == PASSING_EVERY {
                true => PHONE_PASSING_EVERY,
                false => self.passing_every,
            };
            planned.next = Some(now + if passed { passing_every } else { self.failing_every });
        }
    }
}

/// Checks the internet over the lease `held`: a check host resolved by the lease's DNS servers,
/// then HTTPS to it, verified against the OS trust store, all over sockets bound to its interface.
/// It passes when either host does. Says why the first fails when both do.
#[cfg(target_os = "linux")]
pub async fn check(held: &Held) -> Result<(), String> {
    let host = |host| linux::check(host, &held.interface, &held.dns);
    either(host(CHECK_HOST), host(OTHER_HOST)).await
}

/// Runs `first`, and `other` too once `first` failed or [`OTHER_AFTER`] passed: done as one passes, or
/// after [`WITHIN`].
async fn either(
    first: impl Future<Output = Result<(), String>>,
    other: impl Future<Output = Result<(), String>>,
) -> Result<(), String> {
    let mut first = std::pin::pin!(first);
    let mut why = None;
    let both = async {
        match tokio::time::timeout(OTHER_AFTER, &mut first).await {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(e)) => why = Some(e),
            Err(_) => {}
        }
        let mut other = std::pin::pin!(other);
        if why.is_none() {
            tokio::select! {
                passed = &mut first => match passed {
                    Ok(()) => return Ok(()),
                    Err(e) => why = Some(e),
                },
                passed = &mut other => match passed {
                    Ok(()) => return Ok(()),
                    Err(_) => return first.await,
                },
            }
        }
        other.await
    };
    let done = tokio::time::timeout(WITHIN, both).await;
    match done {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(why.unwrap_or(e)),
        Err(_) => Err(why.unwrap_or_else(|| format!("neither host answered within {} s", WITHIN.as_secs()))),
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux::{connect, resolve};

#[cfg(not(target_os = "linux"))]
pub async fn check(_: &Held) -> Result<(), String> {
    Err("the internet check runs on Linux only".into())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        hash::{BuildHasher, RandomState},
        net::{Ipv4Addr, SocketAddr},
        sync::Arc,
        time::Instant,
    };

    use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
    use tokio::{
        net::{TcpSocket, TcpStream, UdpSocket},
        time::timeout,
    };
    use tokio_rustls::TlsConnector;

    use super::{ANSWER_WITHIN, OPEN_WITHIN, dns};

    pub async fn check(host: &str, interface: &str, servers: &[Ipv4Addr]) -> Result<(), String> {
        let addresses = resolve(host, interface, servers).await?;
        let to = SocketAddr::from((addresses[0], 443));
        let tcp = timeout(OPEN_WITHIN, connect(interface, to))
            .await
            .map_err(|_| format!("HTTPS to {to} didn't open within {} s", OPEN_WITHIN.as_secs()))?
            .map_err(|e| format!("HTTPS to {to}: {e}"))?;
        let connector = TlsConnector::from(trusted()?);
        let name = ServerName::try_from(host.to_string()).expect("a DNS name");
        timeout(OPEN_WITHIN, connector.connect(name, tcp))
            .await
            .map_err(|_| format!("HTTPS to {to} didn't finish its handshake within {} s", OPEN_WITHIN.as_secs()))?
            .map_err(|e| format!("HTTPS to {to}: {e}"))?;
        Ok(())
    }

    /// The addresses of `host`, from the first of `servers` that gives some, asked over `interface`.
    pub(crate) async fn resolve(host: &str, interface: &str, servers: &[Ipv4Addr]) -> Result<Vec<Ipv4Addr>, String> {
        if servers.is_empty() {
            return Err("the lease names no DNS server".into());
        }
        let mut why = Vec::new();
        for &server in servers {
            match timeout(ANSWER_WITHIN, ask(host, interface, server)).await {
                Ok(Ok(addresses)) => return Ok(addresses),
                Ok(Err(e)) => why.push(format!("DNS server {server}: {e}")),
                Err(_) => why.push(format!("DNS server {server} didn't answer within {} s", ANSWER_WITHIN.as_secs())),
            }
        }
        Err(why.join("; "))
    }

    /// Asks `server` for `host`'s A records, over a socket bound to `interface`.
    async fn ask(host: &str, interface: &str, server: Ipv4Addr) -> Result<Vec<Ipv4Addr>, String> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.map_err(|e| e.to_string())?;
        socket.bind_device(Some(interface.as_bytes())).map_err(|e| format!("can't bind to {interface}: {e}"))?;
        socket.connect((server, 53)).await.map_err(|e| e.to_string())?;
        let id = RandomState::new().hash_one(Instant::now()) as u16;
        socket.send(&dns::query(id, host)).await.map_err(|e| e.to_string())?;
        let mut buffer = [0u8; 1500];
        loop {
            let length = socket.recv(&mut buffer).await.map_err(|e| e.to_string())?;
            if let Some(addresses) = dns::answer(id, &buffer[..length])? {
                return Ok(addresses);
            }
        }
    }

    /// A TCP connection to `to`, over a socket bound to `interface`.
    pub(crate) async fn connect(interface: &str, to: SocketAddr) -> std::io::Result<TcpStream> {
        let socket = TcpSocket::new_v4()?;
        socket.bind_device(Some(interface.as_bytes()))?;
        socket.connect(to).await
    }

    /// TLS that trusts what the OS trust store holds now, read afresh for each check.
    fn trusted() -> Result<Arc<ClientConfig>, String> {
        let found = rustls_native_certs::load_native_certs();
        let mut roots = RootCertStore::empty();
        let (added, _) = roots.add_parsable_certificates(found.certs);
        if added == 0 {
            let why: Vec<String> = found.errors.iter().map(ToString::to_string).collect();
            return Err(format!("the OS trust store holds no certificate {}", why.join("; ")).trim().into());
        }
        let config = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Arc::new(config))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::readback::networkd::Lease;

    fn held(port: u32, address: &str) -> Held {
        let lease = Lease {
            address: address.parse().unwrap(),
            prefix: 24,
            gateway: None,
            server: Some("198.51.100.1".parse().unwrap()),
        };
        Held { port, interface: format!("wp{port}"), lease, dns: vec![] }
    }

    fn ports(due: &[Held]) -> Vec<u32> {
        due.iter().map(|h| h.port).collect()
    }

    #[test]
    fn a_new_lease_is_checked_at_once_and_not_again_while_its_check_runs() {
        let mut schedule = Schedule::default();
        let start = Instant::now();
        let leases = [held(1, "198.51.100.150"), held(3, "198.51.100.151")];

        let first = schedule.due(&leases, start);
        let running = schedule.due(&leases, start + Duration::from_secs(60));

        assert_eq!(ports(&first), [1, 3]);
        assert_eq!(ports(&running), Vec::<u32>::new());
    }

    #[test]
    fn a_passing_check_is_repeated_less_often_than_a_failing_one() {
        let mut schedule = Schedule::default();
        let start = Instant::now();
        let leases = [held(1, "198.51.100.150"), held(3, "198.51.100.151")];
        let at = |seconds| start + Duration::from_secs(seconds);
        schedule.due(&leases, at(0));
        schedule.ended(1, LeaseId::from(&leases[0].lease), true, at(1));
        schedule.ended(3, LeaseId::from(&leases[1].lease), false, at(1));

        assert_eq!(ports(&schedule.due(&leases, at(5))), Vec::<u32>::new());
        assert_eq!(ports(&schedule.due(&leases, at(6))), [3]);
        assert_eq!(ports(&schedule.due(&leases, at(10))), Vec::<u32>::new());
        assert_eq!(ports(&schedule.due(&leases, at(11))), [1]);
    }

    #[test]
    fn a_phones_passing_check_is_repeated_less_often_than_a_ports_since_it_uses_mobile_data() {
        let mut schedule = Schedule::default();
        let start = Instant::now();
        let leases = [held(101, "192.0.2.150")];
        schedule.due(&leases, start);
        schedule.ended(101, LeaseId::from(&leases[0].lease), true, start);

        assert_eq!(ports(&schedule.due(&leases, start + Duration::from_secs(29))), Vec::<u32>::new());
        assert_eq!(ports(&schedule.due(&leases, start + PHONE_PASSING_EVERY)), [101]);
    }

    async fn after(seconds: u64, result: Result<(), String>) -> Result<(), String> {
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        result
    }

    fn no(why: &str) -> Result<(), String> {
        Err(why.into())
    }

    #[tokio::test(start_paused = true)]
    async fn either_host_answering_is_internet_and_neither_is_none() {
        assert_eq!(either(after(1, Ok(())), after(9, no("never asked"))).await, Ok(()));
        assert_eq!(either(after(0, no("refused")), after(1, Ok(()))).await, Ok(()));
        assert_eq!(either(after(60, Ok(())), after(1, Ok(()))).await, Ok(()), "a host that is slow");
        assert_eq!(either(after(3, Ok(())), after(0, no("refused"))).await, Ok(()), "the first after all");
        assert_eq!(either(after(0, no("refused")), after(0, no("refused too"))).await, no("refused"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_check_with_no_answer_ends_in_time_to_check_again() {
        let start = tokio::time::Instant::now();

        let result = either(after(60, Ok(())), after(60, Ok(()))).await;

        assert_eq!(result, no("neither host answered within 5 s"));
        assert_eq!(start.elapsed(), WITHIN);
    }

    #[test]
    fn another_lease_or_one_back_after_a_gap_is_checked_at_once() {
        let mut schedule = Schedule::default();
        let start = Instant::now();
        let first = held(1, "198.51.100.150");
        schedule.due(std::slice::from_ref(&first), start);
        schedule.ended(1, LeaseId::from(&first.lease), true, start);

        let readdressed = schedule.due(&[held(1, "198.51.100.152")], start);
        schedule.due(&[], start);
        let back = schedule.due(std::slice::from_ref(&first), start);

        assert_eq!(ports(&readdressed), [1]);
        assert_eq!(ports(&back), [1]);
    }

    #[test]
    fn the_end_of_a_check_of_a_lease_the_port_no_longer_holds_changes_nothing() {
        let mut schedule = Schedule::default();
        let start = Instant::now();
        let old = held(1, "198.51.100.150");
        schedule.due(std::slice::from_ref(&old), start);
        let new = held(1, "198.51.100.152");
        schedule.due(std::slice::from_ref(&new), start);

        schedule.ended(1, LeaseId::from(&old.lease), true, start);

        assert_eq!(
            ports(&schedule.due(std::slice::from_ref(&new), start + Duration::from_secs(60))),
            Vec::<u32>::new()
        );
    }

    #[test]
    fn check_intervals_keep_their_defaults_unless_the_environment_names_others() {
        assert_eq!(every(None, PASSING_EVERY), PASSING_EVERY);
        assert_eq!(every(Some("2"), PASSING_EVERY), Duration::from_secs(2));
        assert_eq!(every(Some("0"), PASSING_EVERY), PASSING_EVERY);
        assert_eq!(every(Some("soon"), FAILING_EVERY), FAILING_EVERY);
        let mut schedule = Schedule::with_intervals(Duration::from_secs(2), Duration::from_secs(1));
        let start = Instant::now();
        let leases = [held(1, "198.51.100.150")];
        schedule.due(&leases, start);
        schedule.ended(1, LeaseId::from(&leases[0].lease), true, start);
        assert_eq!(ports(&schedule.due(&leases, start + Duration::from_secs(1))), Vec::<u32>::new());
        assert_eq!(ports(&schedule.due(&leases, start + Duration::from_secs(2))), [1]);
    }
}
