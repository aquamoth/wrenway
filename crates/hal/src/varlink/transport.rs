//! How the core and a HAL program reach each other: a Unix socket, or TCP on the loopback.
//!
//! zlink carries Varlink over any byte stream, but ships only a Unix socket transport, and only on
//! Unix. This is ours: an [`Endpoint`] names where to meet, [`Endpoint::bind`] listens there and
//! [`Endpoint::connect`] connects, and either way zlink gets a [`Socket`] over the stream. The Unix
//! socket is the default on Linux and loopback TCP on Windows, which has no Unix sockets in Tokio;
//! each works on Linux, so the tests cover both. On an appliance systemd binds the HAL's socket
//! and hands it over ([`Listener::handed_over`]); such a listener never removes the file.
//!
//! TCP is refused anywhere but the loopback: only the HAL is privileged (ADR 0002), so nothing
//! but the core may reach it, and nothing off this computer can reach the loopback.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    str::FromStr,
};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zlink::connection::socket::{self, ReadResult};

/// Where the HAL's socket is, or any other Varlink socket of ours, such as the hardware simulator's
/// control socket. It is written as Varlink writes addresses:
///
/// - `unix:PATH`, or just `PATH`: a Unix socket file. Its path must be shorter than 108 bytes.
/// - `tcp:127.0.0.1:PORT` (or any address of `127.0.0.0/8`, or `tcp:[::1]:PORT`): TCP on the
///   loopback. Port 0, to listen, takes a free port, which [`Listener::endpoint`] tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A Unix socket file.
    Unix(PathBuf),
    /// TCP, on an address of the loopback.
    Tcp(SocketAddr),
}

/// Why an endpoint doesn't read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EndpointError {
    #[error("{0:?} is no address: write tcp:127.0.0.1:PORT")]
    NotAnAddress(String),
    #[error("{0} isn't on the loopback: only tcp:127.0.0.1:PORT (127.0.0.0/8, or [::1]) may reach a HAL")]
    NotLoopback(SocketAddr),
    #[error("no path: write unix:PATH")]
    NoPath,
}

/// The ports that the core and the hardware simulator meet on by default where TCP is the default
/// (Windows): the HAL's, and the simulator's control socket's.
pub const DEVELOPMENT_HAL_PORT: u16 = 8441;
pub const DEVELOPMENT_CONTROL_PORT: u16 = 8442;

