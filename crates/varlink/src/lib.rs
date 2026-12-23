//! How the core and a HAL program reach each other, and the core and a plugin: a Unix socket, or TCP
//! on the loopback.
//!
//! zlink carries Varlink over any byte stream, but ships only a Unix socket transport, and only on
//! Unix. This is ours: an [`Endpoint`] names where to meet, [`Endpoint::bind`] listens there and
//! [`Endpoint::connect`] connects, and either way zlink gets a [`Socket`] over the stream. The Unix
//! socket is the default on Linux and loopback TCP on Windows, which has no Unix sockets in Tokio;
//! each works on Linux, so the tests cover both. On an appliance systemd binds the HAL's socket and
//! each plugin's, and hands it over ([`Listener::from_systemd`]); such a listener never removes the
//! file.
//!
//! A crate of its own, so that a plugin carries Varlink without the HAL contract. `wrenway_hal::varlink`
//! has it all under its own name.
//!
//! TCP is refused anywhere but the loopback: only the HAL is privileged (ADR 0002), so nothing
//! but the core may reach it, and nothing off this computer can reach the loopback.

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    str::FromStr,
    sync::Arc,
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
        Ok(Socket { stream: self.connect_stream().await?, client: None })
    }

    /// Connects to whoever listens here, for the bare bytes: for a caller that reads Varlink itself,
    /// as the core does from a plugin, whose answers it doesn't trust.
    pub async fn connect_stream(&self) -> std::io::Result<Stream> {
        Ok(match self {
            #[cfg(unix)]
            Endpoint::Unix(path) => Box::new(tokio::net::UnixStream::connect(path).await?),
            #[cfg(not(unix))]
            Endpoint::Unix(_) => return Err(no_unix_sockets()),
            Endpoint::Tcp(address) => {
                let stream = tokio::net::TcpStream::connect(loopback_only(*address)?).await?;
                stream.set_nodelay(true)?;
                Box::new(stream)
            }
        })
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
                Ok(Listener {
                    inner: Inner::Unix(listener),
                    endpoint: self.clone(),
                    owns_file: true,
                    clients: A_CLIENT,
                })
            }
            #[cfg(not(unix))]
            Endpoint::Unix(_) => Err(no_unix_sockets()),
            Endpoint::Tcp(address) => {
                let listener = tokio::net::TcpListener::bind(loopback_only(*address)?).await?;
                let endpoint = Endpoint::Tcp(listener.local_addr()?);
                Ok(Listener { inner: Inner::Tcp(listener), endpoint, owns_file: false, clients: A_CLIENT })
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
pub trait ByteStream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin> ByteStream for T {}

/// A connection's bytes, whatever carries them.
pub type Stream = Box<dyn ByteStream>;

/// A connection's stream, as zlink sees it: [`zlink::Connection::new`] takes it.
pub struct Socket {
    stream: Stream,
    /// Who is at the other end, for a socket a [`Listener`] took, such as "the core on
    /// unix:/run/wrenway/hal.sock": the line that says it went away names it. None for a socket
    /// this side connected.
    client: Option<Arc<str>>,
}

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
        let (read, write) = tokio::io::split(self.stream);
        (ReadHalf(read), WriteHalf { half: write, client: self.client })
    }

    fn join(read: ReadHalf, write: WriteHalf) -> zlink::Result<Self> {
        // `unsplit` panics on the halves of two streams.
        if read.0.is_pair_of(&write.half) {
            Ok(Socket { stream: read.0.unsplit(write.half), client: write.client })
        } else {
            Err(zlink::Error::SocketRead)
        }
    }
}

/// The half of a [`Socket`] that zlink reads from.
pub struct ReadHalf(tokio::io::ReadHalf<Stream>);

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
pub struct WriteHalf {
    half: tokio::io::WriteHalf<Stream>,
    client: Option<Arc<str>>,
}

impl fmt::Debug for WriteHalf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WriteHalf")
    }
}

