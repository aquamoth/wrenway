//! A GS1900's web UI, as far as an adoption uses it (`research/gs1900-adoption`, section 2): all of
//! it at `/cgi-bin/dispatcher.cgi`, its pages by number (`cmd`), over HTTP and HTTPS, the latter with
//! a self-signed certificate made at its first start ("CN = My Name").
//!
//! **Its pages are the real ones** of firmware V2.90(AAZI.3), as captured from a GS1900-10HP
//! (`crates/drivers/gs1900/pages/`), each with its own token and what it holds now in
//! place: the forced password change, its answer, the communities, their add page, the IP page, the
//! PoE port page, its edit page and their answer, the firmware's upload page, its images and their
//! answers (#416), and the restart's page and answer. Each form's answer takes the fields its form
//! has, as the driver fills them (#210).
//!
//! - **Login**, two POSTs: `username`, the password obfuscated ([`super::deobfuscate`]) and
//!   `login=true;`, answered with an `authId`; then `authId` with `login_chk=true`, answered `OK` once
//!   the password was right, with the session's cookie (`HTTP_XSSID` or `HTTPS_XSSID`), which every
//!   later request must send back.
//! - While the admin password is the factory one, every page is the forced change (`cmd=30`), whose
//!   form (`cmd=31`: `usrOldPass`, `usrPass`, `usrPass2` and `usrPassEncode`, each obfuscated as at
//!   the login) sets a new one and ends the session.
//! - Every page carries an `XSSID` token, which its form must send back.
//! - The SNMP communities (`cmd=2572`, a row each, its name in its first cell, its index in its
//!   delete link), its Add form posting `cmd=2573`, the add page, whose form posts `cmd=2575`
//!   (`comm_name`, `comm_access` 0 read-only, 1 read-write); deleted by a GET of
//!   `cmd=2576&_del=N`.
//! - IP and management VLAN (`cmd=516`), set by `cmd=517` with every field of its form (`mode` 1
//!   DHCP, `management_vlan`, `sysSubmit`): a change of VLAN moves it at once, so the request gets no
//!   answer.
//! - Each port's PoE (`cmd=773`, a row and a checkbox `port` each), its form posting `cmd=774` with
//!   the ports ticked, the edit page, whose form posts `cmd=775` (`portlist`, `state` 1 on, 0 off,
//!   and the rest of its fields), answered with a script back to `cmd=773`.
//! - Its firmware (#416): two images, the one it doesn't run written by the upload page's form
//!   (`cmd=5903`, to `httpupload.cgi`), what became of it at `cmd=5911`; the one it starts next time
//!   picked at `cmd=5905`, by its form (`cmd=5906`).
//! - A GET of `cmd=6` saves; `cmd=5889`, posted by `cmd=5888`'s form with `sysSubmit=Reboot` or a
//!   GET alone, restarts it; `cmd=4` signs out.
//!
//! Its answers break HTTP/1.1 as the real one's do: its header lines end in a bare line feed.

use std::{net::IpAddr, sync::Arc};

use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
};
use wrenway_snmp::{Access, PUBLIC};

use super::{Fault, Gs1900};
use crate::request::{Request, read_request};

impl Gs1900 {
    /// Serves its web UI over plain HTTP on `listener`, for as long as it runs.
    pub async fn serve_http(self, listener: TcpListener) {
        loop {
            let Ok((stream, peer)) = listener.accept().await else { continue };
            let me = self.clone();
            tokio::spawn(async move { me.connection(stream, peer.ip(), "HTTP_XSSID").await });
        }
    }