impl Endpoint {
    /// TCP on `127.0.0.1`, at `port`.
    pub fn loopback(port: u16) -> Self {
        Endpoint::Tcp(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
    }

    /// The HAL's socket, where the core and the hardware simulator meet when neither is told
    /// another: `$XDG_RUNTIME_DIR/wrenway/hal.sock` on Unix (see [`Endpoint::development`]), and
    /// `tcp:127.0.0.1:8441` on Windows.
    pub fn development_default() -> Self {
        Self::development("hal.sock", DEVELOPMENT_HAL_PORT)
    }

    /// A development socket of ours: the file `name` in `$XDG_RUNTIME_DIR/wrenway/` (or in
    /// `wrenway-<user>/` in the temporary directory) on Unix, and `tcp:127.0.0.1:<port>` on Windows.
    pub fn development(name: &str, port: u16) -> Self {
        #[cfg(unix)]
        {
            let _ = port;
            Endpoint::Unix(runtime_dir().join(name))
        }
        #[cfg(not(unix))]
        {
            let _ = name;
            Self::loopback(port)
        }
    }

    /// Connects to whoever listens here.
    pub async fn connect(&self) -> std::io::Result<Socket> {
        let stream: Box<dyn ByteStream> = match self {
            #[cfg(unix)]
            Endpoint::Unix(path) => Box::new(tokio::net::UnixStream::connect(path).await?),
            #[cfg(not(unix))]
            Endpoint::Unix(_) => return Err(no_unix_sockets()),
            Endpoint::Tcp(address) => {
                let stream = tokio::net::TcpStream::connect(loopback_only(*address)?).await?;
                stream.set_nodelay(true)?;
                Box::new(stream)
            }
        };
        Ok(Socket(stream))
    }

    /// Listens here now, so a client can connect as soon as this returns. A Unix socket file left
    /// by a program that died is replaced; one that a running program still answers on is not, and
    /// neither is a TCP port something listens on.
    pub async fn bind(&self) -> std::io::Result<Listener> {
        match self {
            #[cfg(unix)]
            Endpoint::Unix(path) => {
                prepare_socket_path(path)?;
                let listener = tokio::net::UnixListener::bind(path)?;
                Ok(Listener { inner: Inner::Unix(listener), endpoint: self.clone(), owns_file: true })
            }
            #[cfg(not(unix))]
            Endpoint::Unix(_) => Err(no_unix_sockets()),
            Endpoint::Tcp(address) => {
                let listener = tokio::net::TcpListener::bind(loopback_only(*address)?).await?;
                let endpoint = Endpoint::Tcp(listener.local_addr()?);
                Ok(Listener { inner: Inner::Tcp(listener), endpoint, owns_file: false })
            }
        }
    }
}

impl FromStr for Endpoint {
    type Err = EndpointError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(address) = s.strip_prefix("tcp:") {
            let address: SocketAddr = address.parse().map_err(|_| EndpointError::NotAnAddress(address.into()))?;
            return loopback_only(address).map(Endpoint::Tcp).map_err(|_| EndpointError::NotLoopback(address));
        }
        let path = s.strip_prefix("unix:").unwrap_or(s);
        if path.is_empty() {
            return Err(EndpointError::NoPath);
        }
        Ok(Endpoint::Unix(path.into()))
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Endpoint::Unix(path) => write!(f, "unix:{}", path.display()),
            Endpoint::Tcp(address) => write!(f, "tcp:{address}"),
        }
    }
}

fn is_loopback(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
    }
}

fn loopback_only(address: SocketAddr) -> std::io::Result<SocketAddr> {
    if is_loopback(address.ip()) {
        Ok(address)
    } else {
        Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, EndpointError::NotLoopback(address)))
    }
}

#[cfg(not(unix))]
fn no_unix_sockets() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Unix sockets aren't available here: use TCP on the loopback, tcp:127.0.0.1:PORT",
    )
}

/// The directory for development sockets on Unix, shared by the core and the hardware simulator.
#[cfg(unix)]
fn runtime_dir() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("wrenway"),
        _ => {
            let user = std::env::var("USER").unwrap_or_else(|_| "developer".into());
            std::env::temp_dir().join(format!("wrenway-{user}"))
        }
    }
}

/// Makes the socket's directory, and removes a socket file that nothing answers on any more.
#[cfg(unix)]
fn prepare_socket_path(path: &std::path::Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if path.exists() {
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                format!("something already answers on {}; is another one running?", path.display()),
            ));
        }
        std::fs::remove_file(path)?;
    }
    Ok(())
}

/// A byte stream of any transport, so that the connections of every transport are of one type.
trait ByteStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin> ByteStream for T {}

/// A connection's stream, as zlink sees it: [`zlink::Connection::new`] takes it.
pub struct Socket(Box<dyn ByteStream>);

/// The connection zlink makes over a [`Socket`].
pub type Connection = zlink::Connection<Socket>;

impl fmt::Debug for Socket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Socket")
    }
}

impl socket::Socket for Socket {
    type ReadHalf = ReadHalf;
    type WriteHalf = WriteHalf;

    fn split(self) -> (ReadHalf, WriteHalf) {
        let (read, write) = tokio::io::split(self.0);
        (ReadHalf(read), WriteHalf(write))
    }

    fn join(read: ReadHalf, write: WriteHalf) -> zlink::Result<Self> {
        // `unsplit` panics on the halves of two streams.
        if read.0.is_pair_of(&write.0) { Ok(Socket(read.0.unsplit(write.0))) } else { Err(zlink::Error::SocketRead) }
    }
}

/// The half of a [`Socket`] that zlink reads from.
pub struct ReadHalf(tokio::io::ReadHalf<Box<dyn ByteStream>>);

impl fmt::Debug for ReadHalf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReadHalf")
    }
}

