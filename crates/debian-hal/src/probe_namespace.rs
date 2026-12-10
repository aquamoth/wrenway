//! The probe namespace (Linux): a network namespace of the HAL's own, where it finds devices at a
//! factory address and opens the core's relays to them (#213, [`crate::factory`]). A thin edge.
//!
//! The namespace is made by a thread of the HAL's (`unshare(CLONE_NEWNET)`), which lives in it from
//! then on and does there whatever the HAL asks of it ([`Namespace::run`]): running `ip`, writing its
//! sysctls, and opening sockets, which stay in the namespace wherever they are used afterwards. It
//! is the HAL's alone: no file names it, and it goes when the HAL stops, with the macvlan in it.

use std::{
    io,
    mem::size_of,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    process::{Command, Stdio},
    sync::mpsc,
};

/// The probe namespace, held by its thread.
pub struct Namespace {
    jobs: mpsc::Sender<Job>,
    /// The thread's ID, by which `ip link set … netns` moves a link into it.
    thread: i32,
}

type Job = Box<dyn FnOnce() + Send>;

impl Namespace {
    /// Makes the namespace, with a thread of its own in it. It needs `CAP_SYS_ADMIN`.
    pub fn make() -> io::Result<Self> {
        let (made, thread) = mpsc::channel();
        let (jobs, to_do) = mpsc::channel::<Job>();
        std::thread::Builder::new().name("probe namespace".into()).spawn(move || {
            // SAFETY: plain system calls; unsharing moves this thread alone into a new namespace.
            if unsafe { libc::unshare(libc::CLONE_NEWNET) } != 0 {
                let _ = made.send(Err(io::Error::last_os_error()));
                return;
            }
            let _ = made.send(Ok(unsafe { libc::gettid() }));
            // Until the HAL drops the namespace.
            for job in to_do {
                job();
            }
        })?;
        let thread = thread.recv().map_err(|_| io::Error::other("the probe namespace's thread ended"))??;
        Ok(Namespace { jobs, thread })
    }

    /// The thread's ID, which names the namespace to `ip link set … netns`.
    pub fn thread(&self) -> i32 {
        self.thread
    }

    /// Runs `job` in the namespace, on its thread, one job at a time.
    pub async fn run<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> io::Result<T> {
        let (done, result) = tokio::sync::oneshot::channel();
        let gone = || io::Error::other("the probe namespace's thread ended");
        self.jobs
            .send(Box::new(move || {
                let _ = done.send(job());
            }))
            .map_err(|_| gone())?;
        result.await.map_err(|_| gone())
    }
}

/// Runs `ip ARGS` where the calling thread is: in the namespace, from one of its jobs.
pub fn ip(args: &[&str]) -> Result<String, String> {
    let out = Command::new("ip")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run ip {}: {e}", args.join(" ")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("ip {} failed ({}): {}", args.join(" "), out.status, String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Sets the network sysctl `name` (`ipv6/conf/all/disable_ipv6`) to `value`, in the calling thread's
/// namespace.
pub fn sysctl(name: &str, value: &str) -> Result<(), String> {
    let path = format!("/proc/sys/net/{name}");
    std::fs::write(&path, value).map_err(|e| format!("{path}: {e}"))
}

/// A TCP socket in the calling thread's namespace, its connections marked `mark` (`SO_MARK`), not
/// connected yet.
pub fn tcp_socket(mark: u32) -> io::Result<OwnedFd> {
    // SAFETY: plain system calls on a descriptor this function owns; each result is checked.
    let fd = unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(fd)
    };
    set(&fd, libc::SOL_SOCKET, libc::SO_MARK, mark)?;
    Ok(fd)
}

/// A packet socket for ARP on the interface `name` in the calling thread's namespace.
pub fn arp_socket(name: &str) -> io::Result<OwnedFd> {
    let arp = (libc::ETH_P_ARP as u16).to_be();
    let index = index(name)?;
    // SAFETY: plain system calls on a descriptor this function owns, and `to`, valid for the call.
    unsafe {
        let fd =
            libc::socket(libc::AF_PACKET, libc::SOCK_RAW | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, i32::from(arp));
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        let mut to: libc::sockaddr_ll = std::mem::zeroed();
        to.sll_family = libc::AF_PACKET as u16;
        to.sll_protocol = arp;
        to.sll_ifindex = index as i32;
        let bound =
            libc::bind(fd.as_raw_fd(), (&raw const to).cast(), size_of::<libc::sockaddr_ll>() as libc::socklen_t);
        if bound < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(fd)
    }
}

/// The index of the interface `name` in the calling thread's namespace.
pub fn index(name: &str) -> io::Result<u32> {
    let name = std::ffi::CString::new(name).map_err(io::Error::other)?;
    // SAFETY: `name` is a valid C string for the call.
    match unsafe { libc::if_nametoindex(name.as_ptr()) } {
        0 => Err(io::Error::last_os_error()),
        index => Ok(index),
    }
}

fn set(fd: &OwnedFd, level: libc::c_int, option: libc::c_int, value: u32) -> io::Result<()> {
    // SAFETY: `value` is valid for the call.
    let set = unsafe {
        libc::setsockopt(fd.as_raw_fd(), level, option, (&raw const value).cast(), size_of::<u32>() as libc::socklen_t)
    };
    if set < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