    /// Serves its web UI over HTTPS on `listener`, with its own self-signed certificate.
    pub async fn serve_https(self, listener: TcpListener) {
        let acceptor = tokio_rustls::TlsAcceptor::from(self_signed("My Name"));
        loop {
            let Ok((stream, peer)) = listener.accept().await else { continue };
            let (me, acceptor) = (self.clone(), acceptor.clone());
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    me.connection(stream, peer.ip(), "HTTPS_XSSID").await;
                }
            });
        }
    }

    /// Answers one request on `stream`, its session's cookie named `cookie`.
    async fn connection(&self, mut stream: impl AsyncRead + AsyncWrite + Unpin, peer: IpAddr, cookie: &str) {
        let Some(request) = read_request(&mut stream).await else { return };
        let session = request.cookie(cookie).filter(|id| self.inner().sessions.iter().any(|(s, _)| s == id));
        let answer = self.answer(&request, peer, session);
        if let Some(Answer { body, session }) = answer {
            let set = session.map(|id| format!("Set-Cookie: {cookie}={id}; HttpOnly; SameSite=Strict \n"));
            // Header lines end in a bare line feed, as the real one's do.
            let head = format!(
                "HTTP/1.1 200 OK\nContent-Type: text/html\nContent-Length: {}\n{}Connection: close\n\n",
                body.len(),
                set.unwrap_or_default()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(body.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
        // None: it moved away before it answered.
    }

    /// The answer to `request` from `peer`, in `session` when it sent the cookie of one, or `None`
    /// when it gives no answer.
    fn answer(&self, request: &Request, peer: IpAddr, session: Option<String>) -> Option<Answer> {
        self.page_for(request, peer, session).map(|page| match page {
            Page::Body(body) => Answer { body, session: None },
            Page::SignedIn(session) => Answer { body: "OK".into(), session: Some(session) },
        })
    }

    fn page_for(&self, request: &Request, peer: IpAddr, session: Option<String>) -> Option<Page> {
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
            return Some(Page::Body(id));
        }
        if request.method == "POST" && form("login_chk").is_some() {
            let id = form("authId").unwrap_or_default();
            let mut inner = self.inner();
            let right = inner.logins.iter().any(|(i, at, right)| *i == id && *at == peer && *right);
            if !right {
                return Some(Page::Body("FAIL".into()));
            }
            inner.tokens += 1;
            let session =
                format!("{:032X}", u128::from(inner.tokens).wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c834));
            inner.sessions.push((session.clone(), String::new()));
            inner.log.push("web: login".into());
            return Some(Page::SignedIn(session));
        }
        // Signed in only with the cookie of a session.
        let Some(session) = session else { return Some(Page::Body(page("Login", "", ""))) };
        let cmd: u32 = form("cmd").and_then(|c| c.parse().ok()).unwrap_or(1);
        let end = || self.inner().sessions.retain(|(s, _)| *s != session);
        if cmd == 4 {
            end();
            return Some(Page::Body(page("Logout", "", "")));
        }
        // A form carries the token of the page it came from.
        let token_ok = || {
            let token = form("XSSID").unwrap_or_default();
            self.inner().sessions.iter().any(|(s, t)| *s == session && !t.is_empty() && *t == token)
        };
        if request.target == "/cgi-bin/httpupload.cgi" {
            return Some(Page::Body(self.takes_image(request, &session)));
        }
        let factory = self.inner().running.password == super::FACTORY_PASSWORD;
        if factory {
            if request.method == "POST" && cmd == 31 && token_ok() {
                let plain = |name: &str| form(name).as_deref().and_then(super::deobfuscate);
                let (old, new) = (plain("usrOldPass"), plain("usrPass"));
                if form("usrName").as_deref() == Some("admin")
                    && old.as_deref() == Some(super::FACTORY_PASSWORD)
                    && new.is_some()
                    && new == plain("usrPass2")
                    && new == plain("usrPassEncode")
                    && new.as_deref() != Some(super::FACTORY_PASSWORD)
                {
                    if !self.fails(Fault::Password) {
                        self.inner().running.password = new.unwrap_or_default();
                    }
                    self.note("web: admin password");
                    end();
                    return Some(Page::Body(real::PASSWORD_CHANGED.into()));
                }
            }
            let changed = real::CHANGE_PASSWORD.replace("(321-len)", "(400-len)");
            let page = if self.fails(Fault::OtherEncoding) { &changed } else { real::CHANGE_PASSWORD };
            return Some(Page::Body(real::page(page, &self.token(&session))));
        }
        self.signed_in(request, cmd, &session, token_ok).map(Page::Body)
    }

    /// The page for `request`, `cmd`, signed in as `session`, the admin password no longer the
    /// factory one.
    fn signed_in(&self, request: &Request, cmd: u32, session: &str, token_ok: impl Fn() -> bool) -> Option<String> {
        let form = |name: &str| request.field(name);
        match (request.method.as_str(), cmd) {
            ("GET", 2572) => {
                let communities = self.agent.answers();
                let page = real::communities(&communities, &self.token(session));
                Some(page)
            }
            // Its Add form's post: the add page.
            ("POST", 2573) if token_ok() && form("sysSubmit").is_some() => {
                Some(real::page(real::ADD_COMMUNITY, &self.token(session)))
            }
            ("POST", 2575) if token_ok() => {
                let name = form("comm_name").unwrap_or_default();
                let access = match form("comm_access").as_deref() {
                    Some("0") => Access::ReadOnly,
                    Some("1") => Access::ReadWrite,
                    _ => return Some(page("Error", "", "Invalid access right.")),
                };
                if !name.is_empty() && !self.fails(Fault::Community) {
                    let mut communities = self.agent.answers();
                    communities.retain(|(c, _)| *c != name);
                    communities.push((name, access));
                    self.agent.communities(communities.iter().map(|(c, a)| (c.as_str(), *a)));
                }
                self.note("web: add community");
                Some(real::communities(&self.agent.answers(), &self.token(session)))
            }
            ("GET", 2576) if token_ok() => {
                let at: usize = form("_del").and_then(|n| n.parse().ok()).unwrap_or(usize::MAX);
                let mut communities = self.agent.answers();
                if at < communities.len() {
                    let gone = communities.remove(at);
                    self.agent.communities(communities.iter().map(|(c, a)| (c.as_str(), *a)));
                    let what = if gone.0 == PUBLIC { "public" } else { "a community" };
                    self.note(format!("web: delete {what}"));
                }
                Some(real::communities(&self.agent.answers(), &self.token(session)))
            }
            ("GET", 516) => {
                let running = self.inner().running.clone();
                let page = real::ip(running.dhcp, running.management_vlan, &self.token(session));
                match self.fails(Fault::OtherIpPage) {
                    true => Some(page.replace("management_vlan", "mgmt_vlan")),
                    false => Some(page),
                }
            }
            // Every field of its form, as a browser sends it.
            ("POST", 517)
                if token_ok()
                    && ["mode", "ip", "netmask", "gateway", "dns1", "dns2", "management_vlan"]
                        .iter()
                        .all(|name| form(name).is_some())
                    && form("sysSubmit").as_deref() == Some("Apply") =>
            {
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
                    let running = self.inner().running.clone();
                    return Some(real::ip(running.dhcp, running.management_vlan, &self.token(session)));
                }
                if !self.fails(Fault::Management) {
                    self.tell_management(vlan);
                }
                None
            }
            ("GET", 773) => {
                let ports: Vec<(u32, bool)> = self.poe_ports().into_iter().map(|p| (p, self.poe_on(p))).collect();
                Some(real::poe_ports(&ports, &self.token(session)))
            }
            // Its Edit's script submits the list's form, the ports ticked: one may be edited here.
            ("POST", 774) if token_ok() => match request.all("port").as_slice() {
                [port] => {
                    let port: u32 = port.parse().ok()?;
                    Some(real::poe_port(port, self.poe_on(port), &self.token(session)))
                }
                _ => Some(page("Error", "", "Select one port.")),
            },
            // Every field its form sends, as a browser sends them.
            ("POST", 775)
                if token_ok()
                    && [
                        "portlist",
                        "state",
                        "portPriority",
                        "portPowerMode",
                        "portRangeDetection",
                        "portLimitMode",
                    ]
                    .iter()
                    .all(|name| form(name).is_some())
                    && form("sysSubmit").as_deref() == Some("Apply") =>
            {
                let on = match form("state").as_deref() {
                    Some("1") => true,
                    Some("0") => false,
                    _ => return Some(page("Error", "", "Invalid state.")),
                };
                if let Some(port) = form("portlist").and_then(|p| p.parse().ok()) {
                    self.turn_poe(port, on);
                }
                Some(real::POE_APPLIED.into())
            }
            ("GET", 6) => {
                if self.fails(Fault::Save) {
                    self.note("web: save refused");
                    return Some(page("Error", "", "Save failed."));
                }
                self.save("web");
                Some(page("Save", "", "Saved."))
            }
            ("GET", 5903) => {
                let runs = self.inner().runs;
                Some(real::firmware(runs, &self.token(session)))
            }
            // Nothing while it writes the image.
            ("GET", 5911) => {
                let mut inner = self.inner();
                let said = inner.writing.take().unwrap_or("");
                Some(format!("\n{said}\n"))
            }
            ("GET", 5905) => {
                let (images, next) = {
                    let inner = self.inner();
                    (inner.images.clone(), inner.next)
                };
                Some(real::images(&images, next, &self.token(session)))
            }
            ("POST", 5906) if token_ok() && form("sysSubmit").as_deref() == Some("Apply") => {
                match form("partition").as_deref() {
                    Some("0") => self.inner().next = 0,
                    Some("1") => self.inner().next = 1,
                    _ => return Some(page("Error", "", "Select one image.")),
                }
                self.note("web: next image");
                Some(real::IMAGE_CHOSEN.into())
            }
            ("GET", 5888) => Some(real::page(real::RESTART, &self.token(session))),
            // Its form's post, or a GET of it alone, as the real one takes.
            (_, 5889) => {
                self.note("web: restart");
                let me = self.clone();
                tokio::spawn(async move { me.power_cycle() });
                Some(real::RESTARTING.into())
            }
            _ => {
                let token = self.token(session);
                Some(page("Page", &format!("<input type=\"hidden\" name=\"XSSID\" value=\"{token}\">"), ""))
            }
        }
    }

    /// The upload page's form (`cmd=5904`), with an image in `http_file`: written over the partition it
    /// names, unless it isn't one for a Zyxel.
    fn takes_image(&self, request: &Request, session: &str) -> String {
        let text = |name: &str| request.part(name).map(|part| String::from_utf8_lossy(&part).into_owned());
        let token = text("XSSID").unwrap_or_default();
        let signed_in = self.inner().sessions.iter().any(|(s, t)| s == session && !t.is_empty() && *t == token);
        let whole = text("cmd").as_deref() == Some("5904")
            && text("upmethod").as_deref() == Some("1")
            && text("sysSubmit").as_deref() == Some("Apply");
        let partition: Option<usize> = text("partition").and_then(|p| p.parse().ok()).filter(|p| *p < 2);
        let (true, true, Some(partition), Some(file)) = (signed_in, whole, partition, request.part("http_file")) else {
            return page("Error", "", "Invalid form.");
        };
        let refuses = self.fails(Fault::RefusesImage);
        let image = crate::makers::read_image(&file, "zyxel").filter(|_| !refuses);
        let mut inner = self.inner();
        inner.log.push(format!("web: image {partition}"));
        inner.writing = Some(match image {
            Some(image) => {
                inner.images[partition] = format!("{} | 11/11/2026", image.version);
                "FlashWriteDone"
            }
            None => "FlashWriteFailed",
        });
        real::UPLOADING.into()
    }

    /// A fresh token for `session`'s next page, which its form must send back.
    fn token(&self, session: &str) -> String {
        let mut inner = self.inner();
        inner.tokens += 1;
        let token =
            format!("{:032X}", u128::from(inner.tokens).wrapping_mul(0x9e37_79b9_7f4a_7c15_0123_4567_89ab_cdef));
        if let Some(signed_in) = inner.sessions.iter_mut().find(|(s, _)| s == session) {
            signed_in.1 = token.clone();
        }
        token
    }
}

