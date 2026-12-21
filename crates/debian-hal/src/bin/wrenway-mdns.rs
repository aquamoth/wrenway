//! `wrenway-mdns`: the box's mDNS responder, which answers `router.local` and `wrenway.local` on the
//! LAN side, each device from the appliance's address in the device's own subnet and with that
//! address (what it answers is `wrenway_debian_hal::mdns`). It runs in the image's `wrenway-mdns.service`,
//! unprivileged, which the HAL starts once it has written the file naming the LAN side's
//! interfaces (`render::mdns`, given as its one argument). Linux only.
//!
//! One UDP socket on port 5353 joins the group on each of those interfaces, again whenever one
//! appears (a group VLAN's device, made after the responder started) or comes back as a new
//! interface, looking once a second. A query that came in on any other interface is never
//! answered. Each query's interface and destination come with it (`IP_PKTINFO`), and so do the
//! addresses the box holds on that interface, read as it comes; the answer goes out of the same
//! interface from the address the answer picked (`IP_PKTINFO`'s `ipi_spec_dst`), with an IP TTL of
//! 255 (RFC 6762, 11).

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("wrenway-mdns runs on Linux only");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        collections::{HashMap, HashSet},
        ffi::{CStr, CString},
        io,
        mem::{size_of, size_of_val, zeroed},
        net::{Ipv4Addr, SocketAddrV4},
        os::fd::{AsRawFd, FromRawFd, OwnedFd},
        process::ExitCode,
        ptr,
        time::{Duration, Instant},
    };

    use wrenway_debian_hal::{
        mdns::{self, Held, To},
        render,
    };

    /// How often it looks for interfaces it hasn't joined the group on yet.
    const LOOK_EVERY: Duration = Duration::from_secs(1);

    pub fn main() -> ExitCode {
        tracing_subscriber::fmt().without_time().with_writer(std::io::stderr).with_ansi(false).init();
        let path = std::env::args().nth(1).unwrap_or_else(|| render::mdns::CONFIG.into());
        let interfaces = match std::fs::read_to_string(&path) {
            Ok(text) => render::mdns::interfaces(&text),
            Err(e) => return failed(format!("{path}: {e}")),
        };
        if interfaces.is_empty() {
            return failed(format!("{path} names no interface"));
        }
        let socket = match open() {
            Ok(socket) => socket,
            Err(e) => return failed(format!("can't listen on port {}: {e}", mdns::PORT)),
        };
        tracing::info!("answering {} on {}", mdns::NAMES.join(" and "), interfaces.join(", "));

        let mut membership = Membership::default();
        let mut looked: Option<Instant> = None;
        let mut buffer = vec![0u8; 9000];
        loop {
            if looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY) {
                membership.join(&socket, &interfaces);
                looked = Some(Instant::now());
            }
            let query = match receive(&socket, &mut buffer) {
                Ok(Some(query)) => query,
                Ok(None) => continue,
                Err(e) => return failed(format!("can't receive: {e}")),
            };
            // Only on the LAN side's interfaces.
            let Some(interface) = membership.name_of(query.interface) else { continue };
            let held = held_on(interface);
            let to_group = query.destination == mdns::GROUP;
            let Some(answer) = mdns::answer(&buffer[..query.length], query.from, to_group, &held) else { continue };
            let to = match answer.to {
                To::Group => SocketAddrV4::new(mdns::GROUP, mdns::PORT),
                To::Asker => query.from,
            };
            if let Err(e) = send(&socket, &answer.message, to, query.interface, answer.from) {
                tracing::warn!("can't answer {} on {interface} from {}: {e}", query.from, answer.from);
            }
        }
    }

    fn failed(why: String) -> ExitCode {
        tracing::error!("{why}");
        ExitCode::FAILURE
    }

    /// The interfaces the socket joined the group on, by name, with the index each had then.
    #[derive(Default)]
    struct Membership {
        joined: HashMap<String, u32>,
        /// Those it said it couldn't join, so it says so once.
        failing: HashSet<String>,
    }

    impl Membership {
        /// Joins the group on each of `interfaces` that is there and not joined yet, or is there as a
        /// new interface (its index changed). One that isn't there is forgotten: the kernel left the
        /// group with it.
        fn join(&mut self, socket: &OwnedFd, interfaces: &[String]) {
            for name in interfaces {
                let Ok(c_name) = CString::new(name.as_str()) else { continue };
                let index = unsafe { libc::if_nametoindex(c_name.as_ptr()) };
                if index == 0 {
                    self.joined.remove(name);
                    continue;
                }
                if self.joined.get(name) == Some(&index) {
                    continue;
                }
                let request = libc::ip_mreqn {
                    imr_multiaddr: in_addr(mdns::GROUP),
                    imr_address: in_addr(Ipv4Addr::UNSPECIFIED),
                    imr_ifindex: index as libc::c_int,
                };
                match set_option(socket, libc::IPPROTO_IP, libc::IP_ADD_MEMBERSHIP, &request) {
                    Ok(()) => {}
                    Err(e) if e.raw_os_error() == Some(libc::EADDRINUSE) => {}
                    Err(e) => {
                        if self.failing.insert(name.clone()) {
                            tracing::warn!("can't join the mDNS group on {name} yet: {e}");
                        }
                        continue;
                    }
                }
                self.failing.remove(name);
                self.joined.insert(name.clone(), index);
                tracing::info!("listening on {name}");
            }
        }

        /// The name of the joined interface with `index`.
        fn name_of(&self, index: u32) -> Option<&str> {
            self.joined.iter().find(|(_, i)| **i == index).map(|(name, _)| name.as_str())
        }
    }

    /// The IPv4 addresses the box holds on `interface` now, each with its prefix length.
    fn held_on(interface: &str) -> Vec<Held> {
        let mut list: *mut libc::ifaddrs = ptr::null_mut();
        if unsafe { libc::getifaddrs(&mut list) } != 0 {
            tracing::warn!("can't list the addresses: {}", io::Error::last_os_error());
            return Vec::new();
        }
        let mut held = Vec::new();
        let mut at = list;
        while !at.is_null() {
            let entry = unsafe { &*at };
            at = entry.ifa_next;
            if entry.ifa_addr.is_null() || entry.ifa_netmask.is_null() {
                continue;
            }
            let family = unsafe { (*entry.ifa_addr).sa_family };
            let name = unsafe { CStr::from_ptr(entry.ifa_name) };
            if i32::from(family) != libc::AF_INET || name.to_bytes() != interface.as_bytes() {
                continue;
            }
            let (address, mask) = unsafe {
                let address = &*(entry.ifa_addr as *const libc::sockaddr_in);
                let mask = &*(entry.ifa_netmask as *const libc::sockaddr_in);
                (u32::from_be(address.sin_addr.s_addr), u32::from_be(mask.sin_addr.s_addr))
            };
            held.push(Held { address: Ipv4Addr::from(address), prefix: mask.count_ones() as u8 });
        }
        unsafe { libc::freeifaddrs(list) };
        held
    }

    /// The socket: UDP on port 5353 of every address, telling each datagram's interface and
    /// destination, sending with an IP TTL of 255 and never to itself, and waking at least once a
    /// second.
    fn open() -> io::Result<OwnedFd> {
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let socket = unsafe { OwnedFd::from_raw_fd(fd) };
        let on: libc::c_int = 1;
        let off: libc::c_int = 0;
        let ttl: libc::c_int = 255;
        set_option(&socket, libc::SOL_SOCKET, libc::SO_REUSEADDR, &on)?;
        set_option(&socket, libc::IPPROTO_IP, libc::IP_PKTINFO, &on)?;
        set_option(&socket, libc::IPPROTO_IP, libc::IP_TTL, &ttl)?;
        set_option(&socket, libc::IPPROTO_IP, libc::IP_MULTICAST_TTL, &ttl)?;
        set_option(&socket, libc::IPPROTO_IP, libc::IP_MULTICAST_LOOP, &off)?;
        // Only the group on the interfaces it joined, never another socket's membership.
        set_option(&socket, libc::IPPROTO_IP, libc::IP_MULTICAST_ALL, &off)?;
        let wake = libc::timeval { tv_sec: 1, tv_usec: 0 };
        set_option(&socket, libc::SOL_SOCKET, libc::SO_RCVTIMEO, &wake)?;
        let address = sockaddr_in(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, mdns::PORT));
        let bound = unsafe {
            libc::bind(
                socket.as_raw_fd(),
                &address as *const libc::sockaddr_in as *const libc::sockaddr,
                size_of::<libc::sockaddr_in>() as libc::socklen_t,
            )
        };
        if bound != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(socket)
    }

    /// A datagram received: how long it is, who sent it, the interface it came in on, and the
    /// address it was sent to.
    struct Received {
        length: usize,
        from: SocketAddrV4,
        interface: u32,
        destination: Ipv4Addr,
    }

    /// The next datagram, or none when a second passed without one (or it was cut short).
    fn receive(socket: &OwnedFd, buffer: &mut [u8]) -> io::Result<Option<Received>> {
        let mut from: libc::sockaddr_in = unsafe { zeroed() };
        let mut iov = libc::iovec { iov_base: buffer.as_mut_ptr().cast(), iov_len: buffer.len() };
        let mut control = [0u64; 16];
        let mut message: libc::msghdr = unsafe { zeroed() };
        message.msg_name = (&mut from as *mut libc::sockaddr_in).cast();
        message.msg_namelen = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        message.msg_iov = &mut iov;
        message.msg_iovlen = 1;
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = size_of_val(&control);
        let length = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut message, 0) };
        if length < 0 {
            let e = io::Error::last_os_error();
            return match e.kind() {
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted => Ok(None),
                _ => Err(e),
            };
        }
        if message.msg_flags & libc::MSG_TRUNC != 0 {
            return Ok(None);
        }
        let mut info: Option<libc::in_pktinfo> = None;
        unsafe {
            let mut header = libc::CMSG_FIRSTHDR(&message);
            while !header.is_null() {
                if (*header).cmsg_level == libc::IPPROTO_IP && (*header).cmsg_type == libc::IP_PKTINFO {
                    info = Some(ptr::read_unaligned(libc::CMSG_DATA(header) as *const libc::in_pktinfo));
                }
                header = libc::CMSG_NXTHDR(&message, header);
            }
        }
        let Some(info) = info else { return Ok(None) };
        Ok(Some(Received {
            length: length as usize,
            from: SocketAddrV4::new(Ipv4Addr::from(u32::from_be(from.sin_addr.s_addr)), u16::from_be(from.sin_port)),
            interface: info.ipi_ifindex as u32,
            destination: Ipv4Addr::from(u32::from_be(info.ipi_addr.s_addr)),
        }))
    }

    /// Sends `datagram` to `to`, out of the interface with index `interface`, from `from`.
    fn send(socket: &OwnedFd, datagram: &[u8], to: SocketAddrV4, interface: u32, from: Ipv4Addr) -> io::Result<()> {
        let address = sockaddr_in(to);
        let mut iov = libc::iovec { iov_base: datagram.as_ptr() as *mut libc::c_void, iov_len: datagram.len() };
        let mut control = [0u64; 8];
        let mut message: libc::msghdr = unsafe { zeroed() };
        message.msg_name = (&address as *const libc::sockaddr_in as *mut libc::sockaddr_in).cast();
        message.msg_namelen = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        message.msg_iov = &mut iov;
        message.msg_iovlen = 1;
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<libc::in_pktinfo>() as u32) } as usize;
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::IPPROTO_IP;
            (*header).cmsg_type = libc::IP_PKTINFO;
            (*header).cmsg_len = libc::CMSG_LEN(size_of::<libc::in_pktinfo>() as u32) as usize;
            let info = libc::in_pktinfo {
                ipi_ifindex: interface as libc::c_int,
                ipi_spec_dst: in_addr(from),
                ipi_addr: in_addr(Ipv4Addr::UNSPECIFIED),
            };
            ptr::write_unaligned(libc::CMSG_DATA(header) as *mut libc::in_pktinfo, info);
        }
        if unsafe { libc::sendmsg(socket.as_raw_fd(), &message, 0) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn set_option<T>(socket: &OwnedFd, level: libc::c_int, name: libc::c_int, value: &T) -> io::Result<()> {
        let set = unsafe {
            libc::setsockopt(
                socket.as_raw_fd(),
                level,
                name,
                (value as *const T).cast(),
                size_of::<T>() as libc::socklen_t,
            )
        };
        if set != 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    fn in_addr(address: Ipv4Addr) -> libc::in_addr {
        libc::in_addr { s_addr: u32::from(address).to_be() }
    }

    fn sockaddr_in(address: SocketAddrV4) -> libc::sockaddr_in {
        libc::sockaddr_in {
            sin_family: libc::AF_INET as libc::sa_family_t,
            sin_port: address.port().to_be(),
            sin_addr: in_addr(*address.ip()),
            sin_zero: [0; 8],
        }
    }
}
