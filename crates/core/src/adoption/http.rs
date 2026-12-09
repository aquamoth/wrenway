//! A switch's web UI, as a driver reaches it: plain HTTP/1.0 requests, one per connection, read
//! leniently (a GS1900's answers end their header lines in a bare line feed, which strict clients
//! refuse), over HTTPS where it serves it. A cookie it sets goes back with every later request: a
//! GS1900's session is one.
//!
//! **HTTPS with a pinned certificate.** A switch's certificate is self-signed at its first start, so
//! nothing can vouch for it: the first one it shows is pinned, and every later connection, at its
//! address now or later at another, must show the same one, or it is refused. One that serves no
//! HTTPS at the first connection is reached over plain HTTP from then on, which the log says; one
//! that served HTTPS once is never reached over plain HTTP.

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
};

use super::{Failure, WebPorts};

/// How a switch's web UI is reached, decided at the first connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Https,
    Http,
}

/// A client of one switch's web UI, for one adoption: it keeps how it reached it, the certificate it
/// pinned and the cookies it was given.
pub struct Web {
    ports: WebPorts,
    answer: Duration,
    scheme: Option<Scheme>,
    pinned: Arc<Mutex<Option<Vec<u8>>>>,
    cookies: Vec<(String, String)>,
}

/// An answer: its body. A switch's web UI answers 200 even to what it refuses, so the status says
/// little.
pub type Body = String;

impl Web {
    pub fn new(ports: WebPorts, answer: Duration) -> Web {
        Web { ports, answer, scheme: None, pinned: Arc::default(), cookies: Vec::new() }
    }

    /// A client that reaches the web UI over HTTPS alone, and never over plain HTTP: for a model
    /// that always serves HTTPS, so that a failed handshake fails rather than sends in the clear.
    pub fn https_only(ports: WebPorts, answer: Duration) -> Web {
        Web { scheme: Some(Scheme::Https), ..Web::new(ports, answer) }
    }

    /// Another client of the same web UI, for a session of its own: the same certificate pinned,
    /// reached the same way, none of the cookies.
    pub fn alongside(&self) -> Web {
        Web {
            ports: self.ports,
            answer: self.answer,
            scheme: self.scheme,
            pinned: self.pinned.clone(),
            cookies: Vec::new(),
        }
    }

    /// Whether it reaches the web UI over HTTPS, once it has reached it.
    pub fn over_https(&self) -> Option<bool> {
        self.scheme.map(|s| s == Scheme::Https)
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
        let cookies = if self.cookies.is_empty() {
            String::new()
        } else {
            let all: Vec<String> = self.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect();
            format!("Cookie: {}\r\n", all.join("; "))
        };
        let request = format!(
            "{method} {target} HTTP/1.0\r\nHost: {at}\r\n{cookies}Content-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let scheme = match self.scheme {
            Some(scheme) => scheme,
            None => {
                let scheme = match self.tls(at).await {
                    Ok(_) => Scheme::Https,
                    Err(e) => {
                        tracing::warn!("{at} serves no HTTPS ({e}): its web UI is reached over plain HTTP");
                        Scheme::Http
                    }
                };
                self.scheme = Some(scheme);
                scheme
            }
        };
        let answer = async {
            match scheme {
                Scheme::Https => exchange(self.tls(at).await?, &request).await,
                Scheme::Http => {
                    let stream = TcpStream::connect(SocketAddr::from((at, self.ports.http)))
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
        for (name, value) in cookies_of(&bytes) {
            self.cookies.retain(|(kept, _)| *kept != name);
            self.cookies.push((name, value));
        }
        Ok(body_of(&bytes))
    }

    /// A TLS connection to `at`'s web UI, its certificate pinned, or checked against the pinned one.
    async fn tls(&self, at: Ipv4Addr) -> Result<tokio_rustls::client::TlsStream<TcpStream>, Failure> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = Arc::new(Pin { pinned: self.pinned.clone(), provider: provider.clone() });
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| Failure::new(e.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth();
        let connect = async {
            let stream = TcpStream::connect(SocketAddr::from((at, self.ports.https)))
                .await
                .map_err(|e| Failure::new(format!("its web UI at {at} doesn't answer: {e}")))?;
            let name = ServerName::IpAddress(std::net::IpAddr::V4(at).into());
            tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, stream).await.map_err(|e| {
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

/// Sends `request` and reads the answer to its end, as it came.
async fn exchange(mut stream: impl AsyncRead + AsyncWrite + Unpin, request: &str) -> Result<Vec<u8>, Failure> {
    stream.write_all(request.as_bytes()).await.map_err(|e| Failure::new(format!("its web UI broke off: {e}")))?;
    let mut bytes = Vec::new();
    // A connection closed without a word is no answer; a TLS connection closed without its notice
    // after a whole answer is still the answer.
    let _ = stream.read_to_end(&mut bytes).await;
    Ok(bytes)
}

/// The cookies an HTTP answer sets, by name, read leniently as its body is: `Set-Cookie: a=b; …`.
pub fn cookies_of(bytes: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(bytes);
    let head = text.split("\n\n").next().unwrap_or_default().split("\r\n\r\n").next().unwrap_or_default();
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("set-cookie"))
        .filter_map(|(_, value)| value.split(';').next()?.split_once('='))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .filter(|(name, _)| !name.is_empty())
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

/// Pins the first certificate a switch shows, and refuses any other after.
#[derive(Debug)]
struct Pin {
    pinned: Arc<Mutex<Option<Vec<u8>>>>,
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
        let mut pinned = self.pinned.lock().unwrap_or_else(|p| p.into_inner());
        match pinned.as_deref() {
            None => *pinned = Some(end_entity.to_vec()),
            Some(pin) if pin == end_entity.as_ref() => {}
            Some(_) => {
                return Err(rustls::Error::General(
                    "its web UI showed another certificate than at the start of the adoption".into(),
                ));
            }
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
        assert_eq!(cookies_of(answer), [("HTTPS_XSSID".to_string(), "0A1B".to_string())]);
        assert_eq!(cookies_of(b"HTTP/1.1 200 OK\r\nset-cookie: a=1\r\n\r\nOK"), [("a".to_string(), "1".to_string())]);
        assert!(cookies_of(b"HTTP/1.1 200 OK\r\n\r\nOK").is_empty());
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
    fn a_form_encodes_every_value() {
        assert_eq!(form(&[("comm_name", "a b&c"), ("comm_access", "0")]), "comm_name=a%20b%26c&comm_access=0");
    }
}
