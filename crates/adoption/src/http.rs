//! A device's web UI, as a driver reaches it: plain HTTP/1.0 requests, one per connection, read
//! leniently (some switches end their header lines in a bare line feed, which strict clients
//! refuse), over HTTPS. A cookie goes back on later requests in its path.
//!
//! **HTTPS with a pinned certificate.** A device's certificate is self-signed at its first start,
//! so nothing can vouch for it: the first one it shows is pinned (its SHA-256 fingerprint,
//! [`fingerprint`]), and every later connection, at its address now or later at another, must show
//! the same one, or it is refused before anything is sent. A pin can be given in advance
//! ([`Web::pinned_to`]): the one kept with an adopted device, or seen when it was found.
//!
//! **Never plain HTTP instead** (#218). A driver says how its model is reached, HTTPS
//! ([`Web::https_only`]) or, for one with no HTTPS at all, plain HTTP ([`Web::plain`]). A failed or
//! slow handshake fails the request, so a busy device is never sent a password in the clear.
//!
//! **How it is reached** ([`Connector`]): directly at its address, or, for a device at its factory
//! address, through the HAL's relay to that device alone. TLS runs here either way, so the
//! certificate is checked by the driver, never by the HAL.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    str::FromStr,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject},
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
};
use wrenway_hal::varlink::Endpoint;

use crate::{Failure, WebPorts};

/// Why a connection was refused when the device showed a different identity key than the one pinned
/// for it: nothing was sent.
pub const OTHER_PIN: &str = "it showed a different identity key than the one pinned for it: replaced or reset?";

/// A certificate's SHA-256 fingerprint, as it is pinned and kept: 64 lowercase hex digits.
pub fn fingerprint(der: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, der).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// The fingerprint of the first certificate in `text`, in PEM, as a device's CLI prints one.
pub fn fingerprint_of_pem(text: &str) -> Option<String> {
    let at = text.find("-----BEGIN CERTIFICATE-----")?;
    CertificateDer::from_pem_slice(&text.as_bytes()[at..]).ok().map(|der| fingerprint(&der))
}

/// A byte stream to a device: a TCP connection, or a HAL's relay to it.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// How a driver opens its TCP streams to a device: directly at the address it is given, or, for the
/// one address it names, through a HAL relay to that device alone, whatever the port.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Connector {
    relay: Option<(Ipv4Addr, Endpoint)>,
}

#[derive(Serialize, Deserialize)]
struct SerialisedConnector {
    relay: Option<(Ipv4Addr, String)>,
}

impl Serialize for Connector {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SerialisedConnector { relay: self.relay.as_ref().map(|(at, ep)| (*at, ep.to_string())) }.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Connector {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = SerialisedConnector::deserialize(deserializer)?;
        let relay = match raw.relay {
            Some((at, ep)) => Some((at, Endpoint::from_str(&ep).map_err(serde::de::Error::custom)?)),
            None => None,
        };
        Ok(Connector { relay })
    }
}

impl Connector {
    /// Directly, at every address.
    pub fn direct() -> Connector {
        Connector::default()
    }

    /// Through `relay` for `at`, a factory address where the relay reaches the one device meant;
    /// directly at every other address, as once it has moved to its lease.
    pub fn relayed(at: Ipv4Addr, relay: Endpoint) -> Connector {
        Connector { relay: Some((at, relay)) }
    }

    /// Whether `at` is reached through a relay.
    pub fn relays(&self, at: Ipv4Addr) -> bool {
        self.relay.as_ref().is_some_and(|(relayed, _)| *relayed == at)
    }

    /// A stream to `at:port`.
    pub async fn connect(&self, at: Ipv4Addr, port: u16) -> std::io::Result<Box<dyn Stream>> {
        match &self.relay {
            Some((relayed, endpoint)) if *relayed == at => match endpoint {
                #[cfg(unix)]
                Endpoint::Unix(path) => Ok(Box::new(tokio::net::UnixStream::connect(path).await?)),
                #[cfg(not(unix))]
                Endpoint::Unix(_) => Err(std::io::Error::other("no Unix sockets here")),
                Endpoint::Tcp(address) => Ok(Box::new(at_once(TcpStream::connect(address).await?)?)),
            },
            _ => Ok(Box::new(at_once(TcpStream::connect(SocketAddr::from((at, port))).await?)?)),
        }
    }
}

