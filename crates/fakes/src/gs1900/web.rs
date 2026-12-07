//! A GS1900's web UI, as far as an adoption uses it (`research/gs1900-adoption`, section 2): all of
//! it at `/cgi-bin/dispatcher.cgi`, its pages by number (`cmd`), over HTTP and HTTPS, the latter with
//! a self-signed certificate made at its first start ("CN = My Name").
//!
//! - **Login**, two POSTs: `username`, the password obfuscated ([`super::deobfuscate`]) and
//!   `login=true;`, answered with an `authId`; then `authId` with `login_chk=true`, answered `OK` once
//!   the password was right. The session is the client's address: no cookie.
//! - While the admin password is the factory one, every page is the forced change (`cmd=30`), whose
//!   form (`cmd=31`: `usrOldPass`, `usrPass`, `usrConfirmPass`) sets a new one and ends the session.
//! - Every page carries an `XSSID` token, which its form must send back.
//! - The SNMP communities (`cmd=2572`, a row each, with its index), added by `cmd=2575`
//!   (`comm_name`, `comm_access` 0 read-only, 1 read-write), deleted by a GET of `cmd=2576&_del=N`.
//! - IP and management VLAN (`cmd=516`), set by `cmd=517` (`mode` 1 DHCP, `management_vlan`): a
//!   change of VLAN moves it at once, so the request gets no answer.
//! - A GET of `cmd=6` saves; `cmd=5890` with `sysSubmit=Reboot` restarts it; `cmd=4` signs out.
//!
//! Its answers break HTTP/1.1 as the real one's do: its header lines end in a bare line feed.
//!
//! The field names past those the research names are the fake's own, as the driver's are, and wait
//! for a bench run to prove them.

use std::{net::IpAddr, sync::Arc};

use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
};
use wrenway_snmp::{Access, PUBLIC};

use super::{Fault, Gs1900};

impl Gs1900 {
    /// Serves its web UI over plain HTTP on `listener`, for as long as it runs.
    pub async fn serve_http(self, listener: TcpListener) {
        loop {
            let Ok((stream, peer)) = listener.accept().await else { continue };
            let me = self.clone();
            tokio::spawn(async move { me.connection(stream, peer.ip()).await });
        }
    }

