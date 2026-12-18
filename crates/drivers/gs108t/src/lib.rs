//! Netgear GS108T v1. The login page is public, everything else (including the software
//! version and forwarding table) waits for Adopt. There is no separate save or rollback.
//! Management moves last, after every VLAN membership and the read-only station read back.

mod pages;

use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

use wrenway_adoption::{
    BURST, DeviceKind, Driver, DriverManifest, FactoryProbe, Failure, Inspection, ItemReading, LanProbe,
    MacAuthSupport, ModelPattern, ModelSpec, PortRole, Reach, Recognised, Session, Survey, Timing, WebPorts,
    firmware_token,
    http::{self, Web},
};
use wrenway_snmp::{Answer, Client, Oid, PUBLIC, Value, mib};

/// Only the first generation speaks this web protocol. Later revisions are different switches.
pub const MODEL: &str = "GS108T v1";
/// Firmware versions proven on a real GS108T v1 unit.
pub const CONFIRMED_FIRMWARE: &[&str] = &["3.0.4.7"];

// The published factory setting. Only used after an explicit Adopt.
const DEFAULT: &str = "password";
const VLANS: &str = "/vlanConfiguration.html";
const STATIONS: &str = "/communityConfigurationBasic.html";
const PASSWORD_FIELDS: &[&str] = &["inputBox_oldPassword", "inputBox_newPassword", "inputBox_retypeNewPassword"];
const SNMP_WAIT: Duration = Duration::from_secs(1);

pub struct Gs108t {
    pub web: WebPorts,
    pub timing: Timing,
    pub snmp_port: u16,
}

impl Gs108t {
    fn web(&self, reach: &Reach) -> Web {
        Web::plain(self.web, self.timing.answer).through(reach.connector.clone())
    }
}

#[async_trait::async_trait]
impl Driver for Gs108t {
    fn manifest(&self) -> DriverManifest {
        let mut model = ModelSpec::confirmed(ModelPattern::exact(MODEL), DeviceKind::Switch, CONFIRMED_FIRMWARE);
        model.mac_authentication = MacAuthSupport::Unsupported;
        DriverManifest {
            // The v1 web password form takes at most 15 printable characters (manual §5).
            password_max_length: Some(15),
            factory_probe: Some(FactoryProbe { address: wrenway_hal::GS108T_FALLBACK, port: self.web.http }),
            lan_probe: Some(LanProbe { allow_loopback: self.web.http != 80 }),
            provisional_offer: true,
            preserves_recognised_model: true,
            ..DriverManifest::new("gs108t", vec![model])
        }
    }

    async fn recognise(&self, reach: &Reach) -> Result<Recognised, String> {
        let answer = self.web(reach).request(reach.at, "GET", "/", None).await.map_err(|e| e.0)?;
        if answer.as_deref().is_some_and(pages::login) {
            Ok(Recognised { model: MODEL.into(), kind: DeviceKind::Switch, pin: None, name_prefix: Some(MODEL.into()) })
        } else {
            Err("no GS108T v1 login form".into())
        }
    }

    async fn survey(&self, _reach: &Reach) -> Option<Survey> {
        None
    }

    async fn session(&self, reach: &Reach) -> Box<dyn Session> {
        Box::new(Setup {
            web: self.web(reach),
            at: reach.at,
            snmp_port: self.snmp_port,
            timing: self.timing,
            signed_in: false,
            mac: String::new(),
            table: BTreeMap::new(),
            pending_vlan: None,
            changed: false,
            station: Ipv4Addr::UNSPECIFIED,
            millis: 0,
            community: String::new(),
        })
    }

    async fn burst(&self, reach: &Reach) {
        let mut web = self.web(reach);
        for _ in 0..BURST {
            if !matches!(web.request(reach.at, "GET", "/", None).await, Ok(Some(_))) {
                break;
            }
        }
    }
}

