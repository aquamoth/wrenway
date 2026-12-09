//! The GS1900 family's adoption driver (`research/gs1900-adoption`): its VLANs and ports over SNMP
//! with `public` (Q-BRIDGE-MIB, with the family's quirks: a write shows 0.5 to 4 seconds later, one
//! table row per request, a port list always whole, its 128 octets); its admin password, SNMP
//! communities and management VLAN through its web UI ([`web`]), which SNMP can't set; saved by its
//! web UI once the router reaches it on the Infrastructure VLAN; restarted, to undo, over SNMP while
//! `public` may still write, through its web UI after.

pub mod web;

use std::{collections::BTreeMap, future::Future, net::Ipv4Addr, net::SocketAddr};

use wrenway_snmp::{Answer, Client, Oid, PUBLIC, Value, mib};

use super::{Driver, Factory, FactorySigns, Failure, Session, Survey, Timing, WebPorts, http::Web};
use crate::resources::PortRole;

/// Its system group as it comes from the factory.
pub const FACTORY: Factory = Factory { name: "GS1900", location: "Location", contact: "Contact" };
/// Its admin password as it comes from the factory, the vendor's published default. Tried only once
/// the owner pressed Adopt.
const FACTORY_PASSWORD: &str = "1234";
/// The octets of a port list: ports 1 to 10 (or 24, 48), and its link aggregation groups as ports
/// 1000 to 1007.
const OCTETS: usize = 128;
/// The VLAN every port is on untagged as it comes: the LAN.
const LAN: u16 = 1;
/// At most this many rows of a table are read.
const MOST: usize = 4096;

/// The GS1900 driver, reached on these ports, waiting this long.
pub struct Gs1900 {
    pub snmp_port: u16,
    pub web: WebPorts,
    pub timing: Timing,
}

#[async_trait::async_trait]
impl Driver for Gs1900 {
    async fn survey(&self, at: Ipv4Addr) -> Option<Survey> {
        let client = Client::connect(SocketAddr::from((at, self.snmp_port)), PUBLIC, self.timing.answer).await.ok()?;
        let asked =
            [mib::SYS_NAME, mib::SYS_LOCATION, mib::SYS_CONTACT, mib::ZYXEL_SYS_SW_VERSION_STRING].map(Oid::new);
        let answers = client.get(&asked).await.ok()?;
        let text = |n: usize| match answers.get(n) {
            Some(Answer::Value(_, Value::Bytes(b))) => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        };
        let mut signs = FactorySigns { name: text(0), location: text(1), contact: text(2), ..FactorySigns::default() };
        let firmware = text(3);
        signs.communities = client
            .walk(&Oid::new(mib::SNMP_COMMUNITY_NAME), MOST)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, v)| match v {
                Value::Bytes(b) => Some(String::from_utf8_lossy(&b).into_owned()),
                _ => None,
            })
            .collect();
        signs.vlans = client
            .walk(&Oid::new(mib::DOT1Q_VLAN_STATIC_ROW_STATUS), MOST)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(oid, _)| oid.0.last().and_then(|v| u16::try_from(*v).ok()))
            .collect();
        signs.pvids = client
            .walk(&Oid::new(mib::DOT1Q_PVID), MOST)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, v)| number(&v).and_then(|n| u16::try_from(n).ok()))
            .collect();
        // The last sign, and the only write: its location written as it is, which changes nothing.
        // Only for one that shows every other sign.
        let others_fresh = FactorySigns { public_writes: Some(true), ..signs.clone() }.fresh(&FACTORY).is_ok();
        if others_fresh && let Some(location) = &signs.location {
            signs.public_writes = match client.set(&[(Oid::new(mib::SYS_LOCATION), Value::text(location))]).await {
                Ok(_) => Some(true),
                Err(wrenway_snmp::Error::Status(_)) => Some(false),
                Err(_) => None,
            };
        }
        Some(Survey { firmware, fresh: signs.fresh(&FACTORY) })
    }

    async fn session(&self, at: Ipv4Addr) -> Box<dyn Session> {
        Box::new(Gs1900Session {
            at,
            snmp_port: self.snmp_port,
            timing: self.timing,
            ui: web::Ui { web: Web::new(self.web, self.timing.answer) },
            password: None,
            public_gone: false,
        })
    }
}

