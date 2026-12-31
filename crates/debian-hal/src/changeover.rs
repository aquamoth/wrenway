//! Changing from one line to another (#507): the box's address on each line, the lines it has just left,
//! and which of the kernel's connections went out on one (pure).
//!
//! A connection goes out as the box's address on its line, so it can't go on over another. When the core
//! hands a networks area that no longer has a line it had ([`Changeover::handed`]), what is open on that
//! line is ended: for [`RESET_FOR`] the firewall answers each TCP packet of it with a reset, so that the
//! device opens it again at once, on the line in use; then the kernel forgets it. What isn't TCP has
//! nobody to tell, and is forgotten at once: its next packet goes out on the line in use.

use std::{
    collections::BTreeMap,
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_hal::Networks;

use crate::{
    netlink::{NETFILTER_HEADER, attribute, attributes, message, messages},
    upstream::Held,
};

/// How long the TCP connections of a line that was left are answered with a reset.
pub const RESET_FOR: Duration = Duration::from_secs(5);

/// What the HAL remembers of changing lines.
#[derive(Debug, Default)]
pub struct Changeover {
    /// The box's address on each line, by its number, as last leased.
    leased: BTreeMap<u32, Ipv4Addr>,
    /// Each line it has just left: its number, the box's address there, and when.
    left: Vec<(u32, Ipv4Addr, Instant)>,
}

/// What is to be done about the lines left, now.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Due {
    /// The box's addresses on the lines whose connections the kernel forgets, but for TCP's.
    pub datagrams: Vec<Ipv4Addr>,
    /// Those whose connections it forgets, every one. They are no longer among [`Changeover::left`].
    pub everything: Vec<Ipv4Addr>,
}

impl Changeover {
    /// The leases the lines hold now. Says whether the box's address on one of `lines` is another.
    pub fn leases(&mut self, held: &[Held], lines: [Option<u32>; 2]) -> bool {
        let mut changed = false;
        for held in held {
            let before = self.leased.insert(held.port, held.lease.address);
            changed |= before != Some(held.lease.address) && lines.contains(&Some(held.port));
        }
        changed
    }

    /// The box's address on each line, as last leased.
    pub fn leased(&self) -> &BTreeMap<u32, Ipv4Addr> {
        &self.leased
    }

    /// The core handed `after`, and `before` stood: every line of `before` that isn't in `after` is left
    /// `now`.
    pub fn handed(&mut self, before: Option<&Networks>, after: &Networks, now: Instant) {
        let kept = [after.wan, after.leaving];
        self.left.retain(|(line, ..)| !kept.contains(&Some(*line)));
        let Some(before) = before else { return };
        for line in [before.wan, before.leaving].into_iter().flatten().filter(|line| !kept.contains(&Some(*line))) {
            if let Some(address) = self.leased.get(&line) {
                self.left.push((line, *address, now));
            }
        }
    }

    /// The box's addresses on the lines it has just left, whose TCP connections are answered with a reset.
    pub fn left(&self) -> Vec<Ipv4Addr> {
        self.left.iter().map(|(_, address, _)| *address).collect()
    }

    /// What is to be done `now`, asked every second or so.
    pub fn due(&mut self, now: Instant) -> Due {
        let mut due = Due::default();
        self.left.retain(|(_, address, since)| {
            let over = now.saturating_duration_since(*since) >= RESET_FOR;
            if over { &mut due.everything } else { &mut due.datagrams }.push(*address);
            !over
        });
        due
    }
}

/// The message of `NFNL_SUBSYS_CTNETLINK` that is a connection as listed, and the one that asks the kernel
/// to forget one.
const CONNECTION: u16 = 1 << 8;
const FORGET: u16 = 1 << 8 | 2;
const REQUEST: u16 = 1;
const AF_INET: u8 = 2;
const TCP: u8 = 6;

/// What asks the kernel to forget each connection in `datagram`, part of its list of them, that went out as
/// one of `due`'s addresses.
pub fn forgetting(datagram: &[u8], due: &Due) -> Vec<Vec<u8>> {
    let listed = messages(datagram).into_iter().filter(|(kind, _)| *kind == CONNECTION);
    listed.filter_map(|(_, connection)| forget(connection.get(NETFILTER_HEADER..)?, due)).collect()
}

fn forget(connection: &[u8], due: &Due) -> Option<Vec<u8>> {
    const ORIGINAL: u16 = 1;
    const REPLY: u16 = 2;
    const NESTED: u16 = 0x8000;
    let parts = attributes(connection);
    let part = |kind| parts.iter().find(|(k, _)| *k == kind).map(|(_, value)| *value);
    let original = part(ORIGINAL)?;
    let (out_as, protocol) = answers_to(part(REPLY)?)?;
    let forgotten = due.everything.contains(&out_as) || (protocol != TCP && due.datagrams.contains(&out_as));
    let payload = || [vec![AF_INET, 0, 0, 0], attribute(NESTED | ORIGINAL, original)].concat();
    forgotten.then(|| message(FORGET, REQUEST, &payload()))
}

/// The address the answers of a connection go to, and its protocol, from its reply tuple.
fn answers_to(tuple: &[u8]) -> Option<(Ipv4Addr, u8)> {
    const ADDRESSES: u16 = 1;
    const PROTOCOL: u16 = 2;
    const DESTINATION: u16 = 2;
    const NUMBER: u16 = 1;
    let of = |bytes, kind| attributes(bytes).into_iter().find(|(k, _)| *k == kind).map(|(_, value)| value);
    let address: [u8; 4] = of(of(tuple, ADDRESSES)?, DESTINATION)?.try_into().ok()?;
    Some((address.into(), *of(of(tuple, PROTOCOL)?, NUMBER)?.first()?))
}

