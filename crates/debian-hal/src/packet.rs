//! The packet sockets (Linux): an `AF_PACKET` socket on `ETH_P_ALL`, on every interface, for the
//! probe, for hearing, for the dropped VLANs and for LLDP. A thin edge: what a frame says is
//! [`crate::probe`]'s, [`crate::hearing`]'s, [`crate::dropped_vlans`]' and [`crate::lldp`]'s business.
//!
//! A frame that comes in on a port in the bridge is handed to the bridge, and never reaches a
//! socket of one protocol, such as a DHCP client's `ETH_P_IP` one. A socket on `ETH_P_ALL` sees it
//! before the bridge does, and before the `netdev` chains. A filter in the kernel lets only what the
//! socket's user wants through, so the HAL never wakes for the rest of the box's traffic: for the
//! probe, DHCP replies, the renewals the HAL may refuse and a device's requests for an address
//! ([`DHCP_REPLIES_AND_REQUESTS`]), each with its VLAN tag, so that a reply on a VLAN is told apart
//! (#319); for hearing, frames from someone not heard yet; for the dropped
//! VLANs, tagged frames on a served port that doesn't carry their VLAN ([`crate::dropped_vlans`]); for
//! LLDP, its frames that came in ([`crate::lldp::FILTER`]).
//! The socket sends whole frames, out of one interface. The probe namespace's ARP socket is one too,
//! opened there ([`PacketSocket::from_fd`]).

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
    /// The VLAN tag it came with (its TCI), which the kernel took off the frame, on a socket opened
    /// with [`PacketSocket::open_telling_tags`]; `None` on any other.
    pub tag: Option<u16>,
}

/// A packet socket.
pub struct PacketSocket(AsyncFd<OwnedFd>);

/// The probe's filter ([`crate::probe`]): IPv4 UDP, no fragment but the first, to port 68 (DHCP
/// replies, the offers that answer the probe among them, as `tcpdump -dd 'ip and udp dst port 68'`
/// compiles it), or to port 67: to the broadcast address, tagged or not (a device asking for an
/// address, maybe again, or rebinding, [`crate::renewal::asking`], #182), or untagged to any other
/// (a device renewing its lease with one server, which the HAL may refuse, [`crate::renewal`]). Who
/// sent it, and whether the box did, is the probe's to tell.
pub const DHCP_REPLIES_AND_REQUESTS: [Instruction; 16] = [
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
    (JEQ, 2, 0, 0xffff_ffff),
    (LD_W_ABS, 0, 0, VLAN_TAG_PRESENT),
    (JEQ, 0, 1, 0),
    (RET, 0, 0, 0x0004_0000),
    (RET, 0, 0, 0),
];

impl PacketSocket {
    /// Opens the socket, with `filter` (as `tcpdump -dd` writes one). It needs `CAP_NET_RAW`.
    pub fn open(filter: &[(u16, u8, u8, u32)]) -> io::Result<Self> {
        Self::opened(filter, false)
    }

    /// Opens the socket, with `filter`, telling each frame's VLAN tag ([`Received::tag`]).
    pub fn open_telling_tags(filter: &[(u16, u8, u8, u32)]) -> io::Result<Self> {
        Self::opened(filter, true)
    }