impl WriteHalf {
    /// What zlink is told when a write fails. A client a listener took that went away is an
    /// ordinary thing, which the core restarting does: an info line says so, and
    /// [`QuietDisconnects`] drops the warning zlink logs of it next. Any other failure is zlink's to
    /// warn of.
    fn failed(&self, doing: &str, e: std::io::Error) -> zlink::Error {
        let went_away = matches!(
            e.kind(),
            std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::NotConnected
        );
        match &self.client {
            Some(client) if went_away => {
                tracing::info!("{client} went away: {e}");
                CLIENT_WENT_AWAY.set(true);
            }
            _ => tracing::debug!("{doing} a Varlink socket failed: {e}"),
        }
        zlink::Error::SocketWrite
    }
}

impl socket::WriteHalf for WriteHalf {
    // `AsyncWriteExt::write` writes in one operation, so it is cancel safe, as the trait requires.
    async fn write(&mut self, buf: &[u8]) -> zlink::Result<usize> {
        CLIENT_WENT_AWAY.set(false);
        self.half.write(buf).await.map_err(|e| self.failed("writing", e))
    }

    async fn flush(&mut self) -> zlink::Result<()> {
        CLIENT_WENT_AWAY.set(false);
        self.half.flush().await.map_err(|e| self.failed("flushing", e))
    }
}

thread_local! {
    /// Whether the last write on this thread failed because a client a listener took went away.
    /// zlink's server writes and then logs the failure in one go, on the thread that runs it, so
    /// this still tells of that write when [`QuietDisconnects`] sees zlink's warning of it.
    static CLIENT_WENT_AWAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A `tracing` layer that drops the one warning zlink's server logs when a client went away in
/// the ordinary way: `Error writing to client 1: SocketWrite`, as the HAL writes an observation to
/// a core that just restarted. The socket said so already, in an info line that names the client
/// ([`Listener::serving`]). Add it to the subscriber of a program that runs a zlink server.
///
/// zlink logs that warning itself, inside its server, for any failed write, and its error says
/// nothing more than `SocketWrite`. It can't be headed off either: the server writes to an
/// observation stream's connection without reading from it, so a core gone shows only as the write
/// fails. Turning zlink's warnings down would hide its real errors with it. So the socket, which
/// sees the I/O error, marks the write that failed because the client went away, and this layer
/// drops zlink's warning only when it is of such a write. A write that failed any other way, and
/// every other warning of zlink's, still shows.
#[derive(Debug, Clone, Copy, Default)]
pub struct QuietDisconnects;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for QuietDisconnects {
    fn event_enabled(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) -> bool {
        let metadata = event.metadata();
        if metadata.target() != "zlink_core::server" || *metadata.level() != tracing::Level::WARN {
            return true;
        }
        let mut message = Message(None);
        event.record(&mut message);
        let of_a_write = message.0.is_some_and(|m| m.starts_with("Error writing to client"));
        // Taken, so that the mark tells of one warning alone.
        !(of_a_write && CLIENT_WENT_AWAY.take())
    }
}

/// The message of a `tracing` event.
struct Message(Option<String>);

impl tracing::field::Visit for Message {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            self.0 = Some(format!("{value:?}"));
        }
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
    /// Who its clients are, as the line that says one went away names it ([`Listener::serving`]).
    clients: &'static str,
}

/// Whom a listener serves, unless told ([`Listener::serving`]).
const A_CLIENT: &str = "a client";

enum Inner {
    #[cfg(unix)]
    Unix(tokio::net::UnixListener),
    Tcp(tokio::net::TcpListener),
}

impl Listener {
    /// The socket systemd opened and handed this process (socket activation: `ListenStream=` in a
    /// `.socket` unit), when it handed one; none when something else started it. It is refused when
    /// systemd handed more than one. Only the first call finds it.
    ///
    /// Call it inside a Tokio runtime.
    #[cfg(unix)]
    pub fn from_systemd() -> std::io::Result<Option<Self>> {
        use std::{
            os::fd::FromRawFd,
            sync::atomic::{AtomicBool, Ordering},
        };
        static TAKEN: AtomicBool = AtomicBool::new(false);
        if TAKEN.swap(true, Ordering::SeqCst) {
            return Ok(None);
        }
        let mut fds = sd_notify::listen_fds()?;
        match (fds.next(), fds.len()) {
            (None, _) => Ok(None),
            // SAFETY: systemd passed this descriptor to this process (`LISTEN_PID` names it), and
            // nothing else here owns it: it is taken once. Rust can't check that; systemd's protocol
            // guarantees it.
            (Some(fd), 0) => Self::handed_over(unsafe { std::os::unix::net::UnixListener::from_raw_fd(fd) }).map(Some),
            (Some(_), more) => Err(std::io::Error::other(format!(
                "systemd passed {} sockets; this program listens on one (ListenStream=)",
                more + 1
            ))),
        }
    }