struct Setup {
    web: Web,
    at: Ipv4Addr,
    snmp_port: u16,
    timing: Timing,
    signed_in: bool,
    mac: String,
    table: pages::Vlans,
    pending_vlan: Option<u16>,
    changed: bool,
    station: Ipv4Addr,
    millis: i64,
    community: String,
}

impl Setup {
    async fn get(&mut self, path: &str) -> Result<String, Failure> {
        self.web
            .request(self.at, "GET", path, None)
            .await?
            .ok_or_else(|| Failure::new(format!("it didn't answer {path}")))
    }

    async fn post(&mut self, action: &str, fields: &[(&str, &str)]) -> Result<String, Failure> {
        self.web
            .request(self.at, "POST", &format!("/{action}"), Some(&http::form(fields)))
            .await?
            .ok_or_else(|| Failure::new(format!("it didn't answer {action}")))
    }

    async fn snmp_answers(&self, at: Ipv4Addr, community: &str) -> bool {
        let Ok(client) = Client::connect(SocketAddr::from((at, self.snmp_port)), community, SNMP_WAIT).await else {
            return false;
        };
        client.get(&[Oid::new(mib::SYS_DESCR), Oid::new(mib::SYS_NAME), Oid::new(mib::SYS_SERVICES)]).await.is_ok()
    }

    async fn snmp_writes(&self, at: Ipv4Addr, community: &str) -> Option<bool> {
        let client = Client::connect(SocketAddr::from((at, self.snmp_port)), community, SNMP_WAIT).await.ok()?;
        let location = Oid::new(mib::SYS_LOCATION);
        let value = match client.get(std::slice::from_ref(&location)).await.ok()?.into_iter().next()? {
            Answer::Value(_, value) => value,
            Answer::Missing => Value::text(""),
        };
        match client.set(&[(location, value)]).await {
            Ok(_) => Some(true),
            Err(wrenway_snmp::Error::Status(_)) => Some(false),
            Err(_) => None,
        }
    }

    async fn sign_in(&mut self, password: &str) -> Result<(), Failure> {
        if !pages::login(&self.get("/").await?) {
            return Err(Failure::new("the GS108T v1 login form couldn't be recognised"));
        }
        // The form sends the browser clock in half-seconds. Use the HAL clock, with a
        // distinct timestamp for the second login even on a stopped simulator clock.
        let millis = self.millis;
        self.millis += 1;
        let time = format!("{}.{:03}", millis / 500, millis % 500 * 2);
        let reply = self.post("login.cgi", &[("password", password), ("rtime", &time)]).await?;
        if reply.contains("id=\"loginwrong\"") || reply.to_ascii_lowercase().contains("wrong password") {
            return Err(Failure::new("the GS108T refused the password. Factory reset it first"));
        }
        if reply.contains("Maximal number of logined user reached") {
            return Err(Failure::new("the GS108T has another web session. Sign out or wait for it to expire"));
        }
        let page = self.get("/sysInfo.html").await?;
        self.signed_in = page.contains("Software Version");
        let (mac, version) = pages::identity(&page)?;
        if !CONFIRMED_FIRMWARE.contains(&firmware_token(&version)) {
            return Err(Failure::new("the GS108T firmware isn't supported. This driver requires 3.0.4.7"));
        }
        if !self.mac.is_empty() && self.mac != mac {
            return Err(Failure::new("another switch answered"));
        }
        self.mac = mac;
        Ok(())
    }

    async fn table(&mut self) -> Result<pages::Vlans, Failure> {
        pages::vlans(&self.get(VLANS).await?, pages::Mode::Dot1q)
    }

    async fn verify(&mut self, id: u16, name: &str, mask: Option<&str>) -> Result<(), Failure> {
        let until = tokio::time::Instant::now() + self.timing.read_back;
        loop {
            let table = self.table().await?;
            if table.get(&id).is_some_and(|(n, m)| n == name && mask.is_none_or(|wanted| wanted == m)) {
                self.table = table;
                return Ok(());
            }
            if tokio::time::Instant::now() >= until {
                return Err(Failure::new(format!("VLAN {id} didn't read back as set")));
            }
            tokio::time::sleep(self.timing.poll).await;
        }
    }
}