    /// Serves its web UI over HTTPS on `listener`, with its own self-signed certificate.
    pub async fn serve_https(self, listener: TcpListener) {
        let acceptor = tokio_rustls::TlsAcceptor::from(self_signed());
        loop {
            let Ok((stream, peer)) = listener.accept().await else { continue };
            let (me, acceptor) = (self.clone(), acceptor.clone());
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    me.connection(stream, peer.ip()).await;
                }
            });
        }
    }

    async fn connection(&self, mut stream: impl AsyncRead + AsyncWrite + Unpin, peer: IpAddr) {
        let Some(request) = read_request(&mut stream).await else { return };
        let answer = self.answer(&request, peer);
        if let Some(body) = answer {
            // Header lines end in a bare line feed, as the real one's do.
            let head = format!(
                "HTTP/1.1 200 OK\nContent-Type: text/html\nContent-Length: {}\nConnection: close\n\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(body.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
        // None: it moved away before it answered.
    }

    /// The page for `request` from `peer`, or `None` when it gives no answer.
    fn answer(&self, request: &Request, peer: IpAddr) -> Option<String> {
        let form = |name: &str| request.field(name);
        // Login, first the password, then the check.
        if request.method == "POST" && form("login").is_some() {
            let right = form("username").as_deref() == Some("admin")
                && form("password").as_deref().and_then(super::deobfuscate)
                    == Some(self.inner().running.password.clone());
            let mut inner = self.inner();
            inner.tokens += 1;
            let id = format!("{:08}", inner.tokens * 7919 % 100_000_000);
            inner.logins.push((id.clone(), peer, right));
            return Some(id);
        }
        if request.method == "POST" && form("login_chk").is_some() {
            let id = form("authId").unwrap_or_default();
            let mut inner = self.inner();
            let right = inner.logins.iter().any(|(i, at, right)| *i == id && *at == peer && *right);
            if !right {
                return Some("FAIL".into());
            }
            inner.sessions.retain(|(at, _)| *at != peer);
            inner.sessions.push((peer, String::new()));
            inner.log.push("web: login".into());
            return Some("OK".into());
        }
        if !self.inner().sessions.iter().any(|(at, _)| *at == peer) {
            return Some(page("Login", "", ""));
        }
        let cmd: u32 = form("cmd").and_then(|c| c.parse().ok()).unwrap_or(1);
        if cmd == 4 {
            self.inner().sessions.retain(|(at, _)| *at != peer);
            return Some(page("Logout", "", ""));
        }
        // A form carries the token of the page it came from.
        let token_ok = || {
            let token = form("XSSID").unwrap_or_default();
            self.inner().sessions.iter().any(|(at, t)| *at == peer && !t.is_empty() && *t == token)
        };
        let factory = self.inner().running.password == super::FACTORY_PASSWORD;
        if factory {
            if request.method == "POST" && cmd == 31 && token_ok() {
                let (old, new, again) = (form("usrOldPass"), form("usrPass"), form("usrConfirmPass"));
                if old.as_deref() == Some(super::FACTORY_PASSWORD)
                    && new.is_some()
                    && new == again
                    && new.as_deref() != Some(super::FACTORY_PASSWORD)
                {
                    if !self.fails(Fault::Password) {
                        self.inner().running.password = new.unwrap_or_default();
                    }
                    let mut inner = self.inner();
                    inner.log.push("web: admin password".into());
                    inner.sessions.retain(|(at, _)| *at != peer);
                    return Some(page("Password changed", "", "Log in again."));
                }
            }
            return Some(self.with_token(peer, 30, "Change password", ""));
        }
        match (request.method.as_str(), cmd) {
            ("GET", 2572) => {
                let rows: String = self
                    .agent
                    .answers()
                    .iter()
                    .enumerate()
                    .map(|(n, (name, access))| {
                        let access = if *access == Access::ReadOnly { "Read-Only" } else { "Read-Write" };
                        format!(
                            "<tr><td><input type=\"checkbox\" name=\"_del\" value=\"{}\"></td><td>{name}</td><td>{access}</td></tr>",
                            n + 1
                        )
                    })
                    .collect();
                Some(self.with_token(peer, 2572, "SNMP Community", &format!("<table>{rows}</table>")))
            }
            ("POST", 2575) if token_ok() => {
                let name = form("comm_name").unwrap_or_default();
                let access =
                    if form("comm_access").as_deref() == Some("1") { Access::ReadWrite } else { Access::ReadOnly };
                if !name.is_empty() && !self.fails(Fault::Community) {
                    let mut communities = self.agent.answers();
                    communities.retain(|(c, _)| *c != name);
                    communities.push((name, access));
                    self.agent.communities(communities.iter().map(|(c, a)| (c.as_str(), *a)));
                }
                self.note("web: add community");
                Some(self.with_token(peer, 2572, "SNMP Community", ""))
            }
            ("GET", 2576) if token_ok() => {
                let at: usize = form("_del").and_then(|n| n.parse().ok()).unwrap_or(0);
                let mut communities = self.agent.answers();
                if (1..=communities.len()).contains(&at) {
                    let gone = communities.remove(at - 1);
                    self.agent.communities(communities.iter().map(|(c, a)| (c.as_str(), *a)));
                    let what = if gone.0 == PUBLIC { "public" } else { "a community" };
                    self.note(format!("web: delete {what}"));
                }
                Some(self.with_token(peer, 2572, "SNMP Community", ""))
            }
            ("GET", 516) => {
                let running = self.inner().running.clone();
                let fields = format!(
                    "<input name=\"mode\" value=\"{}\"><input name=\"ip\" value=\"192.168.1.1\"><input name=\"netmask\" value=\"255.255.255.0\"><input name=\"gateway\" value=\"0.0.0.0\"><input name=\"dns1\" value=\"0.0.0.0\"><input name=\"dns2\" value=\"0.0.0.0\"><input name=\"management_vlan\" value=\"{}\">",
                    u8::from(running.dhcp),
                    running.management_vlan
                );
                Some(self.with_token(peer, 516, "IP Setup", &fields))
            }
            ("POST", 517) if token_ok() => {
                let vlan: u16 = form("management_vlan").and_then(|v| v.parse().ok()).unwrap_or(1);
                let moved = {
                    let mut inner = self.inner();
                    inner.running.dhcp = form("mode").as_deref() == Some("1");
                    let moved = inner.running.management_vlan != vlan;
                    inner.running.management_vlan = vlan;
                    inner.log.push(format!("web: management VLAN {vlan}"));
                    if moved {
                        // Signed in at its old address, which it no longer has.
                        inner.sessions.clear();
                    }
                    moved
                };
                if !moved {
                    return Some(self.with_token(peer, 516, "IP Setup", ""));
                }
                if !self.fails(Fault::Management) {
                    self.tell_management(vlan);
                }
                None
            }
            ("GET", 6) => {
                if self.fails(Fault::Save) {
                    self.note("web: save refused");
                    return Some(page("Error", "", "Save failed."));
                }
                self.save("web");
                Some(page("Save", "", "Saved."))
            }
            ("GET", 5889) => Some(self.with_token(peer, 5889, "Reboot", "")),
            ("POST", 5890) if token_ok() && form("sysSubmit").as_deref() == Some("Reboot") => {
                self.note("web: restart");
                let me = self.clone();
                tokio::spawn(async move { me.power_cycle() });
                Some(page("Reboot", "", "Rebooting now..."))
            }
            _ => Some(self.with_token(peer, cmd, "Page", "")),
        }
    }

    /// Page `cmd` with a fresh token, which its form must send back.
    fn with_token(&self, peer: IpAddr, cmd: u32, title: &str, content: &str) -> String {
        let token = {
            let mut inner = self.inner();
            inner.tokens += 1;
            let token = format!("{:016x}", inner.tokens.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            if let Some(session) = inner.sessions.iter_mut().find(|(at, _)| *at == peer) {
                session.1 = token.clone();
            }
            token
        };
        let hidden = format!(
            "<input type=\"hidden\" name=\"cmd\" value=\"{cmd}\"><input type=\"hidden\" name=\"XSSID\" value=\"{token}\">"
        );
        page(title, &hidden, content)
    }
}

fn page(title: &str, hidden: &str, content: &str) -> String {
    format!("<html><head><title>{title}</title></head><body><form>{hidden}{content}</form></body></html>")
}

/// A request as the web UI reads it: its method and its fields, from the query and a form body.
struct Request {
    method: String,
    fields: Vec<(String, String)>,
}

impl Request {
    fn field(&self, name: &str) -> Option<String> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    }
}

async fn read_request(stream: &mut (impl AsyncRead + Unpin)) -> Option<Request> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut buffer).await.ok()?;
        if n == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..n]);
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if bytes.len() > 65_536 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
    let length: usize = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse().ok())
        .unwrap_or(0);
    while bytes.len() < head_end + length {
        let n = stream.read(&mut buffer).await.ok()?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..n]);
    }
    let body = String::from_utf8_lossy(&bytes[head_end..]).into_owned();
    let query = target.split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default();
    let fields = [query.as_str(), body.as_str()].iter().flat_map(|part| form_fields(part)).collect();
    Some(Request { method, fields })
}

/// The fields of a form, `a=1&b=2`, decoded.
fn form_fields(text: &str) -> Vec<(String, String)> {
    text.split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decoded(name), decoded(value))
        })
        .collect()
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match u8::from_str_radix(&text[i + 1..i + 3], 16) {
                Ok(b) => {
                    out.push(b);
                    i += 2;
                }
                Err(_) => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Its certificate, self-signed at its first start, as the bench unit's: "CN = My Name".
fn self_signed() -> Arc<rustls::ServerConfig> {
    let key = rcgen::KeyPair::generate().expect("a key");
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).expect("parameters");
    params.distinguished_name.push(rcgen::DnType::CommonName, "My Name");
    let certificate = params.self_signed(&key).expect("a certificate");
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("TLS versions")
        .with_no_client_auth()
        .with_single_cert(
            vec![certificate.der().clone()],
            rustls::pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into()),
        )
        .expect("a TLS configuration");
    Arc::new(config)
}