/// One adoption of a GS1900.
struct Gs1900Session {
    /// Where it was when the adoption started: its address on the LAN.
    at: Ipv4Addr,
    snmp_port: u16,
    timing: Timing,
    ui: web::Ui,
    /// Its new admin password, once it was set.
    password: Option<String>,
    /// Whether `public` was removed: from then on SNMP can't write, and a restart is by its web UI.
    public_gone: bool,
}

impl Gs1900Session {
    async fn snmp(&self, at: Ipv4Addr, community: &str) -> Result<Client, Failure> {
        Client::connect(SocketAddr::from((at, self.snmp_port)), community, self.timing.answer)
            .await
            .map_err(|e| Failure::new(format!("its SNMP agent can't be reached: {e}")))
    }

    /// Whether `check` holds within the time a write takes to show, asked again and again.
    async fn read_back<F: Future<Output = bool>>(&self, mut check: impl FnMut() -> F) -> bool {
        let deadline = tokio::time::Instant::now() + self.timing.read_back;
        loop {
            if check().await {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(self.timing.poll).await;
        }
    }

    /// Signs in to its web UI at `at` with its admin password: the new one once it is set.
    async fn login(&mut self, at: Ipv4Addr) -> Result<(), Failure> {
        let password = self.password.clone().unwrap_or_else(|| FACTORY_PASSWORD.into());
        match self.ui.login(at, &password, self.timing.read_back).await? {
            true => Ok(()),
            false => Err(Failure::new("its web UI refused its admin password")),
        }
    }
}

#[async_trait::async_trait]
impl Session for Gs1900Session {
    async fn vlans(&mut self, vlans: &[(u16, String)]) -> Result<(), Failure> {
        let client = self.snmp(self.at, PUBLIC).await?;
        for (vlan, name) in vlans {
            let row = u32::from(*vlan);
            let (status, name_at) = (
                Oid::new(mib::DOT1Q_VLAN_STATIC_ROW_STATUS).child(&[row]),
                Oid::new(mib::DOT1Q_VLAN_STATIC_NAME).child(&[row]),
            );
            let exists = matches!(client.get(std::slice::from_ref(&status)).await.as_deref(), Ok([Answer::Value(..)]));
            // One row per request: made and named together.
            let mut write = vec![(name_at.clone(), Value::text(name))];
            if !exists {
                write.insert(0, (status.clone(), Value::Integer(mib::CREATE_AND_GO)));
            }
            client
                .set(&write)
                .await
                .map_err(|e| Failure::new(format!("it refused VLAN {vlan} ({})", status_words(&e))))?;
            let made = self
                .read_back(|| async {
                    matches!(
                        client.get(&[status.clone(), name_at.clone()]).await.as_deref(),
                        Ok([Answer::Value(_, Value::Integer(mib::ROW_ACTIVE)), Answer::Value(_, Value::Bytes(n))]) if n == name.as_bytes()
                    )
                })
                .await;
            if !made {
                return Err(Failure::new(format!(
                    "VLAN {vlan} didn't show within {} seconds",
                    self.timing.read_back.as_secs()
                )));
            }
            tracing::info!("adoption: VLAN {vlan} made on the switch at {}", self.at);
        }
        Ok(())
    }