/// `stream`, whose every message goes out at once: else a small one, as SSH's are, waits until the device
/// acknowledged the one before, some 40 ms.
fn at_once(stream: TcpStream) -> std::io::Result<TcpStream> {
    stream.set_nodelay(true)?;
    Ok(stream)
}

/// How a device's web UI is reached, as its driver says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Https,
    Http,
}

/// A client of one device's web UI, for one adoption: it keeps how it is reached, the certificate
/// it pinned and the cookies it was given.
pub struct Web {
    ports: WebPorts,
    answer: Duration,
    scheme: Scheme,
    connector: Connector,
    /// The pinned certificate's fingerprint, shared with every client [`Web::alongside`] it.
    pinned: Arc<Mutex<Option<String>>>,
    /// Cached TLS configuration so subsequent connections resume the TLS session instead of paying
    /// a full handshake on every request.
    tls_config: Option<Arc<rustls::ClientConfig>>,
    cookies: Vec<Cookie>,
}

/// An answer: its body. A switch's web UI answers 200 even to what it refuses, so the status says
/// little.
pub type Body = String;

impl Web {
    fn new(scheme: Scheme, ports: WebPorts, answer: Duration) -> Web {
        Web {
            ports,
            answer,
            scheme,
            connector: Connector::direct(),
            pinned: Arc::default(),
            tls_config: None,
            cookies: Vec::new(),
        }
    }

    /// Only for a model whose factory web interface has no TLS listener. Its relay carries HTTP.
    pub fn plain(ports: WebPorts, answer: Duration) -> Web {
        Web::new(Scheme::Http, ports, answer)
    }

    /// A client that reaches the web UI over HTTPS alone, and never over plain HTTP: for a model
    /// that always serves HTTPS, so that a failed handshake fails rather than sends in the clear.
    pub fn https_only(ports: WebPorts, answer: Duration) -> Web {
        Web::new(Scheme::Https, ports, answer)
    }

    /// The same client, its connections opened by `connector`.
    pub fn through(self, connector: Connector) -> Web {
        Web { connector, ..self }
    }

    /// The same client, the certificate whose fingerprint is `pin` pinned in advance: it is reached
    /// over HTTPS alone, and a connection that shows another is refused before anything is sent.
    pub fn pinned_to(self, pin: Option<String>) -> Web {
        match pin {
            Some(pin) => {
                let tls_config = pinned_tls_config(&pin).ok();
                Web { scheme: Scheme::Https, pinned: Arc::new(Mutex::new(Some(pin))), tls_config, ..self }
            }
            None => self,
        }
    }

    /// Another client of the same web UI, for a session of its own: the same certificate pinned,
    /// reached the same way, none of the cookies.
    pub fn alongside(&self) -> Web {
        Web {
            ports: self.ports,
            answer: self.answer,
            scheme: self.scheme,
            connector: self.connector.clone(),
            pinned: self.pinned.clone(),
            tls_config: self.tls_config.clone(),
            cookies: Vec::new(),
        }
    }

    /// The same client, which waits `answer` for an answer.
    pub fn waiting(self, answer: Duration) -> Web {
        Web { answer, ..self }
    }