#[async_trait::async_trait]
impl Session for Setup {
    async fn inspect(&mut self, context: &Inspection) -> Result<Option<ItemReading>, Failure> {
        self.millis = context.started.as_millisecond();
        self.station = context.station;
        tracing::warn!("the GS108T v1 only serves HTTP, so its settings travel in the clear");
        self.sign_in(DEFAULT).await?;
        let vlans = self.get(VLANS).await?;
        self.table = pages::vlans(&vlans, pages::Mode::Factory)?;
        pages::form(&vlans, "switchpage.cgi", &["vlanmode"])?;
        if self.table.len() != 1 {
            return Err(Failure::new("it has extra VLANs. Factory reset it first"));
        }
        pages::form(&vlans, "vlanconfig.cgi", &["action", "config"])?;
        pages::form(&self.get("/membership.html").await?, "membership.cgi", &["config"])?;
        pages::form(&self.get("/changePassword.html").await?, "password.cgi", PASSWORD_FIELDS)?;
        let page = self.get(STATIONS).await?;
        pages::form(&page, "snmpset.cgi", &["input1", "input2"])?;
        if !pages::stations(&page)?.is_empty() {
            return Err(Failure::new("it has an SNMP management station. Factory reset it first"));
        }
        pages::management(&self.get("/managementIp.html").await?)?;
        if !self.mac.eq_ignore_ascii_case(&context.hardware_address) {
            return Err(Failure::new("another device holds its address"));
        }
        pages::wiring(&self.get("/dynamic_addr.html").await?, &self.mac).map(Some)
    }

    async fn vlans(&mut self, vlans: &[(u16, String)]) -> Result<(), Failure> {
        if vlans.len() > 255 {
            return Err(Failure::new("a GS108T has room for only 256 VLANs including the LAN"));
        }
        // The v1 factory mode is port-based. Switching modes replaces the VLAN table.
        // Only do this after inspecting the entire factory configuration and the wiring.
        self.changed = true;
        self.post("switchpage.cgi", &[("vlanmode", "0")]).await?;
        self.table = self.table().await?;
        if self.table.len() != 1 {
            return Err(Failure::new("the switch didn't return to VLAN 1 alone in 802.1Q mode"));
        }
        for (id, _) in vlans {
            // The name field takes at most eight characters.
            let name = format!("ww{id}");
            self.post("vlanconfig.cgi", &[("action", "1"), ("config", &format!("{id},{name},"))]).await?;
            self.verify(*id, &name, None).await?;
        }
        Ok(())
    }

    async fn ports(&mut self, roles: &BTreeMap<u32, PortRole>, vlans: &[u16]) -> Result<(), Failure> {
        let mask: String = (1..=8).map(|p| if roles.get(&p) == Some(&PortRole::Trunk) { '2' } else { '0' }).collect();
        if !mask.contains('2') || roles.len() != 8 {
            return Err(Failure::new("its eight port roles weren't known"));
        }
        for id in vlans {
            let name = self.table.get(id).ok_or_else(|| Failure::new("a VLAN disappeared"))?.0.clone();
            self.post("membership.cgi", &[("config", &format!("{id},{name},{mask}"))]).await?;
            self.verify(*id, &name, Some(&mask)).await?;
        }
        // Each read returns the whole table. A later write must not have displaced an
        // earlier membership, especially the path to the management VLAN.
        if self.table.len() != vlans.len() + 1
            || vlans.iter().any(|id| self.table.get(id).is_none_or(|(_, members)| *members != mask))
        {
            return Err(Failure::new("the VLAN memberships changed while its ports were being set"));
        }
        Ok(())
    }

    fn password_persists(&self) -> bool {
        true
    }