    async fn ports(&mut self, roles: &BTreeMap<u32, PortRole>, vlans: &[u16]) -> Result<(), Failure> {
        let client = self.snmp(self.at, PUBLIC).await?;
        // The LAN last: every other VLAN's ports first, then the LAN's, which a trunk keeps.
        for vlan in vlans.iter().copied().filter(|v| *v != LAN).chain([LAN]) {
            let row = u32::from(vlan);
            let columns = [mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS]
                .map(|c| Oid::new(c).child(&[row]));
            let read = |answers: &[Answer]| -> Option<(Vec<u8>, Vec<u8>)> {
                match answers {
                    [Answer::Value(_, Value::Bytes(e)), Answer::Value(_, Value::Bytes(u))] => {
                        Some((padded(e), padded(u)))
                    }
                    _ => None,
                }
            };
            let now = client.get(&columns).await.ok().as_deref().and_then(read);
            let Some((egress, untagged)) = now else {
                return Err(Failure::new(format!("VLAN {vlan}'s ports couldn't be read")));
            };
            let (egress_wanted, untagged_wanted) = memberships(&egress, &untagged, roles, vlan);
            if (&egress_wanted, &untagged_wanted) == (&egress, &untagged) {
                continue;
            }
            // Egress and untagged together, or a port added to egress turns untagged too; each whole.
            client
                .set(&[
                    (columns[0].clone(), Value::Bytes(egress_wanted.clone())),
                    (columns[1].clone(), Value::Bytes(untagged_wanted.clone())),
                ])
                .await
                .map_err(|e| Failure::new(format!("it refused VLAN {vlan}'s ports ({})", status_words(&e))))?;
            let set = self
                .read_back(|| async {
                    client.get(&columns).await.ok().as_deref().and_then(read)
                        == Some((egress_wanted.clone(), untagged_wanted.clone()))
                })
                .await;
            if !set {
                return Err(Failure::new(format!(
                    "VLAN {vlan}'s ports didn't show within {} seconds",
                    self.timing.read_back.as_secs()
                )));
            }
            tracing::info!("adoption: VLAN {vlan}'s ports set on the switch at {}", self.at);
        }
        for (port, role) in roles {
            // A port's PVID: the LAN, on every port that carries it untagged.
            let pvid = Oid::new(mib::DOT1Q_PVID).child(&[*port]);
            if *role != PortRole::Disabled {
                let held = client.get(std::slice::from_ref(&pvid)).await.ok();
                let lan = |answers: Option<&[Answer]>| matches!(answers, Some([Answer::Value(_, v)]) if number(v) == Some(i64::from(LAN)));
                if !lan(held.as_deref()) {
                    client
                        .set(&[(pvid.clone(), Value::Gauge(u32::from(LAN)))])
                        .await
                        .map_err(|e| Failure::new(format!("it refused port {port}'s PVID ({})", status_words(&e))))?;
                    if !self
                        .read_back(|| async { lan(client.get(std::slice::from_ref(&pvid)).await.ok().as_deref()) })
                        .await
                    {
                        return Err(Failure::new(format!("port {port}'s PVID didn't show")));
                    }
                }
            }
            if *role == PortRole::Disabled {
                // Its port number is its interface index, as on every GS1900.
                let admin = Oid::new(mib::IF_ADMIN_STATUS).child(&[*port]);
                client
                    .set(&[(admin.clone(), Value::Integer(mib::DOWN))])
                    .await
                    .map_err(|e| Failure::new(format!("it refused to turn port {port} off ({})", status_words(&e))))?;
                let off = self
                    .read_back(|| async {
                        matches!(
                            client.get(std::slice::from_ref(&admin)).await.as_deref(),
                            Ok([Answer::Value(_, Value::Integer(mib::DOWN))])
                        )
                    })
                    .await;
                if !off {
                    return Err(Failure::new(format!("port {port} didn't turn off")));
                }
            }
        }
        Ok(())
    }