    /// The fingerprint of the certificate pinned, once one is: given in advance, or the first shown.
    pub fn pinned(&self) -> Option<String> {
        self.pinned.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// `method` (`GET` or `POST`) of `target` at `at`, with a form `body` for a POST: its answer's
    /// body, or `None` when it gave none in time, or closed the connection without one.
    pub async fn request(
        &mut self,
        at: Ipv4Addr,
        method: &str,
        target: &str,
        body: Option<&str>,
    ) -> Result<Option<Body>, Failure> {
        let body = body.unwrap_or_default();
        let cookies = self.cookies_for(target);
        let request = format!(
            "{method} {target} HTTP/1.0\r\nHost: {at}\r\n{cookies}Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let tls_config = match self.scheme {
            Scheme::Https => Some(self.tls_config()?),
            Scheme::Http => None,
        };
        let answer = async {
            match tls_config {
                Some(config) => exchange(self.tls(config, at).await?, &request).await,
                None => {
                    let stream = self
                        .connector
                        .connect(at, self.ports.http)
                        .await
                        .map_err(|e| Failure::new(format!("its web UI at {at} doesn't answer: {e}")))?;
                    exchange(stream, &request).await
                }
            }
        };
        let bytes = match tokio::time::timeout(self.answer, answer).await {
            Ok(bytes) => bytes?,
            Err(_) => return Ok(None),
        };
        for cookie in cookies_of(&bytes, target) {
            self.cookies.retain(|kept| kept.name != cookie.name || kept.path != cookie.path);
            self.cookies.push(cookie);
        }
        Ok(body_of(&bytes))
    }

    /// Posts the file at `path` to `target` at `at` as a browser's form does (`multipart/form-data`):
    /// `fields` first, in their order, then the file as the field and by the name of `file`. Its answer's body, or `None` when it
    /// gave none within `wait`, which the whole upload takes from.
    pub async fn upload(
        &mut self,
        at: Ipv4Addr,
        target: &str,
        fields: &[(&str, &str)],
        (field, name): (&str, &str),
        path: &Path,
        wait: Duration,
    ) -> Result<Option<Body>, Failure> {
        const BOUNDARY: &str = "----WrenwayFormBoundary7d1c3f0a5b2e4968";
        let unread = |e: std::io::Error| Failure::new(format!("the file to send it couldn't be read: {e}"));
        let file = tokio::fs::File::open(path).await.map_err(unread)?;
        let size = file.metadata().await.map_err(unread)?.len();
        let mut head = String::new();
        for (name, value) in fields {
            head.push_str(&format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            ));
        }
        head.push_str(&format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        ));
        let tail = format!("\r\n--{BOUNDARY}--\r\n");
        let request = format!(
            "POST {target} HTTP/1.0\r\nHost: {at}\r\n{}Content-Type: multipart/form-data; boundary={BOUNDARY}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{head}",
            self.cookies_for(target),
            head.len() as u64 + size + tail.len() as u64,
        );
        let tls_config = match self.scheme {
            Scheme::Https => Some(self.tls_config()?),
            Scheme::Http => None,
        };
        let answer = async {
            let mut stream: Box<dyn Stream> = match tls_config {
                Some(config) => Box::new(self.tls(config, at).await?),
                None => self
                    .connector
                    .connect(at, self.ports.http)
                    .await
                    .map_err(|e| Failure::new(format!("its web UI at {at} doesn't answer: {e}")))?,
            };
            let broke = |e: std::io::Error| Failure::new(format!("its web UI broke off: {e}"));
            stream.write_all(request.as_bytes()).await.map_err(broke)?;
            // Never more than was announced, whatever became of the file meanwhile.
            tokio::io::copy(&mut file.take(size), &mut stream).await.map_err(broke)?;
            exchange(stream, &tail).await
        };
        match tokio::time::timeout(wait, answer).await {
            Ok(bytes) => Ok(body_of(&bytes?)),
            Err(_) => Ok(None),
        }
    }

    /// The `Cookie` line for `target`, or nothing.
    fn cookies_for(&self, target: &str) -> String {
        let mut matching: Vec<_> = self.cookies.iter().filter(|c| c.matches(target)).collect();
        matching.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        if matching.is_empty() {
            return String::new();
        }
        let all: Vec<_> = matching.iter().map(|c| format!("{}={}", c.name, c.value)).collect();
        format!("Cookie: {}\r\n", all.join("; "))
    }

    /// The shared TLS client configuration for this `Web`, created once so `rustls` resumes TLS
    /// sessions across connections instead of paying a full handshake on every request.
    fn tls_config(&mut self) -> Result<Arc<rustls::ClientConfig>, Failure> {
        if let Some(config) = &self.tls_config {
            return Ok(config.clone());
        }
        let config = build_tls_config(self.pinned.clone())?;
        self.tls_config = Some(config.clone());
        Ok(config)
    }

    /// A TLS connection to `at`'s web UI, its certificate pinned, or checked against the pinned one.
    async fn tls(
        &self,
        config: Arc<rustls::ClientConfig>,
        at: Ipv4Addr,
    ) -> Result<tokio_rustls::client::TlsStream<Box<dyn Stream>>, Failure> {
        let connect = async {
            let stream = self
                .connector
                .connect(at, self.ports.https)
                .await
                .map_err(|e| Failure::new(format!("its web UI at {at} doesn't answer: {e}")))?;
            let name = ServerName::IpAddress(std::net::IpAddr::V4(at).into());
            tokio_rustls::TlsConnector::from(config).connect(name, stream).await.map_err(|e| {
                match e.get_ref().and_then(|inner| inner.downcast_ref::<rustls::Error>()) {
                    Some(rustls::Error::General(why)) => Failure::new(why.clone()),
                    _ => Failure::new(format!("its web UI at {at} didn't take HTTPS: {e}")),
                }
            })
        };
        tokio::time::timeout(self.answer, connect)
            .await
            .map_err(|_| Failure::new(format!("its web UI at {at} doesn't answer")))?
    }
}

