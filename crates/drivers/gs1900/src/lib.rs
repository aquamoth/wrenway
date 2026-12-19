//! The GS1900 family's adoption driver (`research/gs1900-adoption`): its VLANs and ports over SNMP
//! with `public` (Q-BRIDGE-MIB, with the family's quirks: a write shows 0.5 to 4 seconds later, one
//! table row per request, a port list always whole, its 128 octets); its admin password, SNMP
//! communities and management VLAN through its web UI ([`web`]), which SNMP can't set, each by the
//! form on its page as a browser fills it; saved by its web UI once the router reaches it on the
//! Infrastructure VLAN; restarted, to undo, over SNMP while `public` may still write, through its
//! web UI after.
//!
//! **Built to survive a firmware upgrade** (#210). Standard SNMP wherever it serves; the web UI only
//! for what SNMP can't set, and there only through its pages' own forms and links, so a field a
//! firmware adds goes back as the page gave it. Before its first change, `inspect` signs in with
//! the factory admin password and checks the one page it can see then, the forced password change:
//! its form and the script that encodes passwords, which the driver copies. Every later page is
//! checked as it is reached, before its form is sent: one that differs stops the adoption, and the
//! switch is restarted, back at its factory settings. Each firmware it was tested on has its real
//! pages in `pages/`, which its tests and the fake switch use.
//!
//! **Try again** (#258): a failed adoption restarts it, which drops everything unsaved, so a retry
//! mostly finds it back at its factory settings and starts over. One that couldn't be restarted is
//! signed in to with the password that adoption set, and its VLANs, their ports, its communities
//! and its management VLAN read back over SNMP and from the IP page; the save, a GET that saves
//! once, neither reads back nor is sent again.

pub mod web;