/// Its real pages (`crates/drivers/gs1900/pages/`).
mod real {
    use wrenway_snmp::Access;

    macro_rules! captured {
        ($file:literal) => {
            include_str!(concat!("../../../drivers/gs1900/pages/v2.90-aazi.3/", $file))
        };
    }

    /// The token every captured page has in place of its own.
    const TOKEN: &str = "0123456789ABCDEF0123456789ABCDEF";

    pub const CHANGE_PASSWORD: &str = captured!("30-change-password.html");
    pub const PASSWORD_CHANGED: &str = captured!("31-password-changed.html");
    const COMMUNITIES: &str = captured!("2572-communities.html");
    pub const ADD_COMMUNITY: &str = captured!("2573-community-add.html");
    const IP: &str = captured!("516-ip.html");
    pub const RESTARTING: &str = captured!("5889-rebooting.html");
    const POE_PORTS: &str = captured!("773-poe-ports.html");
    const POE_PORT: &str = captured!("774-poe-port-edit.html");
    pub const POE_APPLIED: &str = captured!("775-poe-port-applied.html");

    pub const RESTART: &str = captured!("5888-reboot.html");
    pub const UPLOADING: &str = captured!("5904-uploading.html");
    pub const IMAGE_CHOSEN: &str = captured!("5906-image-chosen.html");
    const FIRMWARE: &str = captured!("5903-firmware.html");
    const IMAGES: &str = captured!("5905-images.html");