    async fn admin_password(&mut self, password: &str) -> Result<(), Failure> {
        self.post(
            "password.cgi",
            &[(PASSWORD_FIELDS[0], DEFAULT), (PASSWORD_FIELDS[1], password), (PASSWORD_FIELDS[2], password)],
        )
        .await?;
        self.close().await;
        self.web = self.web.alongside();
        self.sign_in(password).await
    }

    async fn community(&mut self, own: &str) -> Result<(), Failure> {
        let station = self.station;
        self.community = own.into();
        // A single row: station, community, write access, two traps, enabled.
        let table = format!("\\{station}\\{own}\\0\\0\\0\\1");
        self.post("snmpset.cgi", &[("input1", &table), ("input2", "0")]).await?;
        let rows = pages::stations(&self.get(STATIONS).await?)?;
        // The CGI accepts 1 for enabled. Its page uses the opposite convention
        // for the two trap flags and admin status (ValueToEnable in UseCookies.js).
        if rows != [[station.to_string(), own.to_string(), "0".into(), "1".into(), "1".into(), "0".into()]] {
            return Err(Failure::new("it didn't keep the router as its only read-only SNMP station"));
        }
        Ok(())
    }

    async fn management(&mut self, vlan: u16) -> Result<(), Failure> {
        let f = pages::management(&self.get("/managementIp.html").await?)?;
        let interface = f.value("ifname").unwrap_or_default();
        let body = http::form(&[("ifname", &interface), ("management_vlan", &vlan.to_string())]);
        // The switch can renew its lease before returning the settings page.
        // In that case keep the cookie and read the page at the new address.
        let reply = self.web.request(self.at, "POST", "/dhcp.cgi", Some(&body)).await?;
        if !reply.as_deref().is_some_and(|page| pages::management_on(page, vlan)) {
            self.pending_vlan = Some(vlan);
        }
        Ok(())
    }

    async fn answers(&mut self, at: Ipv4Addr, own: &str) -> bool {
        self.snmp_answers(at, own).await
    }

    async fn save(&mut self, at: Ipv4Addr) -> Result<(), Failure> {
        // VLAN 0 (all) can also answer tagged requests. Check the actual setting.
        self.at = at;
        if let Some(vlan) = self.pending_vlan
            && !pages::management_on(&self.get("/managementIp.html").await?, vlan)
        {
            return Err(Failure::new(format!("it didn't confirm DHCP and management VLAN {vlan}")));
        }
        // Apply is persistent. Require the SNMP access check at the new address before success.
        if self.snmp_writes(at, &self.community).await != Some(false) || self.snmp_answers(at, PUBLIC).await {
            return Err(Failure::new("the switch didn't confirm read-only SNMP access for the router alone"));
        }
        Ok(())
    }

    async fn undo(&mut self, _at: Ipv4Addr) -> bool {
        false
    }

    fn recovery(&self, _undone: bool) -> String {
        if self.changed {
            "Press the switch’s Factory Defaults button before trying again.".into()
        } else {
            "Nothing was changed on it.".into()
        }
    }

    async fn close(&mut self) {
        if self.signed_in {
            let _ = self.get("/logout.cgi").await;
            self.signed_in = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wrenway_adoption::ModelSupport;

    #[test]
    fn manifest_declares_gs108t_v1_exact_match_and_capabilities() {
        let driver = Gs108t { web: WebPorts::STANDARD, timing: Timing::REAL, snmp_port: 161 };
        let manifest = driver.manifest();
        assert_eq!(manifest.models.len(), 1);
        let spec = &manifest.models[0];
        assert!(spec.matches("GS108T v1"));
        assert!(!spec.matches("GS108T v2"));
        assert_eq!(spec.support(Some("3.0.4.7")), ModelSupport::Confirmed);
        assert_eq!(spec.support(Some("3.0.5.0")), ModelSupport::UntestedFirmware);
        assert_eq!(spec.mac_authentication, MacAuthSupport::Unsupported);
        assert_eq!(manifest.password_max_length, Some(15));
        assert!(manifest.provisional_offer);
        assert!(manifest.preserves_recognised_model);
    }
}