impl socket::ReadHalf for ReadHalf {
    // `AsyncReadExt::read` is cancel safe, which the trait requires. zlink without its `std`
    // feature has no error that carries an I/O error, so it is logged here.
    async fn read(&mut self, buf: &mut [u8]) -> zlink::Result<ReadResult> {
        match self.0.read(buf).await {
            Ok(n) => Ok(ReadResult::new(n)),
            Err(e) => {
                tracing::debug!("reading a Varlink socket failed: {e}");
                Err(zlink::Error::SocketRead)
            }
        }
    }
}

/// The half of a [`Socket`] that zlink writes to.
pub struct WriteHalf(tokio::io::WriteHalf<Box<dyn ByteStream>>);

impl fmt::Debug for WriteHalf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WriteHalf")
    }
}

impl socket::WriteHalf for WriteHalf {
    // `AsyncWriteExt::write` writes in one operation, so it is cancel safe, as the trait requires.
    async fn write(&mut self, buf: &[u8]) -> zlink::Result<usize> {
        self.0.write(buf).await.map_err(|e| {
            tracing::debug!("writing a Varlink socket failed: {e}");
            zlink::Error::SocketWrite
        })
    }

    async fn flush(&mut self) -> zlink::Result<()> {
        self.0.flush().await.map_err(|e| {
            tracing::debug!("flushing a Varlink socket failed: {e}");
            zlink::Error::SocketWrite
        })
    }
}

/// An [`Endpoint`] listened on, from [`Endpoint::bind`], or a socket systemd handed over
/// ([`Listener::handed_over`]): what a zlink server takes. A Unix socket file it bound itself is
/// removed when it is dropped; one systemd handed over stays.
pub struct Listener {
    inner: Inner,
    endpoint: Endpoint,
    /// Whether the socket file is this listener's to remove: true when it bound the file itself.
    #[cfg_attr(not(unix), allow(dead_code))]
    owns_file: bool,
}

enum Inner {
    #[cfg(unix)]
    Unix(tokio::net::UnixListener),
    Tcp(tokio::net::TcpListener),
}

impl Listener {
    /// A listening Unix socket that systemd opened and handed this process (socket activation:
    /// `ListenStream=` in a `.socket` unit, read with `sd_notify::listen_fds`). The socket and its
    /// file are systemd's: connections wait in its backlog while the program restarts, so the
    /// file is never removed, not even when this listener is dropped.
    ///
    /// Call it inside a Tokio runtime.
    #[cfg(unix)]
    pub fn handed_over(listener: std::os::unix::net::UnixListener) -> std::io::Result<Self> {
        let path = listener.local_addr()?.as_pathname().map(std::path::Path::to_path_buf).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "the socket handed over has no file: name one")
        })?;
        listener.set_nonblocking(true)?;
        let listener = tokio::net::UnixListener::from_std(listener)?;
        Ok(Listener { inner: Inner::Unix(listener), endpoint: Endpoint::Unix(path), owns_file: false })
    }

    /// Where it listens, the port it took included, for a TCP port 0.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    async fn accept_stream(&self) -> std::io::Result<Box<dyn ByteStream>> {
        Ok(match &self.inner {
            #[cfg(unix)]
            Inner::Unix(listener) => Box::new(listener.accept().await?.0),
            Inner::Tcp(listener) => {
                let (stream, _) = listener.accept().await?;
                stream.set_nodelay(true)?;
                Box::new(stream)
            }
        })
    }
}

impl fmt::Debug for Listener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Listener").field("endpoint", &self.endpoint).finish_non_exhaustive()
    }
}

impl zlink::Listener for Listener {
    type Socket = Socket;

