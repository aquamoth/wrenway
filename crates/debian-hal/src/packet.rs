//! The packet sockets (Linux): an `AF_PACKET` socket on `ETH_P_ALL`, on every interface, for the
//! probe and for hearing. A thin edge: what a frame says is [`crate::probe`]'s and
//! [`crate::hearing`]'s business.
//!
//! A frame that comes in on a port in the bridge is handed to the bridge, and never reaches a
//! socket of one protocol, such as a DHCP client's `ETH_P_IP` one. A socket on `ETH_P_ALL` sees it
//! before the bridge does, and before the `netdev` chains. A filter in the kernel lets only what the
//! socket's user wants through, so the HAL never wakes for the rest of the box's traffic: for the
//! probe, IPv4 UDP to port 68 (DHCP replies, [`DHCP_REPLIES`]); for hearing, frames from someone not
//! heard yet. The socket sends whole frames, out of one interface.

use std::{
    io,
    mem::{size_of, zeroed},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

use tokio::io::{Interest, unix::AsyncFd};

/// A frame the socket read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Received {
    /// The interface it came through, by index.
    pub index: u32,
    /// Whether the box sent it, rather than received it.
    pub outgoing: bool,
}

/// A packet socket.
pub struct PacketSocket(AsyncFd<OwnedFd>);

/// `ip and udp dst port 68`, as `tcpdump -dd` compiles it: IPv4, UDP, no fragment but the first,
/// to port 68. The probe's filter.
pub const DHCP_REPLIES: [(u16, u8, u8, u32); 11] = [
    (0x28, 0, 0, 0x0000_000c),
    (0x15, 0, 8, 0x0000_0800),
    (0x30, 0, 0, 0x0000_0017),
    (0x15, 0, 6, 0x0000_0011),
    (0x28, 0, 0, 0x0000_0014),
    (0x45, 4, 0, 0x0000_1fff),
    (0xb1, 0, 0, 0x0000_000e),
    (0x48, 0, 0, 0x0000_0010),
    (0x15, 0, 1, 0x0000_0044),
    (0x06, 0, 0, 0x0004_0000),
    (0x06, 0, 0, 0x0000_0000),
];

impl PacketSocket {
    /// Opens the socket, with `filter` (as `tcpdump -dd` writes one). It needs `CAP_NET_RAW`.
    pub fn open(filter: &[(u16, u8, u8, u32)]) -> io::Result<Self> {
        let all = (libc::ETH_P_ALL as u16).to_be();
        // SAFETY: plain system calls on a descriptor this function owns; each result is checked.
        let fd = unsafe {
            let fd = libc::socket(
                libc::AF_PACKET,
                libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                i32::from(all),
            );
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            OwnedFd::from_raw_fd(fd)
        };
        attach(&fd, filter)?;
        // SAFETY: an `OwnedFd` keeps its descriptor open, and the same, until it is dropped.
        let fd = unsafe { AsyncFd::register(fd) }.map_err(|e| e.into_parts().1)?;
        Ok(PacketSocket(fd))
    }

    /// Replaces the socket's filter with `filter`.
    pub fn set_filter(&self, filter: &[(u16, u8, u8, u32)]) -> io::Result<()> {
        attach(self.0.get_ref(), filter)
    }

    /// Reads the next frame: where it came from, and the frame.
    pub async fn receive(&self) -> io::Result<(Received, Vec<u8>)> {
        // A DHCP reply fits in one Ethernet frame.
        let mut buffer = vec![0; 2048];
        let received = self
            .0
            .async_io(Interest::READABLE, |fd| {
                // SAFETY: `from` is a `sockaddr_ll` the kernel fills, `buffer` is ours to write.
                let mut from: libc::sockaddr_ll = unsafe { zeroed() };
                let mut size = size_of::<libc::sockaddr_ll>() as libc::socklen_t;
                let length = unsafe {
                    libc::recvfrom(
                        fd.as_raw_fd(),
                        buffer.as_mut_ptr().cast(),
                        buffer.len(),
                        0,
                        (&raw mut from).cast(),
                        &mut size,
                    )
                };
                if length < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok((
                    Received { index: from.sll_ifindex as u32, outgoing: from.sll_pkttype == libc::PACKET_OUTGOING },
                    length as usize,
                ))
            })
            .await?;
        let (received, length) = received;
        buffer.truncate(length);
        Ok((received, buffer))
    }

    /// Sends `frame`, a whole Ethernet frame, out of the interface `index`.
    pub async fn send(&self, index: u32, frame: &[u8]) -> io::Result<()> {
        // SAFETY: an all-zero `sockaddr_ll` is valid; the fields that matter are set below.
        let mut to: libc::sockaddr_ll = unsafe { zeroed() };
        to.sll_family = libc::AF_PACKET as u16;
        to.sll_protocol = (libc::ETH_P_IP as u16).to_be();
        to.sll_ifindex = index as i32;
        to.sll_halen = 6;
        to.sll_addr[..6].copy_from_slice(&frame[..6]);
        self.0
            .async_io(Interest::WRITABLE, |fd| {
                // SAFETY: `frame` and `to` are valid for the call.
                let sent = unsafe {
                    libc::sendto(
                        fd.as_raw_fd(),
                        frame.as_ptr().cast(),
                        frame.len(),
                        0,
                        (&raw const to).cast(),
                        size_of::<libc::sockaddr_ll>() as libc::socklen_t,
                    )
                };
                if sent < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
            })
            .await
    }
}

/// Attaches `filter` to the socket `fd`, in place of the one it had.
fn attach(fd: &OwnedFd, filter: &[(u16, u8, u8, u32)]) -> io::Result<()> {
    let mut program: Vec<libc::sock_filter> =
        filter.iter().map(|&(code, jt, jf, k)| libc::sock_filter { code, jt, jf, k }).collect();
    let len = u16::try_from(program.len()).map_err(|_| io::Error::other("a filter of more than 65535 instructions"))?;
    let filter = libc::sock_fprog { len, filter: program.as_mut_ptr() };
    // SAFETY: `filter` points at `program`, which outlives the call; the kernel copies it.
    let attached = unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_ATTACH_FILTER,
            (&raw const filter).cast(),
            size_of::<libc::sock_fprog>() as libc::socklen_t,
        )
    };
    if attached < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
