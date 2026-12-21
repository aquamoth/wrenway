//! A GS108T v1 for the simulator and API tests. It starts with no SNMP, takes just one
//! web session, and keeps each Apply immediately. The small pages follow the fields and
//! JavaScript tables of the real 3.0.4.7 pages (`crates/drivers/gs108t/pages/`). As a real one, it
//! is heard on the LAN untagged and on every VLAN of its uplink, whatever its management VLAN
//! ([`Gs108t::heard_on`], #257), and it asks for a lease as it restarts and when its management
//! changes ([`Gs108t::on_lease`]).

use std::{
    collections::BTreeMap,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
};

use tokio::{io::AsyncWriteExt, net::TcpListener};
use wrenway_snmp::{Access, Agent, Kind, Port};

use crate::request::{Request, read_request};

#[derive(Clone)]
pub struct Gs108t {
    mac: [u8; 6],
    uplink: usize,
    agent: Agent,
    inner: Arc<Mutex<Switch>>,
}

impl std::fmt::Debug for Gs108t {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gs108t").finish_non_exhaustive()
    }
}

struct Switch {
    settings: Settings,
    ports: Vec<Port>,
    signed_in: bool,
    sign_ins: usize,
    leased: Option<Arc<dyn Fn() + Send + Sync>>,
    ignore_membership: bool,
    ignore_station: bool,
    /// Station writes still to ignore, as a busy switch might, before it takes one.
    ignore_stations: usize,
    /// Its VLANs are refused once it is in 802.1Q mode.
    ignore_vlans: bool,
    /// Its lease is heard only once [`Gs108t::release_lease`] is called: slow to come up.
    hold_lease: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Settings {
    pub firmware: String,
    pub dot1q: bool,
    pub password: String,
    pub vlans: BTreeMap<u16, (String, String)>,
    pub station: Option<(Ipv4Addr, String)>,
    pub management: u16,
}

impl Gs108t {
    pub fn factory(mac: [u8; 6], uplink: usize) -> Self {
        let agent = Agent::default();
        agent.communities([]);
        // The 32-bit byte counters alone (#340).
        agent.counts_octets(false);
        let settings = Settings {
            firmware: "3.0.4.7".into(),
            dot1q: false,
            password: "password".into(),
            vlans: BTreeMap::from([(1, ("Default".into(), "22222222".into()))]),
            station: None,
            management: 0,
        };
        let inner = Switch {
            settings,
            ports: vec![],
            signed_in: false,
            sign_ins: 0,
            leased: None,
            ignore_membership: false,
            ignore_station: false,
            ignore_stations: 0,
            ignore_vlans: false,
            hold_lease: false,
        };
        Self { mac, uplink, agent, inner: Arc::new(Mutex::new(inner)) }
    }

    pub fn agent(&self) -> Agent {
        self.agent.clone()
    }
    pub fn wire(&self, ports: &[Port]) {
        self.inner.lock().unwrap().ports = ports.to_vec();
        self.agent.replace(&Agent::wired(Kind::Switch, self.mac, "", "GS108T v1", ports));
    }
    /// From now on, `f` is told whenever it takes a lease: as it restarts, and when its management
    /// changes. Where it is heard then is [`Gs108t::heard_on`].
    pub fn on_lease(&self, f: impl Fn() + Send + Sync + 'static) {
        self.inner.lock().unwrap().leased = Some(Arc::new(f));
    }
    /// Where it is heard, as a real one is whatever its management VLAN (#257): on the LAN
    /// untagged, and on every VLAN its uplink is a member of.
    pub fn heard_on(&self) -> Vec<Option<u16>> {
        let s = self.inner.lock().unwrap();
        let up = self.uplink - 1;
        let tagged = s
            .settings
            .vlans
            .iter()
            .filter(|(id, (_, members))| **id != 1 && s.settings.dot1q && members.as_bytes().get(up) != Some(&b'0'))
            .map(|(id, _)| Some(*id));
        std::iter::once(None).chain(tagged).collect()
    }
    pub fn settings(&self) -> Settings {
        self.inner.lock().unwrap().settings.clone()
    }
    pub fn sign_ins(&self) -> usize {
        self.inner.lock().unwrap().sign_ins
    }
    pub fn set_firmware(&self, firmware: &str) {
        self.inner.lock().unwrap().settings.firmware = firmware.into();
    }
    pub fn change_password(&self) {
        self.inner.lock().unwrap().settings.password = "changed".into();
    }
    pub fn add_port_based_vlan(&self) {
        self.inner.lock().unwrap().settings.vlans.insert(2, ("Office".into(), "22000000".into()));
    }
    pub fn ignore_membership(&self) {
        self.inner.lock().unwrap().ignore_membership = true;
    }
    pub fn ignore_station(&self) {
        self.inner.lock().unwrap().ignore_station = true;
    }
    /// Its first SNMP station write is ignored, as a busy switch might; the next is taken (#258).
    pub fn ignore_station_once(&self) {
        self.inner.lock().unwrap().ignore_stations = 1;
    }
    /// Every VLAN it is asked to make in 802.1Q mode is ignored: its networks end up half made.
    pub fn ignore_vlans(&self) {
        self.inner.lock().unwrap().ignore_vlans = true;
    }
    /// It restarts and takes its lease, but it isn't heard until [`Gs108t::release_lease`]: a switch
    /// slow to come up.
    pub fn hold_lease(&self) {
        self.inner.lock().unwrap().hold_lease = true;
    }
    /// It is heard at its lease, at last.
    pub fn release_lease(&self) {
        let leased = {
            let mut s = self.inner.lock().unwrap();
            s.hold_lease = false;
            s.leased.clone()
        };
        if let Some(leased) = leased {
            leased();
        }
    }
    pub fn power_cycle(&self) {
        self.inner.lock().unwrap().signed_in = false;
        self.agent.restart_octets();
    }