    /// The upload page while partition `runs` is the one it runs: the other is called Backup, and
    /// checked.
    pub fn firmware(runs: usize, token: &str) -> String {
        let other = 1 - runs;
        let page_now = FIRMWARE
            .replace(
                "id=\"partition_1\" value=\"1\" ><label for=\"partition_1\"",
                &format!("id=\"partition_{runs}\" value=\"{runs}\" ><label for=\"partition_{runs}\""),
            )
            .replace(
                "id=\"partition_0\" value=\"0\" checked><label for=\"partition_0\"",
                &format!("id=\"partition_{other}\" value=\"{other}\" checked><label for=\"partition_{other}\""),
            );
        page(&page_now, token)
    }

    /// The images page, with `images` by partition, `next` the one it starts next time.
    pub fn images(images: &[String; 2], next: usize, token: &str) -> String {
        let mut page_now = IMAGES.replace("value=\"1\" checked>", "value=\"1\" >");
        page_now = page_now.replace(&format!("value=\"{next}\" >"), &format!("value=\"{next}\" checked>"));
        page_now =
            page_now.replace("V2.80(AAZI.1) | 08/08/2024", "IMAGE 0").replace("V2.90(AAZI.3) | 10/05/2026", "IMAGE 1");
        page(&page_now.replace("IMAGE 0", &images[0]).replace("IMAGE 1", &images[1]), token)
    }

