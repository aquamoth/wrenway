//! `wrenway-mdns`: the box's mDNS responder, which answers `router.local` and `wrenway.local` on the
//! LAN side, each device from the appliance's address in the device's own subnet and with that
//! address, and lists the web UI for whoever browses the network and may open it (what it answers is `wrenway_debian_hal::mdns`). It runs in the image's `wrenway-mdns.service`,
//! unprivileged, which the HAL starts once it has written the file naming the LAN side's
//! interfaces (`render::mdns`, given as its one argument). Linux only.
//!
//! It also passes on what the devices search for and answer, over mDNS and SSDP, between the access groups'
//! networks, as far as each group may connect to the others (`wrenway_debian_hal::discovery`, #454).
//!
//! And it hears the names the devices announce for themselves (`wrenway_debian_hal::announced`, #506), and
//! writes them to a file of its own, which the HAL reads: once a second at most, when they changed.
//!
//! A UDP socket for each protocol, on ports 5353 and 1900, joins the protocol's group on each of those
//! interfaces, again whenever one appears (a group VLAN's device, made after the responder started) or
//! comes back as a new interface, looking once a second. It reads its file again just as often, so a change
//! of the groups or of what they may connect to takes no restart. A message that came in on any other
//! interface is never answered or passed on. Each message's interface and destination come with it
//! (`IP_PKTINFO`), and the addresses the box holds are read as it comes; what is sent goes out of the
//! interface it is for from the address it is to come from (`IP_PKTINFO`'s `ipi_spec_dst`), with an IP TTL
//! of 255 (RFC 6762, 11).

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
        announced::{self, Announcements},
        discovery::{Discovery, PASSED_ON, Protocol, Received},
        mdns::{self, Held, To},
        render,
    };

    /// How often it looks for interfaces it hasn't joined the groups on yet, and at its file.
    const LOOK_EVERY: Duration = Duration::from_secs(1);

    const PROTOCOLS: [Protocol; 2] = [Protocol::Mdns, Protocol::Ssdp];

    pub fn main() -> ExitCode {
        tracing_subscriber::fmt().without_time().with_writer(std::io::stderr).with_ansi(false).init();
        let path = std::env::args().nth(1).unwrap_or_else(|| render::mdns::CONFIG.into());
        let mut text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => return failed(format!("{path}: {e}")),
        };
        let mut interfaces = render::mdns::interfaces(&text);
        if interfaces.is_empty() {
            return failed(format!("{path} names no interface"));
        }
        let mut sockets = Vec::new();
        for protocol in PROTOCOLS {
            match open(protocol.group().port()) {
                Ok(socket) => sockets.push((protocol, socket, Membership::default())),
                Err(e) => return failed(format!("can't listen on port {}: {e}", protocol.group().port())),
            }
        }
        tracing::info!("answering {} on {}", mdns::NAMES.join(" and "), interfaces.join(", "));

        let mut discovery = Discovery::default();
        discovery.set_groups(render::mdns::groups(&text));
        let mut unlisted = render::mdns::unlisted(&text);
        let mut announcements = Announcements::default();
        // The file as last written, and whether it couldn't be, so that is said once.
        let (mut told, mut untold) = (String::new(), false);
        let mut looked: Option<Instant> = None;
        let mut buffer = vec![0u8; 9000];
        loop {
            if looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY) {
                // The HAL writes the file whole, in one rename. One that is gone changes nothing.
                if let Ok(new) = std::fs::read_to_string(&path)
                    && new != text
                {
                    text = new;
                    interfaces = render::mdns::interfaces(&text);
                    discovery.set_groups(render::mdns::groups(&text));
                    unlisted = render::mdns::unlisted(&text);
                }
                for (protocol, socket, membership) in &mut sockets {
                    membership.join(socket, *protocol.group().ip(), &interfaces);
                }
                let now = announcements.file(Instant::now());
                if now != told || untold {
                    match write(announced::FILE, &now) {
                        Ok(()) => (told, untold) = (now, false),
                        Err(e) => {
                            if !untold {
                                tracing::warn!("can't tell the names devices announce: {}: {e}", announced::FILE);
                            }
                            untold = true;
                        }
                    }
                }
                looked = Some(Instant::now());
            }
            if let Err(e) = wait(sockets.iter().map(|(_, socket, _)| socket)) {
                return failed(format!("can't wait for a message: {e}"));
            }
            for (protocol, socket, membership) in &sockets {
                let received = match receive(socket, &mut buffer) {
                    Ok(Some(received)) => received,
                    Ok(None) => continue,
                    Err(e) => return failed(format!("can't receive: {e}")),
                };
                // Only on the LAN side's interfaces.
                let Some(interface) = membership.name_of(received.interface, &interfaces) else { continue };
                let message = &buffer[..received.length];
                let held = held();
                let to_everyone = received.destination == *protocol.group().ip();
                if *protocol == Protocol::Mdns
                    && let Some(answer) = mdns::answer(
                        message,
                        received.from,
                        to_everyone,
                        held.get(interface).map_or(&[], Vec::as_slice),
                        &unlisted,
                    )
                {
                    let to = match answer.to {
                        To::Group => protocol.group(),
                        To::Asker => received.from,
                    };
                    // By which the firewall keeps it to the ports the asker's group is on.
                    let dscp = if answer.for_its_group { PASSED_ON } else { 0 };
                    tell(socket, &answer.message, to, received.interface, answer.from, dscp);
                }
                // What a device tells everyone, from the network it is on.
                let its_network = |h: &Held| h.subnet_holds(*received.from.ip()) && h.address != *received.from.ip();
                if *protocol == Protocol::Mdns
                    && to_everyone
                    && received.from.port() == mdns::PORT
                    && held.get(interface).is_some_and(|held| held.iter().any(its_network))
                {
                    announcements.hear(message, *received.from.ip(), Instant::now());
                }
                let sides: Vec<(u32, Vec<Held>)> = interfaces
                    .iter()
                    .filter_map(|name| Some((*membership.joined.get(name)?, held.get(name)?.clone())))
                    .collect();
                let received = Received {
                    protocol: *protocol,
                    message,
                    from: received.from,
                    interface: received.interface,
                    to_everyone,
                };
                for passed in discovery.pass(received, &sides, Instant::now()) {
                    tell(socket, &passed.message, passed.to, passed.interface, passed.from, PASSED_ON);
                }
            }
        }
    }

    /// Writes the file whole, so the HAL never reads half of it.
    fn write(path: &str, text: &str) -> io::Result<()> {
        let new = format!("{path}.new");
        std::fs::write(&new, text)?;
        std::fs::rename(&new, path)
    }

    /// Sends a message ([`send`]), or says why it can't.
    fn tell(socket: &OwnedFd, message: &[u8], to: SocketAddrV4, interface: u32, from: Ipv4Addr, dscp: u8) {
        if let Err(e) = send(socket, message, to, interface, from, dscp) {
            tracing::warn!("can't send to {to} from {from}: {e}");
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
        /// new interface (its index changed). One that is gone, or no longer one of them, it leaves: the
        /// socket keeps each group it joined, even on an interface that is no more, and may join only 20.
        fn join(&mut self, socket: &OwnedFd, group: Ipv4Addr, interfaces: &[String]) {
            let on = |index: u32| libc::ip_mreqn {
                imr_multiaddr: in_addr(group),
                imr_address: in_addr(Ipv4Addr::UNSPECIFIED),
                imr_ifindex: index as libc::c_int,
            };
            self.joined.retain(|name, joined| {
                let index = CString::new(name.as_str()).map_or(0, |n| unsafe { libc::if_nametoindex(n.as_ptr()) });
                let stays = index == *joined && interfaces.contains(name);
                if !stays {
                    // One the kernel forgot already is as well.
                    let _ = set_option(socket, libc::IPPROTO_IP, libc::IP_DROP_MEMBERSHIP, &on(*joined));
                }
                stays
            });
            for name in interfaces {
                let Ok(c_name) = CString::new(name.as_str()) else { continue };
                let index = unsafe { libc::if_nametoindex(c_name.as_ptr()) };
                if index == 0 || self.joined.contains_key(name) {
                    continue;
                }
                match set_option(socket, libc::IPPROTO_IP, libc::IP_ADD_MEMBERSHIP, &on(index)) {
                    Ok(()) => {}
                    Err(e) if e.raw_os_error() == Some(libc::EADDRINUSE) => {}
                    Err(e) => {
                        if self.failing.insert(name.clone()) {
                            tracing::warn!("can't join {group} on {name} yet: {e}");
                        }
                        continue;
                    }
                }
                self.failing.remove(name);
                self.joined.insert(name.clone(), index);
                tracing::info!("listening to {group} on {name}");
            }
        }

        /// The name of the joined interface with `index`, if it is still one of `interfaces`.
        fn name_of<'a>(&self, index: u32, interfaces: &'a [String]) -> Option<&'a str> {
            interfaces.iter().find(|name| self.joined.get(*name) == Some(&index)).map(String::as_str)
        }
    }

    /// The IPv4 addresses the box holds now, each with its prefix length, by interface.
    fn held() -> HashMap<String, Vec<Held>> {
        let mut list: *mut libc::ifaddrs = ptr::null_mut();
        if unsafe { libc::getifaddrs(&mut list) } != 0 {
            tracing::warn!("can't list the addresses: {}", io::Error::last_os_error());
            return HashMap::new();
        }
        let mut held: HashMap<String, Vec<Held>> = HashMap::new();
        let mut at = list;
        while !at.is_null() {
            let entry = unsafe { &*at };
            at = entry.ifa_next;
            if entry.ifa_addr.is_null() || entry.ifa_netmask.is_null() {
                continue;
            }
            let family = unsafe { (*entry.ifa_addr).sa_family };
            let name = unsafe { CStr::from_ptr(entry.ifa_name) };
            if i32::from(family) != libc::AF_INET {
                continue;
            }
            let (address, mask) = unsafe {
                let address = &*(entry.ifa_addr as *const libc::sockaddr_in);
                let mask = &*(entry.ifa_netmask as *const libc::sockaddr_in);
                (u32::from_be(address.sin_addr.s_addr), u32::from_be(mask.sin_addr.s_addr))
            };
            let here = Held { address: Ipv4Addr::from(address), prefix: mask.count_ones() as u8 };
            held.entry(name.to_string_lossy().into_owned()).or_default().push(here);
        }
        unsafe { libc::freeifaddrs(list) };
        held
    }

    /// Waits for a message on one of `sockets`, a second at most.
    fn wait<'a>(sockets: impl Iterator<Item = &'a OwnedFd>) -> io::Result<()> {
        let mut polled: Vec<libc::pollfd> =
            sockets.map(|s| libc::pollfd { fd: s.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
        let ready = unsafe { libc::poll(polled.as_mut_ptr(), polled.len() as libc::nfds_t, 1000) };
        let error = io::Error::last_os_error();
        if ready < 0 && error.kind() != io::ErrorKind::Interrupted { Err(error) } else { Ok(()) }
    }

    /// A socket: UDP on `port` of every address, telling each datagram's interface and destination,
    /// sending with an IP TTL of 255 and never to itself.
    fn open(port: u16) -> io::Result<OwnedFd> {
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
        let address = sockaddr_in(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port));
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
    struct Datagram {
        length: usize,
        from: SocketAddrV4,
        interface: u32,
        destination: Ipv4Addr,
    }

    /// The next datagram, or none when there is none now (or it was cut short).
    fn receive(socket: &OwnedFd, buffer: &mut [u8]) -> io::Result<Option<Datagram>> {
        let mut from: libc::sockaddr_in = unsafe { zeroed() };
        let mut iov = libc::iovec { iov_base: buffer.as_mut_ptr().cast(), iov_len: buffer.len() };
        let mut control = [0u64; 16];
        let mut message: libc::msghdr = unsafe { zeroed() };
        message.msg_name = (&mut from as *mut libc::sockaddr_in).cast();
        message.msg_namelen = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        message.msg_iov = &mut iov;
        message.msg_iovlen = 1;
        message.msg_control = control.as_mut_ptr().cast();
        message.msg_controllen = size_of_val(&control) as _;
        let length = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut message, libc::MSG_DONTWAIT) };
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
        Ok(Some(Datagram {
            length: length as usize,
            from: SocketAddrV4::new(Ipv4Addr::from(u32::from_be(from.sin_addr.s_addr)), u16::from_be(from.sin_port)),
            interface: info.ipi_ifindex as u32,
            destination: Ipv4Addr::from(u32::from_be(info.ipi_addr.s_addr)),
        }))
    }

    /// Sends `datagram` to `to`, out of the interface with index `interface`, from `from`, with `dscp`.
    fn send(
        socket: &OwnedFd,
        datagram: &[u8],
        to: SocketAddrV4,
        interface: u32,
        from: Ipv4Addr,
        dscp: u8,
    ) -> io::Result<()> {
        let address = sockaddr_in(to);
        let mut iov = libc::iovec { iov_base: datagram.as_ptr() as *mut libc::c_void, iov_len: datagram.len() };
        let mut control = [0u64; 8];
        let mut message: libc::msghdr = unsafe { zeroed() };
        message.msg_name = (&address as *const libc::sockaddr_in as *mut libc::sockaddr_in).cast();
        message.msg_namelen = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        message.msg_iov = &mut iov;
        message.msg_iovlen = 1;
        message.msg_control = control.as_mut_ptr().cast();
        let space = |of: usize| unsafe { libc::CMSG_SPACE(of as u32) } as usize;
        message.msg_controllen = (space(size_of::<libc::in_pktinfo>()) + space(size_of::<libc::c_int>())) as _;
        unsafe {
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::IPPROTO_IP;
            (*header).cmsg_type = libc::IP_PKTINFO;
            (*header).cmsg_len = libc::CMSG_LEN(size_of::<libc::in_pktinfo>() as u32) as _;
            let info = libc::in_pktinfo {
                ipi_ifindex: interface as libc::c_int,
                ipi_spec_dst: in_addr(from),
                ipi_addr: in_addr(Ipv4Addr::UNSPECIFIED),
            };
            ptr::write_unaligned(libc::CMSG_DATA(header) as *mut libc::in_pktinfo, info);
            let header = libc::CMSG_NXTHDR(&message, header);
            (*header).cmsg_level = libc::IPPROTO_IP;
            (*header).cmsg_type = libc::IP_TOS;
            (*header).cmsg_len = libc::CMSG_LEN(size_of::<libc::c_int>() as u32) as _;
            ptr::write_unaligned(libc::CMSG_DATA(header) as *mut libc::c_int, libc::c_int::from(dscp) << 2);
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