    /// Port `port` receives `in_bps` and sends `out_bps` bits per second from now on (#340): its
    /// 32-bit byte counters rise by as much, and wrap. Port N is interface N.
    pub fn traffic(&self, port: u32, in_bps: u64, out_bps: u64) {
        self.agent.traffic(port, in_bps, out_bps);
    }

    pub async fn serve_http(self, listener: TcpListener) {
        while let Ok((mut stream, _)) = listener.accept().await {
            let switch = self.clone();
            tokio::spawn(async move {
                let Some(request) = read_request(&mut stream).await else { return };
                let Some(body) = switch.answer(&request) else { return };
                let headers = if request.target == "/login.cgi" && body.starts_with("<form id='IndexInfo'") {
                    // Login returns a redirect and two session cookies. As on hardware, the
                    // next request can go straight to the protected system page.
                    concat!(
                        "302 Found\r\nLocation: /index.html\r\n",
                        "Set-Cookie: Broadcom-WebSuperSmart=simulator; Path=/\r\n",
                        "Set-Cookie: WSSHID=active; Path=/login.cgi\r\n"
                    )
                } else {
                    "200 OK\r\n"
                };
                let response =
                    format!("HTTP/1.0 {headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    }

    fn answer(&self, request: &Request) -> Option<String> {
        let mut s = self.inner.lock().unwrap();
        let field = |key| request.field(key).unwrap_or_default();
        let done = Some("OK".into());
        match (request.method.as_str(), request.target.as_str()) {
            ("GET", "/" | "/logout.cgi") => {
                if request.target != "/" {
                    s.signed_in = false;
                }
                Some(
                    r#"<title>NetGear GS108T</title>
                  <form id="login" method="post" name="login" action="login.cgi">
                  <input name="password" type="password"><input type=hidden name=rtime></form>"#
                        .into(),
                )
            }
            ("POST", "/login.cgi") => {
                s.sign_ins += 1;
                if s.signed_in {
                    return Some("Maximal number of logined user reached!".into());
                }
                if field("password") != s.settings.password || field("rtime").parse::<f64>().is_err() {
                    return Some("wrong password".into());
                }
                s.signed_in = true;
                Some("<form id='IndexInfo'><a href='login.html'>Logout</a></form>".into())
            }
            _ if !s.signed_in
                || request.cookie("Broadcom-WebSuperSmart").as_deref() != Some("simulator")
                || request.cookie("WSSHID").is_some() =>
            {
                Some(r#"top.location.href = "login.html";"#.into())
            }
            ("GET", "/sysInfo.html") => Some(format!(
                r#"<form id="sysInfo">
                inputBox_SystemName = "";
                inputBox_LocationName = "";
                <td>MAC address</td><td>{}</td>
                <tr><td>Software Version</td></tr>
                <tr><td>GS108T</td><td>1.0.0.1</td><td>boot</td><td>{}</td></tr></form>"#,
                mac(&self.mac),
                s.settings.firmware
            )),
            ("GET", "/dynamic_addr.html") => Some(s.forwarding_table()),
            ("GET", "/vlanConfiguration.html" | "/membership.html") => Some(s.vlans(&request.target)),
            ("POST", "/switchpage.cgi") if field("vlanmode") == "0" => {
                s.settings.dot1q = true;
                s.settings.vlans = BTreeMap::from([(1, (String::new(), "11111111".into()))]);
                done
            }
            ("POST", "/vlanconfig.cgi") if s.settings.dot1q && field("action") == "1" && !s.ignore_vlans => {
                let value = field("config");
                let (v, name) = value.strip_suffix(',')?.split_once(',')?;
                if name.len() <= 8 {
                    s.settings.vlans.entry(v.parse().ok()?).or_insert((name.into(), "00000000".into()));
                }
                done
            }
            ("POST", "/membership.cgi") => {
                let value = field("config");
                let mut parts = value.split(',');
                let id = parts.next()?.parse::<u16>().ok()?;
                let (name, mask) = (parts.next()?, parts.next()?);
                if !s.ignore_membership
                    && let Some((n, members)) = s.settings.vlans.get_mut(&id)
                    && n == name
                    && mask.len() == 8
                    && mask.bytes().all(|c| matches!(c, b'0' | b'2'))
                {
                    *members = mask.into();
                }
                done
            }
            ("GET", "/changePassword.html") => Some(
                concat!(
                    "<form method=post action=password.cgi><input name=inputBox_oldPassword>",
                    "<input name=inputBox_newPassword><input name=inputBox_retypeNewPassword></form>"
                )
                .into(),
            ),
            ("POST", "/password.cgi") => {
                let new = field("inputBox_newPassword");
                if field("inputBox_oldPassword") == s.settings.password
                    && (1..=15).contains(&new.len())
                    && field("inputBox_retypeNewPassword") == new
                {
                    s.settings.password = new;
                    s.signed_in = false;
                }
                done
            }
            ("GET", "/communityConfigurationBasic.html") => Some(s.stations()),
            ("POST", "/snmpset.cgi") => {
                if s.ignore_station {
                    return done;
                }
                if s.ignore_stations > 0 {
                    s.ignore_stations -= 1;
                    return done;
                }
                let table = field("input1");
                let row: Vec<_> = table.split('\\').collect();
                if row.len() == 7 && row[3..7] == ["0", "0", "0", "1"] && field("input2") == "0" && !row[2].is_empty() {
                    s.settings.station = Some((row[1].parse().ok()?, row[2].into()));
                    self.agent.communities([(row[2], Access::ReadOnly)]);
                }
                done
            }
            ("GET", "/managementIp.html") => Some(format!(
                r#"var old_dhcp = "checked";
                var old_mng_vid = "{}";
                <form method=post action=dhcp.cgi><input name=ifname value=eth1 type=hidden>
                <input name=management_vlan type=hidden></form>"#,
                s.settings.management
            )),
            ("POST", "/dhcp.cgi") if field("ifname") == "eth1" => {
                let vlan = field("management_vlan").parse().ok()?;
                let up = self.uplink.checked_sub(1)?;
                if s.settings.vlans.get(&vlan)?.1.as_bytes().get(up) != Some(&b'2') {
                    return done;
                }
                // It asks for a lease again, wherever its management is. The web session survives
                // the renewal on the original firmware.
                s.settings.management = vlan;
                let leased = s.leased.clone().filter(|_| !s.hold_lease);
                drop(s);
                if let Some(leased) = leased {
                    leased();
                }
                None
            }
            ("GET", "/deviceReboot.html") => Some(
                "<form name=\"reset\" action=\"restart.cgi\" method=\"post\"><input name=\"confirm\" type=\"hidden\"></form>"
                    .into(),
            ),
            // It restarts on what it keeps, which is every change, and asks for a lease as it starts.
            ("POST", "/restart.cgi") if field("confirm") == "yes" => {
                s.signed_in = false;
                let leased = s.leased.clone().filter(|_| !s.hold_lease);
                drop(s);
                if let Some(leased) = leased {
                    leased();
                }
                Some("<form id=\"deviceReboot\"></form>".into())
            }
            _ => Some("unsupported page".into()),
        }
    }
}

fn mac(a: &[u8; 6]) -> String {
    a.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

impl Switch {
    fn forwarding_table(&self) -> String {
        let mut page = String::new();
        for (i, p) in self.ports.iter().enumerate() {
            for learned in &p.learned {
                page.push_str(&format!("port = \"{}\";\nmac = \"{}\";\nvid = \"1\";\n", i + 1, mac(learned)));
            }
        }
        page
    }

    fn vlans(&self, target: &str) -> String {
        let mode = if self.settings.dot1q { "8021q" } else { "port-based" };
        let mut page = format!("var VlanType = \"{mode}\";\n");
        page.push_str("<form method=post action=switchpage.cgi><input type=hidden name=vlanmode></form>\n");
        for (v, (name, ports)) in &self.settings.vlans {
            page.push_str(&format!(
                "Vlan_Vid[i] = \"{v}\";\nVlan_Name[i] = \"{name}\";\nVlan_Member[i] = \"{ports}\";\n"
            ));
        }
        page.push_str(&"PVid[i] = \"1\";\n".repeat(8));
        page.push_str(if target == "/membership.html" {
            "<form method=post action=membership.cgi><input type=hidden name=config></form>"
        } else {
            concat!(
                "<form method=post action=vlanconfig.cgi><input type=hidden name=action>",
                "<input type=hidden name=config></form>"
            )
        });
        page
    }

    fn stations(&self) -> String {
        let n = usize::from(self.settings.station.is_some());
        let mut page = String::from("var TrapT1 = 0;\n");
        if let Some((ip, name)) = &self.settings.station {
            page.push_str(&format!(
                "ip[i] = \"{ip}\";\ncommunity[i] = \"{name}\";\naccess[i] = \"0\";\ntrap2[i] = \"1\";\ntrap3[i] = \"1\";\nadmin[i] = \"0\";\n"
            ));
        }
        page.push_str(&format!("for(i = 1; i <= {n}; i++) {{}}\n"));
        page.push_str(concat!(
            "<form method=post action=snmpset.cgi><input type=hidden name=input1>",
            "<input type=hidden name=input2></form>"
        ));
        page
    }
}