/// TLS over `stream`, a connection to the device at `at` that isn't its web UI, such as its FTP
/// server's: refused before anything is sent unless it shows the certificate whose fingerprint is
/// `pin`.
pub async fn pinned_tls(stream: Box<dyn Stream>, at: Ipv4Addr, pin: &str) -> Result<Box<dyn Stream>, Failure> {
    let name = ServerName::IpAddress(std::net::IpAddr::V4(at).into());
    let connected = tokio_rustls::TlsConnector::from(pinned_tls_config(pin)?).connect(name, stream).await;
    connected.map(|tls| Box::new(tls) as Box<dyn Stream>).map_err(|e| {
        match e.get_ref().and_then(|inner| inner.downcast_ref::<rustls::Error>()) {
            Some(rustls::Error::General(why)) => Failure::new(why.clone()),
            _ => Failure::new(format!("it didn't take TLS: {e}")),
        }
    })
}

/// Builds a `rustls::ClientConfig` pinned to `pinned` with in-memory TLS session resumption.
fn build_tls_config(pinned: Arc<Mutex<Option<String>>>) -> Result<Arc<rustls::ClientConfig>, Failure> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(Pin { pinned, provider: provider.clone() });
    Ok(Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| Failure::new(e.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth(),
    ))
}

/// Shared TLS client configurations keyed by pinned certificate fingerprint, so repeat visits to
/// an already-pinned device (such as keeping an adopted switch to the plan) resume its TLS session
/// across runs instead of paying a full RSA/ECDHE handshake on the switch's CPU every time.
fn pinned_tls_config(pin: &str) -> Result<Arc<rustls::ClientConfig>, Failure> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<rustls::ClientConfig>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let mut map = cache.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(config) = map.get(pin) {
        return Ok(config.clone());
    }
    if map.len() >= 64 {
        map.clear();
    }
    let config = build_tls_config(Arc::new(Mutex::new(Some(pin.to_string()))))?;
    map.insert(pin.to_string(), config.clone());
    Ok(config)
}

/// Sends `request` and reads the answer to its end, as it came.
async fn exchange(mut stream: impl AsyncRead + AsyncWrite + Unpin, request: &str) -> Result<Vec<u8>, Failure> {
    stream.write_all(request.as_bytes()).await.map_err(|e| Failure::new(format!("its web UI broke off: {e}")))?;
    let mut bytes = Vec::new();
    // A connection closed without a word is no answer; a TLS connection closed without its notice
    // after a whole answer is still the answer.
    // Bound a reply from an unknown device, including a login page during discovery.
    const LIMIT: u64 = 2 * 1024 * 1024;
    let _ = stream.take(LIMIT + 1).read_to_end(&mut bytes).await;
    if bytes.len() as u64 > LIMIT {
        return Err(Failure::new("its web page is too large"));
    }
    Ok(bytes)
}