    fn opened(filter: &[(u16, u8, u8, u32)], tags: bool) -> io::Result<Self> {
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
        if tags {
            let on: libc::c_int = 1;
            // SAFETY: `on` is valid for the call.
            let set = unsafe {
                libc::setsockopt(
                    fd.as_raw_fd(),
                    libc::SOL_PACKET,
                    libc::PACKET_AUXDATA,
                    (&raw const on).cast(),
                    size_of::<libc::c_int>() as libc::socklen_t,
                )
            };
            if set < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        // SAFETY: an `OwnedFd` keeps its descriptor open, and the same, until it is dropped.
        let fd = unsafe { AsyncFd::register(fd) }.map_err(|e| e.into_parts().1)?;
        Ok(PacketSocket(fd))
    }

    /// A packet socket opened elsewhere, such as in the probe namespace ([`crate::probe_namespace`]),
    /// where it stays: it reads and sends there.
    pub fn from_fd(fd: OwnedFd) -> io::Result<Self> {
        // SAFETY: an `OwnedFd` keeps its descriptor open, and the same, until it is dropped.
        let fd = unsafe { AsyncFd::register(fd) }.map_err(|e| e.into_parts().1)?;
        Ok(PacketSocket(fd))
    }

    /// Replaces the socket's filter with `filter`.
    pub fn set_filter(&self, filter: &[(u16, u8, u8, u32)]) -> io::Result<()> {
        attach(self.0.get_ref(), filter)
    }

    /// Has the interface `index` take in frames to the group address `address` while this socket is
    /// open, as a NIC outside the bridge, which isn't promiscuous, otherwise drops them (LLDP's,
    /// [`crate::lldp`]).
    pub fn take_in(&self, index: u32, address: [u8; 6]) -> io::Result<()> {
        // SAFETY: an all-zero `packet_mreq` is valid; the fields that matter are set below.
        let mut request: libc::packet_mreq = unsafe { zeroed() };
        request.mr_ifindex = index as i32;
        request.mr_type = libc::PACKET_MR_MULTICAST as u16;
        request.mr_alen = 6;
        request.mr_address[..6].copy_from_slice(&address);
        // SAFETY: `request` is valid for the call; the kernel copies it.
        let set = unsafe {
            libc::setsockopt(
                self.0.get_ref().as_raw_fd(),
                libc::SOL_PACKET,
                libc::PACKET_ADD_MEMBERSHIP,
                (&raw const request).cast(),
                size_of::<libc::packet_mreq>() as libc::socklen_t,
            )
        };
        if set < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Reads the next frame: where it came from, and the frame.
    pub async fn receive(&self) -> io::Result<(Received, Vec<u8>)> {
        // A DHCP reply fits in one Ethernet frame.
        let mut buffer = vec![0; 2048];
        let received = self
            .0
            .async_io(Interest::READABLE, |fd| {
                // SAFETY: `from`, `control` and `buffer` are ours for the call, and `message` points
                // at them; the kernel fills them, and the control messages are read within
                // `message.msg_controllen` only, by the kernel's own macros.
                let mut from: libc::sockaddr_ll = unsafe { zeroed() };
                let mut control = [0u64; 8];
                let mut part = libc::iovec { iov_base: buffer.as_mut_ptr().cast(), iov_len: buffer.len() };
                let mut message: libc::msghdr = unsafe { zeroed() };
                message.msg_name = (&raw mut from).cast();
                message.msg_namelen = size_of::<libc::sockaddr_ll>() as libc::socklen_t;
                message.msg_iov = &raw mut part;
                message.msg_iovlen = 1;
                message.msg_control = control.as_mut_ptr().cast();
                message.msg_controllen = size_of_val(&control) as _;
                let length = unsafe { libc::recvmsg(fd.as_raw_fd(), &raw mut message, 0) };
                if length < 0 {
                    return Err(io::Error::last_os_error());
                }
                let mut tag = None;
                let mut header = unsafe { libc::CMSG_FIRSTHDR(&raw const message) };
                while !header.is_null() {
                    let (level, kind) = unsafe { ((*header).cmsg_level, (*header).cmsg_type) };
                    if level == libc::SOL_PACKET && kind == libc::PACKET_AUXDATA {
                        let auxdata: libc::tpacket_auxdata =
                            unsafe { std::ptr::read_unaligned(libc::CMSG_DATA(header).cast()) };
                        if auxdata.tp_status & libc::TP_STATUS_VLAN_VALID != 0 {
                            tag = Some(auxdata.tp_vlan_tci);
                        }
                    }
                    header = unsafe { libc::CMSG_NXTHDR(&raw const message, header) };
                }
                let received = Received {
                    index: from.sll_ifindex as u32,
                    outgoing: from.sll_pkttype == libc::PACKET_OUTGOING,
                    tag,
                };
                Ok((received, length as usize))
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
        // The frame's own type: IPv4, or ARP for the probe namespace's.
        let kind = frame.get(12..14).map_or(libc::ETH_P_IP as u16, |t| u16::from_be_bytes([t[0], t[1]]));
        to.sll_protocol = kind.to_be();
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
    fn the_probes_filter_lets_through_dhcp_replies_untagged_unicast_requests_and_any_request_to_everyone() {
        let through = |packet: Packet| run(&DHCP_REPLIES_AND_REQUESTS, &packet) > 0;
        let server = [192, 0, 2, 1];

        assert!(through(udp([255; 4], 68, None)), "a reply to everyone");
        assert!(through(udp([192, 0, 2, 150], 68, Some(10))), "a reply on a VLAN");
        assert!(through(udp(server, 67, None)), "a renewal");
        assert!(!through(udp(server, 67, Some(10))), "a renewal on a VLAN");
        assert!(through(udp([255; 4], 67, None)), "a request to everyone");
        assert!(through(udp([255; 4], 67, Some(10))), "a request to everyone on a VLAN");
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