/// Has the kernel forget the connections that are `due`.
#[cfg(target_os = "linux")]
pub async fn end(due: &Due) -> std::io::Result<()> {
    use crate::{
        netlink::socket::Socket,
        servers::kernel::{Told, list_connections, told},
    };

    /// How long the kernel's list may take.
    const WITHIN: Duration = Duration::from_secs(5);
    let mut socket = Socket::netfilter()?.with_room_for(4 << 20)?;
    socket.send(&list_connections())?;
    let mut asked = Vec::new();
    let listing = async {
        loop {
            let datagram = socket.receive().await?;
            asked.extend(forgetting(datagram, due));
            for told in told(datagram) {
                match told {
                    Told::End => return Ok(()),
                    Told::Refused(number) => return Err(std::io::Error::from_raw_os_error(number)),
                    Told::Open(_) | Told::Closed(_) => {}
                }
            }
        }
    };
    tokio::time::timeout(WITHIN, listing).await.map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))??;
    // One that ended by itself meanwhile is refused, which is as well: no answer is asked for.
    asked.iter().try_for_each(|message| socket.send(message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::readback::networkd::Lease;

    const PHONE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 20);
    const PORT: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 20);

    fn held(port: u32, address: Ipv4Addr) -> Held {
        let lease = Lease { address, prefix: 24, gateway: None, server: None };
        Held { port, interface: format!("wp{port}"), lease, dns: vec![] }
    }

    fn on(wan: Option<u32>, leaving: Option<u32>) -> Networks {
        Networks { wan, leaving, ..Networks::default() }
    }

    fn known() -> Changeover {
        let mut changeover = Changeover::default();
        changeover.leases(&[held(1, PORT), held(101, PHONE)], [Some(1), None]);
        changeover
    }

    #[test]
    fn a_line_is_left_once_it_is_neither_in_use_nor_being_left() {
        let mut changeover = known();
        let now = Instant::now();

        changeover.handed(Some(&on(Some(101), None)), &on(Some(1), Some(101)), now);
        assert!(changeover.left().is_empty());
        changeover.handed(Some(&on(Some(1), Some(101))), &on(Some(1), None), now);

        assert_eq!(changeover.left(), [PHONE]);
    }

    #[test]
    fn what_isnt_tcp_is_forgotten_at_once_and_everything_once_the_resets_are_over() {
        let mut changeover = known();
        let now = Instant::now();
        changeover.handed(Some(&on(Some(1), None)), &on(Some(101), None), now);

        let first = changeover.due(now);
        let last = changeover.due(now + RESET_FOR);

        assert_eq!(first, Due { datagrams: vec![PORT], everything: vec![] });
        assert_eq!(last, Due { datagrams: vec![], everything: vec![PORT] });
        assert!(changeover.left().is_empty());
    }

    #[test]
    fn a_line_in_use_again_is_no_longer_left() {
        let mut changeover = known();
        let now = Instant::now();
        changeover.handed(Some(&on(Some(101), None)), &on(Some(1), None), now);

        changeover.handed(Some(&on(Some(1), None)), &on(Some(101), None), now);

        assert_eq!(changeover.left(), [PORT]);
    }

    #[test]
    fn only_another_address_on_a_line_that_counts_is_news() {
        let mut changeover = known();
        let elsewhere = Ipv4Addr::new(192, 0, 2, 21);

        assert!(!changeover.leases(&[held(1, PORT)], [Some(1), Some(101)]));
        assert!(changeover.leases(&[held(101, elsewhere)], [Some(1), Some(101)]));
        assert!(!changeover.leases(&[held(101, PHONE)], [Some(1), None]));
    }

    const NESTED: u16 = 0x8000;

    fn tuple(kind: u16, protocol: u8, from: [u8; 4], to: [u8; 4]) -> Vec<u8> {
        let addresses = attribute(NESTED | 1, &[attribute(1, &from), attribute(2, &to)].concat());
        let ports = attribute(NESTED | 2, &attribute(1, &[protocol]));
        attribute(NESTED | kind, &[addresses, ports].concat())
    }

    fn connection(protocol: u8, out_as: Ipv4Addr) -> Vec<u8> {
        let (device, server) = ([192, 168, 1, 10], [203, 0, 113, 7]);
        let tuples = [tuple(1, protocol, device, server), tuple(2, protocol, server, out_as.octets())].concat();
        message(CONNECTION, 0, &[vec![AF_INET, 0, 0, 0], tuples].concat())
    }

    #[test]
    fn the_kernel_forgets_a_connection_by_its_own_words_for_it() {
        let udp = connection(17, PHONE);
        let listed = [connection(TCP, PHONE), udp, connection(17, PORT)].concat();
        let datagrams = Due { datagrams: vec![PHONE], everything: vec![] };
        let everything = Due { datagrams: vec![], everything: vec![PHONE] };

        let forgotten = forgetting(&listed, &datagrams);

        let device_to_server = tuple(1, 17, [192, 168, 1, 10], [203, 0, 113, 7]);
        assert_eq!(forgotten, [message(FORGET, REQUEST, &[vec![AF_INET, 0, 0, 0], device_to_server].concat())]);
        assert_eq!(forgetting(&listed, &everything).len(), 2);
    }
}