    async fn admin_password(&mut self, password: &str) -> Result<(), Failure> {
        let at = self.at;
        if !self.ui.login(at, FACTORY_PASSWORD, self.timing.read_back).await? {
            return Err(Failure::new(
                "its web UI refused the factory admin password: it isn't at its factory settings",
            ));
        }
        if self.ui.web.over_https() == Some(false) {
            tracing::warn!("adoption: the switch at {at} serves no HTTPS: its new admin password goes over plain HTTP");
        }
        // Every page is the forced change while the password is the factory one.
        let (_, token) = self.ui.page(at, 30).await?;
        // Each obfuscated on its own, as its page's script does.
        let hidden = |text: &str| web::obfuscated(text, crate::random::below);
        let (old, new, again, encoded) =
            (hidden(FACTORY_PASSWORD), hidden(password), hidden(password), hidden(password));
        self.ui
            .post(
                at,
                31,
                &token,
                &[
                    ("usrName", "admin"),
                    ("usrOldPass", &old),
                    ("usrPass", &new),
                    ("usrPass2", &again),
                    ("usrPassEncode", &encoded),
                ],
            )
            .await?;
        // Possibly set: a restart to undo tries it first.
        self.password = Some(password.to_string());
        // Read back: the new one signs in, and the factory one no more.
        if !self.ui.login(at, password, self.timing.read_back).await? {
            self.password = None;
            return Err(Failure::new("its web UI didn't take the new admin password"));
        }
        tracing::info!("adoption: the admin password of the switch at {at} was changed");
        Ok(())
    }

    async fn community(&mut self, own: &str) -> Result<(), Failure> {
        let at = self.at;
        self.login(at).await?;
        let (_, token) = self.ui.page(at, 2572).await?;
        self.ui.post(at, 2575, &token, &[("comm_name", own), ("comm_access", "0")]).await?;
        // Read back: the router's community reads, and may not write.
        let client = self.snmp(at, own).await?;
        let answers = self.read_back(|| async { client.get(&[Oid::new(mib::SYS_NAME)]).await.is_ok() }).await;
        if !answers {
            return Err(Failure::new("it didn't answer the router's SNMP community"));
        }
        if client.set(&[(Oid::new(mib::SYS_LOCATION), Value::text(FACTORY.location))]).await.is_ok() {
            return Err(Failure::new("the router's SNMP community may change its settings: it should only read them"));
        }
        tracing::info!("adoption: the router's SNMP community was added on the switch at {at}");
        let (page, token) = self.ui.page(at, 2572).await?;
        let row = web::community_row(&page, PUBLIC)
            .ok_or_else(|| Failure::new("its web UI didn't list the community public"))?;
        self.ui.get(at, 2576, &[("_del", &row), ("XSSID", &token)]).await?;
        let public = self.snmp(at, PUBLIC).await?;
        let gone = self.read_back(|| async { public.get(&[Oid::new(mib::SYS_NAME)]).await.is_err() }).await;
        if !gone {
            return Err(Failure::new("it still answers the SNMP community public"));
        }
        self.public_gone = true;
        tracing::info!("adoption: the SNMP community public was removed from the switch at {at}");
        Ok(())
    }

    async fn management(&mut self, vlan: u16) -> Result<(), Failure> {
        let at = self.at;
        self.login(at).await?;
        let (page, token) = self.ui.page(at, 516).await?;
        let kept = |name: &str, default: &str| web::field_value(&page, name).unwrap_or_else(|| default.into());
        let (ip, netmask, gateway, dns1, dns2) = (
            kept("ip", "0.0.0.0"),
            kept("netmask", "0.0.0.0"),
            kept("gateway", "0.0.0.0"),
            kept("dns1", "0.0.0.0"),
            kept("dns2", "0.0.0.0"),
        );
        let vlan = vlan.to_string();
        // It moves at once: the request gets no answer, and isn't asked again.
        let _ = self
            .ui
            .post(
                at,
                517,
                &token,
                &[
                    ("mode", "1"),
                    ("ip", &ip),
                    ("netmask", &netmask),
                    ("gateway", &gateway),
                    ("dns1", &dns1),
                    ("dns2", &dns2),
                    ("management_vlan", &vlan),
                    ("sysSubmit", "Apply"),
                ],
            )
            .await;
        tracing::info!("adoption: the management of the switch at {at} was moved onto VLAN {vlan}");
        Ok(())
    }

    async fn answers(&mut self, at: Ipv4Addr, own: &str) -> bool {
        match self.snmp(at, own).await {
            Ok(client) => client.get(&[Oid::new(mib::SYS_NAME)]).await.is_ok(),
            Err(_) => false,
        }
    }