    /// The same, of a listening Unix socket already taken from systemd. The socket and its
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
        Ok(Listener {
            inner: Inner::Unix(listener),
            endpoint: Endpoint::Unix(path),
            owns_file: false,
            clients: A_CLIENT,
        })
    }

    /// Where it listens, the port it took included, for a TCP port 0.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Names whom it serves, "the core" for the HAL's socket: a client that goes away while it is
    /// written to is logged as "the core on unix:… went away", at info, since that is ordinary
    /// (see [`QuietDisconnects`]). Unnamed, it is "a client".
    pub fn serving(mut self, clients: &'static str) -> Self {
        self.clients = clients;
        self
    }

    /// The next client's bare bytes: for a server that speaks no Varlink, such as one that
    /// misbehaves in a test. A zlink server takes the listener itself.
    pub async fn accept_stream(&self) -> std::io::Result<Stream> {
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
                Ok(stream) => {
                    let client = format!("{} on {}", self.clients, self.endpoint);
                    return Ok(Some(Connection::new(Socket { stream, client: Some(client.into()) })));
                }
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

    /// The events a subscriber with [`QuietDisconnects`] lets through: level, target and message.
    #[derive(Clone, Default)]
    struct Logged(Arc<std::sync::Mutex<Vec<(tracing::Level, String, String)>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Logged {
        fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
            let mut message = Message(None);
            event.record(&mut message);
            let metadata = event.metadata();
            let line = (*metadata.level(), metadata.target().to_owned(), message.0.unwrap_or_default());
            self.0.lock().unwrap().push(line);
        }
    }

    /// Runs `f` with a subscriber that has [`QuietDisconnects`], and tells what it let through.
    fn logged(f: impl FnOnce()) -> Vec<(tracing::Level, String, String)> {
        use tracing_subscriber::layer::SubscriberExt;
        let logged = Logged::default();
        let subscriber = tracing_subscriber::registry().with(QuietDisconnects).with(logged.clone());
        tracing::subscriber::with_default(subscriber, f);
        logged.0.lock().unwrap().clone()
    }

    /// zlink's warning of a failed write, as its server logs it.
    fn zlink_warns_of_a_write() {
        tracing::warn!(target: "zlink_core::server", "Error writing to client {}: {:?}", 1, zlink::Error::SocketWrite);
    }

    #[test]
    fn zlinks_warning_of_a_write_to_a_client_that_went_away_is_dropped() {
        let logged = logged(|| {
            CLIENT_WENT_AWAY.set(true);
            zlink_warns_of_a_write();
        });

        assert_eq!(logged, []);
    }

    #[test]
    fn zlinks_warning_of_a_write_that_failed_any_other_way_still_shows() {
        let logged = logged(|| {
            CLIENT_WENT_AWAY.set(false);
            zlink_warns_of_a_write();
        });

        assert_eq!(logged.len(), 1);
        assert_eq!(logged[0].0, tracing::Level::WARN);
        assert_eq!(logged[0].2, "Error writing to client 1: SocketWrite");
    }

    #[test]
    fn a_client_that_went_away_quiets_one_warning_and_no_other() {
        let logged = logged(|| {
            CLIENT_WENT_AWAY.set(true);
            tracing::warn!(target: "zlink_core::server", "Error writing to connection: {:?}", zlink::Error::SocketWrite);
            zlink_warns_of_a_write();
            zlink_warns_of_a_write();
        });

        let messages: Vec<_> = logged.iter().map(|(_, _, message)| message.as_str()).collect();
        assert_eq!(messages, ["Error writing to connection: SocketWrite", "Error writing to client 1: SocketWrite"]);
    }
}