use std::{
    collections::BTreeMap,
    future::Future,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

use wrenway_adoption::{
    AdoptionPlan, Credentials, DeviceKind, Driver, DriverCheckFailure, DriverManifest, DriverRead, Factory, Failure,
    MacAuthSupport, ModelPattern, ModelSpec, PortRole, Reach, ReadAuth, Resumed, Session, StepOutcome, StepSpec,
    Timing, WebPorts, http::Web, snmp,
};
use wrenway_snmp::{Answer, Client, Oid, PUBLIC, Value, mib};

/// The GS1900 model confirmed on a real unit.
pub const CONFIRMED_MODEL: &str = "GS1900-10HP";
/// Family prefix covering untested GS1900 siblings (e.g. `GS1900-8`, `GS1900-24E`, `GS1900-48`).
pub const FAMILY_PREFIX: &str = "GS1900";
/// Firmware versions proven on a real `GS1900-10HP` unit (`pages/`).
pub const CONFIRMED_FIRMWARE: &[&str] = &["V2.90(AAZI.3)"];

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
/// The access right `comm_access` takes for a community that may only read.
const READ_ONLY: &str = "0";
/// The `mode` that has it take its address by DHCP.
const DHCP: &str = "1";
/// How long an SNMP read or check waits for one answer on the LAN.
const SNMP_WAIT: Duration = Duration::from_secs(1);

/// The GS1900 driver, reached on these ports, waiting this long.
pub struct Gs1900 {
    pub snmp_port: u16,
    pub web: WebPorts,
    pub timing: Timing,
}

fn steps() -> Vec<StepSpec> {
    vec![
        // Done once it was changed since its factory settings: inspected before the first change.
        StepSpec::inspect("inspect", "Check settings").reads_back(),
        StepSpec::configure("vlans", "Configure networks").reads_back().repeats(),
        StepSpec::configure("ports", "Configure ports").reads_back().repeats(),
        StepSpec::configure("password", "Set admin password").reads_back(),
        StepSpec::configure("snmp", "Enable monitoring").reads_back(),
        StepSpec::configure("management", "Move to management network").reads_back(),
        StepSpec::commit("save", "Save settings"),
    ]
}

#[async_trait::async_trait]
impl Driver for Gs1900 {
    fn manifest(&self) -> DriverManifest {
        // Zyxel's GS1900 family (factory firmware): 802.1X on its ports, but no MAC authentication,
        // as found on the box (#193). Adoption was tested on a GS1900-10HP on V2.90(AAZI.3).
        let mut confirmed =
            ModelSpec::confirmed(ModelPattern::exact(CONFIRMED_MODEL), DeviceKind::Switch, CONFIRMED_FIRMWARE);
        confirmed.mac_authentication = MacAuthSupport::Unsupported;
        confirmed.lldp_numeric_ports = Some(10);
        confirmed.steps = steps();

        let mut siblings = ModelSpec::untested_sibling(ModelPattern::prefix(FAMILY_PREFIX), DeviceKind::Switch);
        siblings.mac_authentication = MacAuthSupport::Unsupported;
        siblings.steps = steps();

        DriverManifest { admin_user: Some("admin".into()), ..DriverManifest::new("gs1900", vec![confirmed, siblings]) }
    }

    async fn read(&self, reach: &Reach, creds: &Credentials) -> DriverRead {
        let wait = self.timing.answer.min(SNMP_WAIT);
        let (reading, auth) = snmp::read(reach.at, self.snmp_port, wait, creds).await;
        let survey = if auth == ReadAuth::Factory && creds.trusted {
            snmp::survey_factory(reach.at, self.snmp_port, wait, &FACTORY, Some(mib::ZYXEL_SYS_SW_VERSION_STRING)).await
        } else {
            None
        };
        DriverRead { reading, survey, auth }
    }

    async fn check(&self, reach: &Reach, creds: &Credentials) -> Result<(), DriverCheckFailure> {
        let wait = self.timing.answer.min(SNMP_WAIT);
        snmp::check(reach.at, self.snmp_port, wait, creds).await
    }

    async fn session(&self, reach: &Reach) -> Box<dyn Session> {
        Box::new(Gs1900Session {
            at: reach.at,
            snmp_port: self.snmp_port,
            timing: self.timing,
            ui: web::Ui {
                web: Web::new(self.web, self.timing.answer)
                    .through(reach.connector.clone())
                    .pinned_to(reach.pin.clone()),
            },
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

    /// Signs in to its web UI where it was, with its factory admin password.
    async fn factory_login(&mut self) -> Result<(), Failure> {
        match self.ui.login(self.at, FACTORY_PASSWORD, self.timing.read_back).await? {
            true => Ok(()),
            false => {
                Err(Failure::new("its web UI refused the factory admin password: it isn't at its factory settings"))
            }
        }
    }

    async fn inspect(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        if plan.snmp_community.is_none() {
            return Err(Failure::new("the router has no SNMP community yet"));
        }
        if plan.port_roles.is_empty() {
            return Err(Failure::new("its ports' roles aren't known yet: its way up to the router isn't known"));
        }
        let at = self.at;
        self.factory_login().await?;
        // Every page is the forced change while the password is the factory one: the one page there
        // is to check before the first change.
        let page = self.ui.page(at, 30).await.map(|(page, _)| page);
        self.ui.logout(at).await;
        password_form(&page?)?;
        tracing::info!("adoption: the web UI of the switch at {at} is as on its tested firmware");
        Ok(StepOutcome::default())
    }

    /// Try again: signed in with the password the failed adoption set, or else its factory one, which
    /// finds it back at its factory settings (restarted), or changed short of its password.
    async fn resume(&mut self, plan: &AdoptionPlan) -> Result<Resumed, Failure> {
        let at = self.at;
        if self.ui.login(at, &plan.admin_password, self.timing.read_back).await? {
            self.password = Some(plan.admin_password.clone());
            self.public_gone = !self.answers_to(at, PUBLIC).await;
            return Ok(Resumed::AsLeft { password: true });
        }
        if !self.ui.login(at, FACTORY_PASSWORD, self.timing.read_back).await? {
            return Err(Failure::new("its web UI refused both the password the router set and its factory one"));
        }
        self.ui.logout(at).await;
        let wait = self.timing.answer.min(SNMP_WAIT);
        let survey = snmp::survey_factory(at, self.snmp_port, wait, &FACTORY, None).await;
        match survey.is_some_and(|survey| survey.fresh.is_ok()) {
            true => Ok(Resumed::Reset),
            false => Ok(Resumed::AsLeft { password: false }),
        }
    }

    /// Whether `community` reads its settings at `at`.
    async fn answers_to(&self, at: Ipv4Addr, community: &str) -> bool {
        match self.snmp(at, community).await {
            Ok(client) => client.get(&[Oid::new(mib::SYS_NAME)]).await.is_ok(),
            Err(_) => false,
        }
    }

    /// Whether step `step` reads back as done, as Try again asks.
    async fn done(&mut self, step: &str, plan: &AdoptionPlan) -> Result<bool, Failure> {
        let at = self.at;
        let own = plan.snmp_community.as_deref().unwrap_or(PUBLIC);
        let reader = if self.public_gone { own } else { PUBLIC };
        match step {
            "inspect" => Ok(true),
            "vlans" => {
                let client = self.snmp(at, reader).await?;
                for (vlan, name) in &plan.vlans {
                    let row = u32::from(*vlan);
                    let asked = [
                        Oid::new(mib::DOT1Q_VLAN_STATIC_ROW_STATUS).child(&[row]),
                        Oid::new(mib::DOT1Q_VLAN_STATIC_NAME).child(&[row]),
                    ];
                    let shows = matches!(
                        client.get(&asked).await.as_deref(),
                        Ok([Answer::Value(_, Value::Integer(mib::ROW_ACTIVE)), Answer::Value(_, Value::Bytes(n))]) if n == name.as_bytes()
                    );
                    if !shows {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            "ports" => {
                let client = self.snmp(at, reader).await?;
                let vlans = plan.vlans.iter().map(|(v, _)| *v).filter(|v| *v != LAN).chain([LAN]);
                for vlan in vlans {
                    let columns = [mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS]
                        .map(|c| Oid::new(c).child(&[u32::from(vlan)]));
                    let held = client.get(&columns).await;
                    let Ok([Answer::Value(_, Value::Bytes(egress)), Answer::Value(_, Value::Bytes(untagged))]) =
                        held.as_deref()
                    else {
                        return Ok(false);
                    };
                    let (egress, untagged) = (padded(egress), padded(untagged));
                    if memberships(&egress, &untagged, &plan.port_roles, vlan) != (egress, untagged) {
                        return Ok(false);
                    }
                }
                for (port, role) in &plan.port_roles {
                    let (oid, wanted) = match role {
                        PortRole::Disabled => (Oid::new(mib::IF_ADMIN_STATUS).child(&[*port]), mib::DOWN),
                        _ => (Oid::new(mib::DOT1Q_PVID).child(&[*port]), i64::from(LAN)),
                    };
                    let held = client.get(std::slice::from_ref(&oid)).await;
                    if !matches!(held.as_deref(), Ok([Answer::Value(_, v)]) if number(v) == Some(wanted)) {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            "password" => Ok(self.password.is_some()),
            "snmp" => {
                let own_reads = self.answers_to(at, own).await;
                let public_reads = self.answers_to(at, PUBLIC).await;
                match (own_reads, public_reads) {
                    (true, false) => Ok(true),
                    (false, true) => Ok(false),
                    _ => Err(Failure::new("its SNMP communities are half set")),
                }
            }
            "management" => {
                self.login(at).await?;
                let (page, _) = self.ui.page(at, 516).await?;
                let form = web::form_on(&page, 516, 517)?;
                let vlan = form.value("management_vlan");
                let dhcp = form.value("mode").as_deref() == Some(DHCP);
                match vlan.and_then(|v| v.parse::<u16>().ok()) {
                    Some(vlan) if vlan == plan.infrastructure_vlan && dhcp => Ok(true),
                    Some(LAN) => Ok(false),
                    _ => Err(Failure::new("its management is on another VLAN than the router set")),
                }
            }
            other => Err(Failure::new(format!("its step {other} can't be read back"))),
        }
    }

    async fn vlans(&mut self, vlans: &[(u16, String)]) -> Result<StepOutcome, Failure> {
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
        Ok(StepOutcome::default())
    }

    async fn ports(&mut self, roles: &BTreeMap<u32, PortRole>, vlans: &[u16]) -> Result<StepOutcome, Failure> {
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
        Ok(StepOutcome::default())
    }

    async fn admin_password(&mut self, password: &str) -> Result<StepOutcome, Failure> {
        let at = self.at;
        self.factory_login().await?;
        if self.ui.web.over_https() == Some(false) {
            tracing::warn!("adoption: the switch at {at} serves no HTTPS: its new admin password goes over plain HTTP");
        }
        // Every page is the forced change while the password is the factory one.
        let (page, _) = self.ui.page(at, 30).await?;
        let form = password_form(&page)?;
        // Each obfuscated on its own, as its page's script does, which then submits the form.
        let hidden = |text: &str| web::obfuscated(text, wrenway_adoption::random::below);
        let (old, new, again, encoded) =
            (hidden(FACTORY_PASSWORD), hidden(password), hidden(password), hidden(password));
        let set = [("usrOldPass", &*old), ("usrPass", &new), ("usrPass2", &again), ("usrPassEncode", &encoded)];
        self.ui.submit(at, 30, &form, &set, None).await?;
        // Possibly set: a restart to undo tries it first.
        self.password = Some(password.to_string());
        // Read back: the new one signs in, and the factory one no more.
        if !self.ui.login(at, password, self.timing.read_back).await? {
            self.password = None;
            return Err(Failure::new("its web UI didn't take the new admin password"));
        }
        tracing::info!("adoption: the admin password of the switch at {at} was changed");
        Ok(StepOutcome { reading: None, password_set: true, password_persists: false })
    }

    async fn community(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        let own = plan.snmp_community.as_deref().ok_or_else(|| Failure::new("the router has no SNMP community yet"))?;
        let at = self.at;
        self.login(at).await?;
        // Its Add, then the page that leads to, as the owner would.
        let (page, _) = self.ui.page(at, 2572).await?;
        let add = web::form_on(&page, 2572, 2573)?;
        let page = self
            .ui
            .submit(at, 2572, &add, &[], web::pressed(&add))
            .await?
            .ok_or_else(|| Failure::new("its web UI didn't answer its communities' Add"))?;
        let form = web::form_on(&page, 2573, 2575)?;
        self.ui.submit(at, 2573, &form, &[("comm_name", own), ("comm_access", READ_ONLY)], web::pressed(&form)).await?;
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
        // `public`'s Delete, as its row links it.
        let (page, token) = self.ui.page(at, 2572).await?;
        let link = web::delete_link(&page, PUBLIC)
            .ok_or_else(|| Failure::new("its web UI didn't list the community public"))?;
        self.ui.follow(at, &link, &token).await?;
        let public = self.snmp(at, PUBLIC).await?;
        let gone = self.read_back(|| async { public.get(&[Oid::new(mib::SYS_NAME)]).await.is_err() }).await;
        if !gone {
            return Err(Failure::new("it still answers the SNMP community public"));
        }
        self.public_gone = true;
        tracing::info!("adoption: the SNMP community public was removed from the switch at {at}");
        Ok(StepOutcome::default())
    }

    async fn management(&mut self, vlan: u16) -> Result<StepOutcome, Failure> {
        let at = self.at;
        self.login(at).await?;
        let (page, _) = self.ui.page(at, 516).await?;
        let form = web::form_on(&page, 516, 517)?;
        let vlan = vlan.to_string();
        // Every other field as the page gives it; refused before it is sent should the form differ.
        let fields = web::fill(&form, 516, &[("mode", DHCP), ("management_vlan", &vlan)], web::pressed(&form))?;
        // It moves at once: the request gets no answer, and isn't asked again.
        let _ = self.ui.send(at, &form, &fields).await;
        tracing::info!("adoption: the management of the switch at {at} was moved onto VLAN {vlan}");
        Ok(StepOutcome::default())
    }

    async fn save(&mut self, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        // A new session at its new address: the old one stayed behind.
        self.login(at).await?;
        // Once: a GET of it saves, so it is never asked again blindly.
        let answer = self.ui.get(at, 6, &[]).await?;
        self.ui.logout(at).await;
        match answer {
            Some(body) if !body.to_ascii_lowercase().contains("fail") && !body.contains("Error") => {
                tracing::info!("adoption: the switch at {at} saved its settings");
                Ok(StepOutcome::default())
            }
            Some(_) => Err(Failure::new("its web UI refused to save")),
            None => Err(Failure::new("its web UI didn't answer the save")),
        }
    }
}

/// The forced password change's form on `page` (`cmd=30`), once its page is as the driver knows it:
/// its form takes the fields the driver sets, and its script encodes them as [`web::obfuscated`] does.
fn password_form(page: &str) -> Result<web::Form, Failure> {
    let form = web::form_on(page, 30, 31)?;
    let set = ["usrOldPass", "usrPass", "usrPass2", "usrPassEncode"].map(|name| (name, ""));
    web::fill(&form, 30, &set, None)?;
    if let Some(line) = web::ENCODE_SCRIPT.iter().find(|line| !page.contains(*line)) {
        tracing::warn!("adoption: its password page's script lacks: {line}");
        return Err(Failure::new(
            "its web UI encodes passwords another way than on the firmware adoption was tested on",
        ));
    }
    Ok(form)
}

#[async_trait::async_trait]
impl Session for Gs1900Session {
    async fn run_step(&mut self, step_id: &str, plan: &AdoptionPlan, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        let vlan_ids: Vec<u16> = plan.vlans.iter().map(|(v, _)| *v).collect();
        match step_id {
            "inspect" => self.inspect(plan).await,
            "vlans" => self.vlans(&plan.vlans).await,
            "ports" => self.ports(&plan.port_roles, &vlan_ids).await,
            "password" => self.admin_password(&plan.admin_password).await,
            "snmp" => self.community(plan).await,
            "management" => self.management(plan.infrastructure_vlan).await,
            "save" => self.save(at).await,
            other => Err(Failure::new(format!("unknown adoption step {other:?}"))),
        }
    }

    async fn resume(&mut self, plan: &AdoptionPlan) -> Result<Resumed, Failure> {
        Gs1900Session::resume(self, plan).await
    }

    async fn done(&mut self, step_id: &str, plan: &AdoptionPlan, _at: Ipv4Addr) -> Result<bool, Failure> {
        Gs1900Session::done(self, step_id, plan).await
    }

    async fn answers(&mut self, at: Ipv4Addr, plan: &AdoptionPlan) -> bool {
        let Some(own) = plan.snmp_community.as_deref() else { return false };
        match self.snmp(at, own).await {
            Ok(client) => client.get(&[Oid::new(mib::SYS_NAME)]).await.is_ok(),
            Err(_) => false,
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
            let Ok((page, _)) = self.ui.page(at, 5888).await else { continue };
            let Ok(form) = web::form_on(&page, 5888, 5889) else { continue };
            if self.ui.submit(at, 5888, &form, &[], web::pressed(&form)).await.is_ok() {
                tracing::info!("adoption: the switch at {at} was restarted by its web UI");
                return true;
            }
        }
        tracing::warn!("adoption: the switch at {} couldn't be restarted: it must be power-cycled", self.at);
        false
    }

    fn recovery(&self, undone: bool) -> String {
        match undone {
            true => "Nothing was saved on it: it was restarted, back at its factory settings.".into(),
            false => "It couldn't be restarted: try again, or power-cycle it to start over.".into(),
        }
    }

    fn pinned(&self) -> Option<String> {
        // Over plain HTTP, nothing was pinned.
        self.ui.web.over_https().filter(|https| *https).and_then(|_| self.ui.web.pinned())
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