/// Cookies are matched by path so path-scoped login cookies aren't sent to settings pages.
#[derive(PartialEq, Eq, Debug)]
struct Cookie {
    name: String,
    value: String,
    path: String,
}

impl Cookie {
    fn matches(&self, target: &str) -> bool {
        let path = target.split('?').next().unwrap_or_default();
        path.strip_prefix(&self.path)
            .is_some_and(|rest| rest.is_empty() || self.path.ends_with('/') || rest.starts_with('/'))
    }
}

fn cookies_of(bytes: &[u8], target: &str) -> Vec<Cookie> {
    let text = String::from_utf8_lossy(bytes);
    let default = target
        .split('?')
        .next()
        .and_then(|p| p.rsplit_once('/'))
        .map(|(dir, _)| dir)
        .filter(|dir| !dir.is_empty())
        .unwrap_or("/");
    text.lines()
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(_, header)| {
            let mut fields = header.split(';');
            let (name, value) = fields.next()?.split_once('=')?;
            let path = fields
                .filter_map(|f| f.split_once('='))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case("path"))
                .map(|(_, v)| v.trim())
                .filter(|p| p.starts_with('/'))
                .unwrap_or(default);
            (!name.trim().is_empty()).then(|| Cookie {
                name: name.trim().into(),
                value: value.trim().into(),
                path: path.into(),
            })
        })
        .collect()
}

/// The body of an HTTP answer: what follows the first empty line, whether its lines end in CR LF or
/// a bare LF. `None` for no answer at all.
pub fn body_of(bytes: &[u8]) -> Option<Body> {
    if bytes.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(bytes);
    let at =
        [("\r\n\r\n", 4), ("\n\n", 2), ("\n\r\n", 3)].iter().filter_map(|(s, n)| text.find(s).map(|i| i + n)).min();
    Some(at.map_or_else(String::new, |at| text[at..].to_string()))
}

/// Pins the first certificate a switch shows, unless one is pinned already, and refuses any other.
#[derive(Debug)]
struct Pin {
    pinned: Arc<Mutex<Option<String>>>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let shown = fingerprint(end_entity.as_ref());
        let mut pinned = self.pinned.lock().unwrap_or_else(|p| p.into_inner());
        match pinned.as_deref() {
            None => *pinned = Some(shown),
            Some(pin) if pin == shown => {}
            Some(_) => return Err(rustls::Error::General(OTHER_PIN.into())),
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// A form's fields, `a=1&b=2`, each value encoded.
pub fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(name, value)| format!("{name}={}", encoded(value))).collect::<Vec<_>>().join("&")
}