    async fn save(&mut self, at: Ipv4Addr) -> Result<(), Failure> {
        // A new session at its new address: the old one stayed behind.
        self.login(at).await?;
        // Once: a GET of it saves, so it is never asked again blindly.
        let answer = self.ui.get(at, 6, &[]).await?;
        self.ui.logout(at).await;
        match answer {
            Some(body) if !body.to_ascii_lowercase().contains("fail") && !body.contains("Error") => {
                tracing::info!("adoption: the switch at {at} saved its settings");
                Ok(())
            }
            Some(_) => Err(Failure::new("its web UI refused to save")),
            None => Err(Failure::new("its web UI didn't answer the save")),
        }
    }

    async fn undo(&mut self, at: Ipv4Addr) -> bool {
        let restart = Oid::new(mib::ZYXEL_SYS_MGMT_REBOOT);
        if !self.public_gone
            && let Ok(client) = self.snmp(self.at, PUBLIC).await
            && client.set(&[(restart, Value::Integer(1))]).await.is_ok()
        {
            tracing::info!("adoption: the switch at {} was restarted over SNMP", self.at);
            return true;
        }
        for at in [at, self.at] {
            if self.login(at).await.is_err() {
                continue;
            }
            let Ok((_, token)) = self.ui.page(at, 5888).await else { continue };
            if self.ui.post(at, 5889, &token, &[("sysSubmit", "Reboot")]).await.is_ok() {
                tracing::info!("adoption: the switch at {at} was restarted by its web UI");
                return true;
            }
        }
        tracing::warn!("adoption: the switch at {} couldn't be restarted: it must be power-cycled", self.at);
        false
    }
}

/// VLAN `vlan`'s egress and untagged lists with each port of `roles` as its role says: a trunk has
/// the LAN untagged and every other VLAN tagged; an untagged port (or a MAB one: a GS1900 does no MAB)
/// the LAN alone, untagged; a disabled one is left as it is. Every other port, the link aggregation
/// groups among them, is left as it is.
pub fn memberships(egress: &[u8], untagged: &[u8], roles: &BTreeMap<u32, PortRole>, vlan: u16) -> (Vec<u8>, Vec<u8>) {
    let (mut egress, mut untagged) = (padded(egress), padded(untagged));
    let set = |list: &mut Vec<u8>, port: u32, on: bool| {
        let (octet, bit) = port_bit(port);
        if let Some(octet) = list.get_mut(octet) {
            if on { *octet |= bit } else { *octet &= !bit }
        }
    };
    for (port, role) in roles {
        let (member, tagged) = match (role, vlan == LAN) {
            (PortRole::Disabled, _) => continue,
            (_, true) => (true, false),
            (PortRole::Trunk, false) => (true, true),
            (PortRole::Untagged | PortRole::Mab, false) => (false, false),
        };
        set(&mut egress, *port, member);
        set(&mut untagged, *port, member && !tagged);
    }
    (egress, untagged)
}

/// The octet and bit of port `port` in a port list: port 1 is the first octet's high bit.
pub fn port_bit(port: u32) -> (usize, u8) {
    let at = port.saturating_sub(1) as usize;
    (at / 8, 0x80 >> (at % 8))
}

/// A port list as a GS1900 takes it: whole, its 128 octets.
fn padded(list: &[u8]) -> Vec<u8> {
    let mut list = list.to_vec();
    list.resize(OCTETS.max(list.len()), 0);
    list
}

fn number(value: &Value) -> Option<i64> {
    match value {
        Value::Integer(n) => Some(*n),
        Value::Gauge(n) => Some(i64::from(*n)),
        _ => None,
    }
}

/// An SNMP failure in words, its error-status by name.
fn status_words(error: &wrenway_snmp::Error) -> String {
    match error {
        wrenway_snmp::Error::Status(5) => "genErr".into(),
        wrenway_snmp::Error::Status(6) => "noAccess".into(),
        wrenway_snmp::Error::Status(13) => "resourceUnavailable: a VLAN of that name exists".into(),
        wrenway_snmp::Error::Status(17) => "notWritable".into(),
        wrenway_snmp::Error::NoAnswer => "no answer".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests;