    async fn accept(&mut self) -> zlink::Result<Option<Connection>> {
        loop {
            match self.accept_stream().await {
                Ok(stream) => return Ok(Some(Connection::new(Socket(stream)))),
                // A client that gave up before it was taken, which Windows reports for TCP: the
                // server serves on, since an error here would stop it.
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionAborted
                            | std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    tracing::debug!("a client of {} left before it was taken: {e}", self.endpoint);
                }
                Err(e) => {
                    tracing::warn!("{} can't take a client: {e}", self.endpoint);
                    return Err(zlink::Error::SocketRead);
                }
            }
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let (true, Inner::Unix(_), Endpoint::Unix(path)) = (self.owns_file, &self.inner, &self.endpoint) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tcp_on_the_loopback_reads_and_is_written_back_the_same() {
        for written in ["tcp:127.0.0.1:8441", "tcp:127.0.2.100:7000", "tcp:[::1]:8441", "tcp:127.0.0.1:0"] {
            let endpoint: Endpoint = written.parse().unwrap();

            assert!(matches!(endpoint, Endpoint::Tcp(_)), "{written}");
            assert_eq!(endpoint.to_string(), written);
        }
    }

    #[test]
    fn tcp_anywhere_but_the_loopback_is_refused() {
        for written in ["tcp:0.0.0.0:8441", "tcp:192.0.2.1:8441", "tcp:[::]:8441", "tcp:[2001:db8::1]:8441"] {
            assert!(matches!(written.parse::<Endpoint>(), Err(EndpointError::NotLoopback(_))), "{written}");
        }
    }

    #[test]
    fn tcp_needs_an_address_and_a_port_not_a_name() {
        for written in ["tcp:localhost:8441", "tcp:127.0.0.1", "tcp:", "tcp:127.0.0.1:port"] {
            assert!(matches!(written.parse::<Endpoint>(), Err(EndpointError::NotAnAddress(_))), "{written}");
        }
    }

    #[test]
    fn a_path_with_or_without_unix_is_a_unix_socket() {
        let with: Endpoint = "unix:/run/wrenway/hal.sock".parse().unwrap();
        let without: Endpoint = "/run/wrenway/hal.sock".parse().unwrap();

        assert_eq!(with, Endpoint::Unix("/run/wrenway/hal.sock".into()));
        assert_eq!(without, with);
        assert_eq!(with.to_string(), "unix:/run/wrenway/hal.sock");
        assert_eq!(with.to_string().parse::<Endpoint>().unwrap(), with);
    }

    #[test]
    fn no_path_is_no_unix_socket() {
        assert_eq!("".parse::<Endpoint>(), Err(EndpointError::NoPath));
        assert_eq!("unix:".parse::<Endpoint>(), Err(EndpointError::NoPath));
    }

    #[test]
    fn the_development_default_is_a_unix_socket_on_unix_and_loopback_tcp_elsewhere() {
        let endpoint = Endpoint::development_default();

        if cfg!(unix) {
            assert!(matches!(&endpoint, Endpoint::Unix(path) if path.ends_with("wrenway/hal.sock")), "{endpoint}");
        } else {
            assert_eq!(endpoint, Endpoint::loopback(DEVELOPMENT_HAL_PORT));
        }
    }

    #[tokio::test]
    async fn a_listener_on_port_0_tells_the_port_it_took() {
        let listener = Endpoint::loopback(0).bind().await.unwrap();

        let Endpoint::Tcp(address) = listener.endpoint() else { panic!("{:?}", listener.endpoint()) };
        assert_ne!(address.port(), 0);
        assert!(listener.endpoint().connect().await.is_ok());
    }

    #[tokio::test]
    async fn neither_end_goes_off_the_loopback_even_when_named_in_code() {
        let elsewhere = Endpoint::Tcp("192.0.2.1:8441".parse().unwrap());

        assert_eq!(elsewhere.bind().await.unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(elsewhere.connect().await.unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_unix_socket_file_is_gone_once_its_listener_is() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = Endpoint::Unix(dir.path().join("hal.sock"));

        let listener = endpoint.bind().await.unwrap();
        assert!(dir.path().join("hal.sock").exists());
        drop(listener);

        assert!(!dir.path().join("hal.sock").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_socket_something_answers_on_is_not_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = Endpoint::Unix(dir.path().join("hal.sock"));
        let _first = endpoint.bind().await.unwrap();

        assert_eq!(endpoint.bind().await.unwrap_err().kind(), std::io::ErrorKind::AddrInUse);
    }
}