    /// `page` with `token` in place of the captured one.
    pub fn page(page: &str, token: &str) -> String {
        page.replace(TOKEN, token)
    }

    /// The communities page with a row for each of `communities`, as the real one writes them.
    pub fn communities(communities: &[(String, Access)], token: &str) -> String {
        let start = COMMUNITIES.find("<tr>\n<td background=\"/image/bg_5.gif\"").expect("its row");
        let end = start + COMMUNITIES[start..].find("<tr><td background=\"/image/hline.gif\"").expect("its end");
        let row = &COMMUNITIES[start..end];
        let rows: String = communities
            .iter()
            .enumerate()
            .map(|(n, (name, access))| {
                let access = if *access == Access::ReadOnly { "Read-Only" } else { "Read-Write" };
                row.replace("\npublic\n", &format!("\n{name}\n"))
                    .replace("\nRead-Write\n", &format!("\n{access}\n"))
                    .replace("_edit=0", &format!("_edit={n}"))
                    .replace("_del=0", &format!("_del={n}"))
            })
            .collect();
        page(&format!("{}{rows}{}", &COMMUNITIES[..start], &COMMUNITIES[end..]), token)
    }

    /// The IP page, by DHCP or not, its management on `vlan`.
    pub fn ip(dhcp: bool, vlan: u16, token: &str) -> String {
        let (on, off) = (" value=\"1\" checked onclick", " value=\"1\" onclick");
        assert!(IP.contains(on), "the captured page is by DHCP");
        let mode = match dhcp {
            true => IP.to_string(),
            false => IP.replace(on, off).replace(" value=\"0\" onclick", " value=\"0\" checked onclick"),
        };
        let held = "name=\"management_vlan\" id=\"management_vlan\" value=\"1\"";
        page(&mode.replace(held, &format!("name=\"management_vlan\" id=\"management_vlan\" value=\"{vlan}\"")), token)
    }

