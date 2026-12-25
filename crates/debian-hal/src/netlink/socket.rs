//! A netlink socket to netfilter (Linux). A thin edge: whole datagrams in and out. What they say is their
//! reader's business.
//!
//! Netfilter takes only a socket with `CAP_NET_ADMIN`, which the HAL has. When the kernel has more to say
//! than the socket holds, it drops messages and the next [`Socket::receive`] fails with `ENOBUFS`
//! ([`overran`]).

use std::{
    io,
    mem::{size_of, zeroed},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

use tokio::io::{Interest, unix::AsyncFd};

/// The most a datagram holds: the kernel makes none longer than the buffer it has been read into.
const LONGEST: usize = 64 * 1024;

pub struct Socket {
    fd: AsyncFd<OwnedFd>,
    buffer: Vec<u8>,
}

impl Socket {
    /// A `NETLINK_NETFILTER` socket.
    pub fn netfilter() -> io::Result<Self> {
        // SAFETY: plain system calls on a descriptor this function owns; each result is checked.
        let fd = unsafe {
            let fd = libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                libc::NETLINK_NETFILTER,
            );
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            OwnedFd::from_raw_fd(fd)
        };
        // SAFETY: an all-zero `sockaddr_nl` is valid: the kernel picks the port.
        let mut address: libc::sockaddr_nl = unsafe { zeroed() };
        address.nl_family = libc::AF_NETLINK as libc::sa_family_t;
        // SAFETY: `address` is a `sockaddr_nl` of the size given.
        let bound = unsafe {
            libc::bind(fd.as_raw_fd(), (&raw const address).cast(), size_of::<libc::sockaddr_nl>() as libc::socklen_t)
        };
        if bound < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: an `OwnedFd` keeps its descriptor open, and the same, until it is dropped.
        let fd = unsafe { AsyncFd::register(fd) }.map_err(|e| e.into_parts().1)?;
        Ok(Socket { fd, buffer: vec![0; LONGEST] })
    }

    /// The same socket, in the multicast group `group`.
    pub fn in_group(self, group: libc::c_int) -> io::Result<Self> {
        self.set(libc::SOL_NETLINK, libc::NETLINK_ADD_MEMBERSHIP, group)?;
        Ok(self)
    }

    /// The same socket, with room for `bytes` of messages nobody has read yet, or as much of it as it may
    /// have: a container's root may have no more than any other user.
    pub fn with_room_for(self, bytes: libc::c_int) -> io::Result<Self> {
        self.set(libc::SOL_SOCKET, libc::SO_RCVBUFFORCE, bytes)
            .or_else(|_| self.set(libc::SOL_SOCKET, libc::SO_RCVBUF, bytes))?;
        Ok(self)
    }

    fn set(&self, level: libc::c_int, option: libc::c_int, value: libc::c_int) -> io::Result<()> {
        // SAFETY: `value` is a `c_int`, as both options take, and outlives the call.
        let set = unsafe {
            libc::setsockopt(
                self.fd.as_raw_fd(),
                level,
                option,
                (&raw const value).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if set < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Sends `message` to the kernel.
    pub fn send(&self, message: &[u8]) -> io::Result<()> {
        // SAFETY: `message` is ours to read, for its length.
        let sent = unsafe { libc::send(self.fd.as_raw_fd(), message.as_ptr().cast(), message.len(), 0) };
        if sent < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// The next datagram.
    pub async fn receive(&mut self) -> io::Result<&[u8]> {
        let buffer = &mut self.buffer;
        let length = self.fd.async_io(Interest::READABLE, |fd| read(fd, buffer)).await?;
        Ok(&self.buffer[..length])
    }

    /// The next datagram, when one is there already.
    pub fn received(&mut self) -> io::Result<Option<&[u8]>> {
        match read(self.fd.get_ref(), &mut self.buffer) {
            Ok(length) => Ok(Some(&self.buffer[..length])),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}

fn read(fd: &OwnedFd, buffer: &mut [u8]) -> io::Result<usize> {
    // SAFETY: `buffer` is ours to write, for its length.
    let length = unsafe { libc::recv(fd.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len(), 0) };
    if length < 0 { Err(io::Error::last_os_error()) } else { Ok(length as usize) }
}

/// Whether `error` says the kernel dropped messages, with the socket as good as before.
pub fn overran(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::ENOBUFS)
}
