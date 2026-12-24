//! `ping`, for tailscaled: without a network device of its own it answers a ping to a device at home by
//! running the system's `ping` (`-c 1 -W 3 ADDRESS`) and seeing whether it succeeds. A plugin has no
//! programs of the system's, so this one takes that name too ([`crate::daemon`]).
//!
//! It sends one echo request on a ping socket, which needs no privilege where the group may open one
//! (`net.ipv4.ping_group_range`).

use std::{
    io,
    net::{IpAddr, SocketAddr, UdpSocket},
    process::ExitCode,
    time::{Duration, Instant},
};

use rustix::net::{AddressFamily, SocketFlags, SocketType, ipproto, socket_with};

/// How long an answer is waited for, whatever `-W` says: tailscaled always says 3 seconds.
const WAIT: Duration = Duration::from_secs(3);

/// Whether this program was started as `ping`.
pub fn is_asked() -> bool {
    std::env::args_os().next().is_some_and(|name| std::path::Path::new(&name).ends_with("ping"))
}

/// Pings the address its last argument is, once. Success is an answer.
pub fn run() -> ExitCode {
    let address = std::env::args().next_back().and_then(|address| address.parse().ok());
    match address.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput)).and_then(ping) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ping: {e}");
            ExitCode::FAILURE
        }
    }
}

fn ping(address: IpAddr) -> io::Result<()> {
    // The kinds of an echo request and its answer, in ICMP and in ICMPv6.
    let (family, protocol, request, answer) = match address {
        IpAddr::V4(_) => (AddressFamily::INET, ipproto::ICMP, 8, 0),
        IpAddr::V6(_) => (AddressFamily::INET6, ipproto::ICMPV6, 128, 129),
    };
    // A ping socket works as a UDP one does. The kernel fills in the checksum and the identifier, and
    // gives it only the answers to that.
    let socket = UdpSocket::from(socket_with(family, SocketType::DGRAM, SocketFlags::CLOEXEC, Some(protocol))?);
    socket.connect(SocketAddr::new(address, 0))?;
    socket.send(&[request, 0, 0, 0, 0, 0, 0, 1])?;
    let until = Instant::now() + WAIT;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        socket.set_read_timeout(Some(left))?;
        let mut packet = [0; 64];
        if socket.recv(&mut packet)? > 0 && packet[0] == answer {
            return Ok(());
        }
    }
}