    /// The PoE port page, each of `ports` turned on or off, as the real one lists them; what each
    /// powers and draws as the captured page has it.
    pub fn poe_ports(ports: &[(u32, bool)], token: &str) -> String {
        let mut page_now = POE_PORTS.to_string();
        for (port, on) in ports {
            let row = format!("<input type=\"checkbox\" name=\"port\" value=\"{port}\">");
            let Some(at) = page_now.find(&row) else { continue };
            let Some(state) = page_now[at..].find("\nEnable\n").map(|n| at + n) else { continue };
            let now = if *on { "\nEnable\n" } else { "\nDisable\n" };
            page_now.replace_range(state..state + "\nEnable\n".len(), now);
        }
        page(&page_now, token)
    }

    /// The PoE edit page of `port`, turned on or off.
    pub fn poe_port(port: u32, on: bool, token: &str) -> String {
        let (enable, disable) =
            ("name=\"state\" id=\"state_1\" value=\"1\" checked>", "name=\"state\" id=\"state_0\" value=\"0\" >");
        assert!(POE_PORT.contains(enable) && POE_PORT.contains(disable), "the captured page is turned on");
        let edit = match on {
            true => POE_PORT.to_string(),
            false => POE_PORT
                .replace(enable, "name=\"state\" id=\"state_1\" value=\"1\" >")
                .replace(disable, "name=\"state\" id=\"state_0\" value=\"0\" checked>"),
        };
        page(&edit.replace("name=\"portlist\" value=\"3\"", &format!("name=\"portlist\" value=\"{port}\"")), token)
    }
}

fn page(title: &str, hidden: &str, content: &str) -> String {
    format!("<html><head><title>{title}</title></head><body><form>{hidden}{content}</form></body></html>")
}

/// What it answers a request: a body, and the cookie of the session a login just began.
struct Answer {
    body: String,
    session: Option<String>,
}

/// A page, or a login's check passed, which begins a session.
enum Page {
    Body(String),
    SignedIn(String),
}

/// A certificate self-signed at its first start, for `common_name`: the GS1900 bench unit's is "My
/// Name", OpenWrt's "OpenWrt".
pub(crate) fn self_signed(common_name: &str) -> Arc<rustls::ServerConfig> {
    self_signed_with_der(common_name).0
}

/// [`self_signed`], with the certificate it shows, as DER.
pub(crate) fn self_signed_with_der(common_name: &str) -> (Arc<rustls::ServerConfig>, Vec<u8>) {
    let key = rcgen::KeyPair::generate().expect("a key");
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).expect("parameters");
    params.distinguished_name.push(rcgen::DnType::CommonName, common_name);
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
    (Arc::new(config), certificate.der().to_vec())
}