/// `text` as it goes in a form or a query: every byte but letters, digits and `-._~` as `%XX`.
pub fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_follows_the_first_empty_line_whether_lines_end_in_cr_lf_or_a_bare_lf() {
        assert_eq!(body_of(b"HTTP/1.1 200 OK\r\nA: b\r\n\r\nOK"), Some("OK".into()));
        assert_eq!(body_of(b"HTTP/1.1 200 OK\nContent-Type: text/html\n\nOK"), Some("OK".into()));
        assert_eq!(body_of(b""), None, "no answer");
    }

    #[test]
    fn a_cookie_is_read_from_the_head_alone_whether_lines_end_in_cr_lf_or_a_bare_lf() {
        let answer =
            b"HTTP/1.1 200 OK\nSet-Cookie: HTTPS_XSSID=0A1B; Secure; HttpOnly; SameSite=Strict \n\nSet-Cookie: x=y";
        assert_eq!(
            cookies_of(answer, "/"),
            [Cookie { name: "HTTPS_XSSID".into(), value: "0A1B".into(), path: "/".into() }]
        );
        let cookies = cookies_of(b"HTTP/1.1 200 OK\r\nset-cookie: a=1\r\n\r\nOK", "/dir/site");
        assert_eq!(cookies[0].path, "/dir");
        assert!(cookies[0].matches("/dir/other"));
        assert!(!cookies[0].matches("/directory"));
        assert!(cookies_of(b"HTTP/1.1 200 OK\r\n\r\nOK", "/").is_empty());
    }

    #[test]
    fn only_the_site_cookie_goes_to_the_switch_settings() {
        let cookies = cookies_of(b"Set-Cookie: a=1; Path=/\r\nSet-Cookie: b=2; path=/login.cgi\r\n\r\n", "/login.cgi");
        assert!(cookies[0].matches("/sysInfo.html"));
        assert!(cookies[1].matches("/login.cgi?again"));
        assert!(!cookies[1].matches("/sysInfo.html"));
    }

    #[test]
    fn the_first_certificate_is_pinned_and_another_refused_after() {
        let certificate = || {
            let key = rcgen::KeyPair::generate().unwrap();
            CertificateDer::from(
                rcgen::CertificateParams::new(Vec::<String>::new()).unwrap().self_signed(&key).unwrap().der().to_vec(),
            )
        };
        let (first, other) = (certificate(), certificate());
        let pin = Pin { pinned: Arc::default(), provider: Arc::new(rustls::crypto::ring::default_provider()) };
        let name = ServerName::IpAddress(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST).into());
        let verify = |c: &CertificateDer<'_>| pin.verify_server_cert(c, &[], &name, &[], UnixTime::now()).is_ok();
        assert!(verify(&first));
        assert!(verify(&first), "the same one again");
        assert!(!verify(&other), "another");
    }

    #[test]
    fn a_certificate_a_cli_prints_has_the_fingerprint_it_is_pinned_by() {
        let key = rcgen::KeyPair::generate().unwrap();
        let certificate = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap().self_signed(&key).unwrap();
        let printed = format!("show ca …\ncertificate: default\n{}\nRouter(config)# ", certificate.pem());
        assert_eq!(fingerprint_of_pem(&printed), Some(fingerprint(certificate.der())));
        assert_eq!(fingerprint_of_pem("% Parse error"), None);
    }

    /// Whether `request` is all there: its head, and as much after it as the head says.
    fn whole(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request);
        let Some((head, _)) = text.split_once("\r\n\r\n") else { return false };
        let length = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, value)| value.trim().parse().unwrap());
        request.len() >= head.len() + 4 + length
    }

    async fn served() -> (std::net::SocketAddr, String, Arc<std::sync::Mutex<Vec<String>>>) {
        let key = rcgen::KeyPair::generate().unwrap();
        let certificate = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap().self_signed(&key).unwrap();
        let pin = fingerprint(certificate.der());
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
            )
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let read = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = read.clone();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let (acceptor, log) = (acceptor.clone(), log.clone());
                tokio::spawn(async move {
                    let Ok(mut stream) = acceptor.accept(stream).await else { return };
                    let (mut request, mut buffer) = (Vec::new(), [0u8; 4096]);
                    while !whole(&request) {
                        match stream.read(&mut buffer).await {
                            Ok(n) if n > 0 => request.extend_from_slice(&buffer[..n]),
                            _ => break,
                        }
                    }
                    log.lock().unwrap().push(String::from_utf8_lossy(&request).into_owned());
                    let _ = stream.write_all(b"HTTP/1.0 200 OK\r\n\r\nok").await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        (address, pin, read)
    }

    #[tokio::test]
    async fn a_file_goes_up_as_a_browsers_form_sends_it() {
        let (address, pin, read) = served().await;
        let at = Ipv4Addr::new(192, 0, 2, 1);
        let mut web = Web::https_only(WebPorts { http: 80, https: 443 }, Duration::from_secs(5))
            .through(Connector::relayed(at, Endpoint::Tcp(address)))
            .pinned_to(Some(pin));
        let path = std::env::temp_dir().join(format!("wrenway-upload-{}", std::process::id()));
        std::fs::write(&path, b"an image").unwrap();
        let answer =
            web.upload(at, "/up", &[("name", "value")], ("file", "firmware.bin"), &path, Duration::from_secs(5)).await;
        std::fs::remove_file(&path).unwrap();
        assert_eq!(answer.unwrap().as_deref(), Some("ok"));
        let sent = read.lock().unwrap()[0].clone();
        assert!(sent.starts_with("POST /up HTTP/1.0\r\n"), "{sent}");
        assert!(sent.contains("multipart/form-data; boundary="), "{sent}");
        assert!(sent.contains("name=\"file\"; filename=\"firmware.bin\""), "{sent}");
        assert!(sent.contains("image\r\n--"), "{sent}");
    }

    #[tokio::test]
    async fn a_pin_given_ahead_refuses_another_certificate_before_anything_is_sent() {
        let (address, pin, read) = served().await;
        let at = Ipv4Addr::new(192, 0, 2, 1);
        let web = |pin: &str| {
            Web::https_only(WebPorts { http: 80, https: 443 }, Duration::from_secs(5))
                .through(Connector::relayed(at, Endpoint::Tcp(address)))
                .pinned_to(Some(pin.to_string()))
        };

        let refused = web(&"0".repeat(64)).request(at, "POST", "/login", Some("password=secret")).await.unwrap_err();
        assert_eq!(refused.0, OTHER_PIN);
        assert!(read.lock().unwrap().is_empty(), "nothing was sent: {:?}", read.lock().unwrap());

        let answer = web(&pin).request(at, "GET", "/", None).await.unwrap().expect("an answer");
        assert_eq!(answer, "ok", "its own certificate, reached through the relay");
        assert_eq!(read.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_pinned_client_reuses_its_tls_session_and_refuses_a_different_certificate_after() {
        let (first_addr, first_pin, first_read) = served().await;
        let (second_addr, _second_pin, second_read) = served().await;
        let at = Ipv4Addr::new(192, 0, 2, 2);

        let mut client = Web::https_only(WebPorts { http: 80, https: 443 }, Duration::from_secs(5))
            .through(Connector::relayed(at, Endpoint::Tcp(first_addr)))
            .pinned_to(Some(first_pin.clone()));
        assert_eq!(client.request(at, "GET", "/one", None).await.unwrap().as_deref(), Some("ok"));
        assert_eq!(client.request(at, "GET", "/two", None).await.unwrap().as_deref(), Some("ok"));

        // A new Web pinned to the same fingerprint shares the cached TLS config and still works.
        let mut again = Web::https_only(WebPorts { http: 80, https: 443 }, Duration::from_secs(5))
            .through(Connector::relayed(at, Endpoint::Tcp(first_addr)))
            .pinned_to(Some(first_pin.clone()));
        assert_eq!(again.request(at, "GET", "/three", None).await.unwrap().as_deref(), Some("ok"));
        assert_eq!(first_read.lock().unwrap().len(), 3);

        // If another server with a different certificate answers at the same address, the cached
        // pin still refuses it before sending anything.
        let mut imposter = Web::https_only(WebPorts { http: 80, https: 443 }, Duration::from_secs(5))
            .through(Connector::relayed(at, Endpoint::Tcp(second_addr)))
            .pinned_to(Some(first_pin));
        let refused = imposter.request(at, "POST", "/login", Some("password=secret")).await.unwrap_err();
        assert_eq!(refused.0, OTHER_PIN);
        assert!(second_read.lock().unwrap().is_empty(), "nothing was sent to the imposter");
    }

    #[test]
    fn a_form_encodes_every_value() {
        assert_eq!(form(&[("comm_name", "a b&c"), ("comm_access", "0")]), "comm_name=a%20b%26c&comm_access=0");
    }

    #[test]
    fn connector_round_trips_through_json() {
        let direct = Connector::direct();
        assert_eq!(serde_json::from_str::<Connector>(&serde_json::to_string(&direct).unwrap()).unwrap(), direct);
        let relayed = Connector::relayed(Ipv4Addr::new(192, 0, 2, 1), Endpoint::loopback(9443));
        assert_eq!(serde_json::from_str::<Connector>(&serde_json::to_string(&relayed).unwrap()).unwrap(), relayed);
    }
}
