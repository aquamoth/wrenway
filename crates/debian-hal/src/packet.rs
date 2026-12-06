//! The packet sockets (Linux): an `AF_PACKET` socket on `ETH_P_ALL`, on every interface, for the
//! probe and for hearing. A thin edge: what a frame says is [`crate::probe`]'s and
//! [`crate::hearing`]'s business.
//!
//! A frame that comes in on a port in the bridge is handed to the bridge, and never reaches a
//! socket of one protocol, such as a DHCP client's `ETH_P_IP` one. A socket on `ETH_P_ALL` sees it
//! before the bridge does, and before the `netdev` chains. A filter in the kernel lets only what the
//! socket's user wants through, so the HAL never wakes for the rest of the box's traffic: for the
//! probe, DHCP replies and the renewals the HAL may refuse ([`DHCP_REPLIES_AND_RENEWALS`]); for
//! hearing, frames from someone not heard yet; for the dropped VLANs, tagged frames on a served port
//! that doesn't carry their VLAN ([`crate::dropped_vlans`]). The socket sends whole frames, out of one
//! interface.

use std::{
    io,
    mem::{size_of, zeroed},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

use tokio::io::{Interest, unix::AsyncFd};

use crate::bpf::{Instruction, JEQ, JSET, LD_B_ABS, LD_H_ABS, LD_H_IND, LD_W_ABS, LDX_B_MSH, RET, VLAN_TAG_PRESENT};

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

/// The probe's filter ([`crate::probe`]): IPv4 UDP, no fragment but the first, to port 68 (DHCP
/// replies, the offers that answer the probe among them, as `tcpdump -dd 'ip and udp dst port 68'`
/// compiles it), or to port 67, untagged and not to the broadcast address (a device renewing its
/// lease with one server, which the HAL may refuse, [`crate::renewal`]). Who sent it, and whether
/// the box did, is the probe's to tell.
pub const DHCP_REPLIES_AND_RENEWALS: [Instruction; 16] = [
    (LD_H_ABS, 0, 0, 12),
    (JEQ, 0, 13, 0x0800),
    (LD_B_ABS, 0, 0, 23),
    (JEQ, 0, 11, 17),
    (LD_H_ABS, 0, 0, 20),
    (JSET, 9, 0, 0x1fff),
    (LDX_B_MSH, 0, 0, 14),
    (LD_H_IND, 0, 0, 16),
    (JEQ, 5, 0, 68),
    (JEQ, 0, 5, 67),
    (LD_W_ABS, 0, 0, 30),
    (JEQ, 3, 0, 0xffff_ffff),
    (LD_W_ABS, 0, 0, VLAN_TAG_PRESENT),
    (JEQ, 0, 1, 0),
    (RET, 0, 0, 0x0004_0000),
    (RET, 0, 0, 0),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bpf::{Packet, run};

    /// A frame of `udp`'s first eight bytes (source and destination port) to `destination`, as the
    /// filter sees it, tagged with `tag` or not.
    fn udp(destination: [u8; 4], port: u16, tag: Option<u16>) -> Packet {
        let mut bytes = vec![0u8; 14 + 20 + 8];
        bytes[12..14].copy_from_slice(&[0x08, 0x00]);
        bytes[14] = 0x45;
        bytes[14 + 9] = 17;
        bytes[14 + 16..14 + 20].copy_from_slice(&destination);
        bytes[14 + 20 + 2..14 + 20 + 4].copy_from_slice(&port.to_be_bytes());
        Packet { bytes, pkttype: 0, ifindex: 3, tag }
    }

    #[test]
    fn the_probes_filter_lets_through_dhcp_replies_and_untagged_unicast_requests() {
        let through = |packet: Packet| run(&DHCP_REPLIES_AND_RENEWALS, &packet) > 0;
        let server = [192, 0, 2, 1];

        assert!(through(udp([255; 4], 68, None)), "a reply to everyone");
        assert!(through(udp([192, 0, 2, 150], 68, Some(10))), "a reply on a VLAN");
        assert!(through(udp(server, 67, None)), "a renewal");
        assert!(!through(udp(server, 67, Some(10))), "a renewal on a VLAN");
        assert!(!through(udp([255; 4], 67, None)), "a request to everyone");
        assert!(!through(udp(server, 53, None)), "DNS");
        let mut fragment = udp(server, 67, None);
        fragment.bytes[14 + 7] = 0x01;
        assert!(!through(fragment), "a fragment but the first");
        let mut tcp = udp(server, 67, None);
        tcp.bytes[14 + 9] = 6;
        assert!(!through(tcp), "TCP");
        let mut arp = udp(server, 67, None);
        arp.bytes[12..14].copy_from_slice(&[0x08, 0x06]);
        assert!(!through(arp), "ARP");
    }
}
