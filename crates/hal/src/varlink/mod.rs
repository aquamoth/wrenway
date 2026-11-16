//! The HAL's socket: the contract carried over Varlink with `zlink`.
//!
//! The core and a HAL program are two processes. The HAL listens on one socket, and the core
//! connects to it. [`VarlinkHal`] is the core's end: it implements [`Hal`](crate::Hal) by calling
//! the socket, so the core can't tell it from the mock. [`HalServer`] is the HAL's end: it puts any
//! [`Hal`](crate::Hal) on the socket.
//!
//! Each area is a Varlink interface of its own (`org.wrenway.hal.Reachability`, …), so
//! `varlinkctl introspect` shows them one by one. Their descriptions are generated from the Rust
//! types. The contract's one version is in the handshake, not in the interface names.

mod client;
mod server;

use std::path::PathBuf;

pub use client::VarlinkHal;
pub use server::{HalServer, prepare_socket_path};

/// Where the HAL's socket is.
///
/// Only a Unix socket so far. Windows gets a loopback TCP variant here (zlink carries a connection
/// over any byte stream), and nothing else in the core changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A Unix socket file. Its path must be shorter than 108 bytes.
    Unix(PathBuf),
}

impl Endpoint {
    /// The socket that the core and the hardware simulator meet on when neither is told another:
    /// `$XDG_RUNTIME_DIR/wrenway/hal.sock`, or `wrenway-<user>/hal.sock` in the temporary directory.
    pub fn development_default() -> Self {
        Endpoint::Unix(runtime_dir().join("hal.sock"))
    }
}

impl std::fmt::Display for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Endpoint::Unix(path) => write!(f, "{}", path.display()),
        }
    }
}

/// The directory for development sockets, shared by the core and the hardware simulator.
pub fn runtime_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("wrenway"),
        _ => {
            let user = std::env::var("USER").unwrap_or_else(|_| "developer".into());
            std::env::temp_dir().join(format!("wrenway-{user}"))
        }
    }
}

/// A connection to the socket, over a type-erased byte stream: whatever the transport, the core's
/// connections are all of this one type.
type Connection = zlink::tokio::byte_stream::Connection<Box<dyn ByteStream>>;

trait ByteStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin> ByteStream for T {}

/// The interface names, shared by both ends.
mod names {
    pub const CONTRACT: &str = "org.wrenway.hal.Contract";
    pub const CLOCK: &str = "org.wrenway.hal.Clock";
    pub const OBSERVATIONS: &str = "org.wrenway.hal.Observations";
    pub const NETWORKS: &str = "org.wrenway.hal.Networks";
    pub const REACHABILITY: &str = "org.wrenway.hal.Reachability";
    pub const RATE_LIMITS: &str = "org.wrenway.hal.RateLimits";
    pub const DHCP: &str = "org.wrenway.hal.Dhcp";
    pub const INTERNET_OFF: &str = "org.wrenway.hal.InternetOff";
}
