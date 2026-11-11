//! PROTOTYPE. `hal-example-x86-2nic [--no-schedules]`: the HAL of a made-up hardware model, an
//! x86 box with two ports (`wan0`, `lan0`). In production there is one such binary per model,
//! packaged in that model's installer, run as its own systemd unit with CAP_NET_ADMIN.
//!
//! Every OS call is stubbed: it prints what it would write (an nft ruleset, networkd files) and
//! writes nothing. It takes the schedules feature over, because nftables can match on day and
//! hour itself, so blocks start and end even while the core is down.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use futures::{StreamExt, stream::BoxStream};
use jiff::Timestamp;
use wrenway_hal::*;
use wrenway_hal_varlink::{HalDispatch, hal_socket, serve};

struct X86TwoNic {
    takes_schedules: bool,
    /// The firewall area names groups, but nft needs interfaces: the HAL keeps the last
    /// networks state to map one to the other. Areas are not fully independent.
    vlans: std::sync::Mutex<std::collections::BTreeMap<String, u16>>,
}
impl X86TwoNic {
    fn ifname(&self, group: &str) -> String {
        match self.vlans.lock().unwrap().get(group) {
            Some(v) => format!("lan0.{v}"),
            None => format!("lan0.?{group}"),
        }
    }
}

fn show(what: &str, body: String) {
    println!("[hal-example-x86-2nic] would write {what}:");
    for l in body.lines() {
        println!("    {l}");
    }
}

#[async_trait]
impl Hal for X86TwoNic {
    async fn handshake(&self) -> HookResult<HalInfo> {
        Ok(HalInfo { product: "hal-example-x86-2nic".into(), version: "0.0.0".into(), interfaces: interfaces_of(self) })
    }
    fn firewall(&self) -> &dyn Firewall {
        self
    }
    fn networks(&self) -> &dyn Networks {
        self
    }
    fn internet_off(&self) -> &dyn InternetOffHook {
        self
    }
    fn counters(&self) -> &dyn Counters {
        self
    }
    fn dns(&self) -> &dyn Dns {
        self
    }
    fn dhcp(&self) -> &dyn Dhcp {
        self
    }
    fn wan(&self) -> &dyn Wan {
        self
    }
    fn observe(&self) -> &dyn Observe {
        self
    }
    fn schedules(&self) -> Option<&dyn Schedules> {
        if self.takes_schedules { Some(self) } else { None }
    }
}

#[async_trait]
impl Networks for X86TwoNic {
    async fn apply(&self, d: NetworksState) -> HookResult<Applied> {
        *self.vlans.lock().unwrap() = d.networks.iter().map(|n| (n.group.clone(), n.vlan)).collect();
        let mut out = String::new();
        for n in &d.networks {
            out += &format!("/run/systemd/network/50-lan0.{v}.netdev   [VLAN] Id={v}\n", v = n.vlan);
            out += &format!("/run/systemd/network/50-lan0.{}.network  Address={} (group {})\n", n.vlan, n.subnet, n.group);
        }
        out += "then: networkctl reload (no restart, so links and leases survive)";
        show("networkd files", out);
        Ok(Applied { summary: format!("{} VLANs on lan0", d.networks.len()) })
    }
}

#[async_trait]
impl Firewall for X86TwoNic {
    async fn apply(&self, d: FirewallState) -> HookResult<Applied> {
        let mut out = String::from("table inet wrenway {   # replaced atomically with `nft -f`, counters kept\n  chain forward {\n    type filter hook forward priority 0; policy drop;\n");
        for g in &d.groups {
            for r in &g.may_reach {
                out += &format!("    iifname \"{}\" oifname \"{}\" accept   # {} may reach {r}\n", self.ifname(&g.group), self.ifname(r), g.group);
            }
        }
        out += "  }\n  chain input {\n    type filter hook input priority 0; policy drop;\n";
        for g in d.groups.iter().filter(|g| g.management) {
            out += &format!("    iifname \"{}\" tcp dport 443 accept   # management for {}\n", self.ifname(&g.group), g.group);
        }
        out += "  }\n}";
        show("an nft ruleset", out);
        Ok(Applied { summary: format!("nft ruleset for {} groups", d.groups.len()) })
    }
}

#[async_trait]
impl InternetOffHook for X86TwoNic {
    async fn apply(&self, d: InternetOffState) -> HookResult<Applied> {
        let now = Timestamp::now();
        let mut out = String::from("flush set inet wrenway internet_off\n");
        for e in &d.entries {
            let t = match e.until {
                Some(u) => format!(" timeout {}s", (u.as_second() - now.as_second()).max(1)),
                None => String::new(),
            };
            out += &format!("add element inet wrenway internet_off {{ \"{}\"{t} }}   # {}, {}\n", self.ifname(&e.group), e.group, e.why);
        }
        show("nft set elements (an entry with a timeout lifts itself)", out);
        Ok(Applied { summary: format!("{} groups with internet off", d.entries.len()) })
    }
}

#[async_trait]
impl Counters for X86TwoNic {
    async fn apply(&self, d: CountersState) -> HookResult<Applied> {
        Ok(Applied { summary: format!("nft counters for {} groups", d.groups.len()) })
    }
    async fn read(&self) -> HookResult<CounterReadings> {
        Ok(CounterReadings {
            groups: vec![GroupCounter { group: "trusted".into(), rx_bytes: 7_340_032, tx_bytes: 1_048_576 }],
        })
    }
}

#[async_trait]
impl Dns for X86TwoNic {
    async fn apply(&self, d: DnsState) -> HookResult<Applied> {
        Ok(Applied { summary: format!("stub: DNS policy for {} groups", d.groups.len()) })
    }
}

#[async_trait]
impl Dhcp for X86TwoNic {
    async fn apply(&self, d: DhcpState) -> HookResult<Applied> {
        Ok(Applied { summary: format!("stub: {} DHCP pools", d.pools.len()) })
    }
}

#[async_trait]
impl Schedules for X86TwoNic {
    async fn apply(&self, d: SchedulesState) -> HookResult<Applied> {
        let mut out = format!("# nft evaluates meta day/hour in local time: set TZ={} for nft\n", d.time_zone);
        for s in d.schedules.iter().filter(|s| s.active) {
            for b in &s.blocks {
                for g in &s.groups {
                    out += &format!(
                        "oifname \"wan0\" iifname \"{}\" meta day {{ {} }} meta hour \"{}\"-\"{}\" drop   # {}\n",
                        self.ifname(g),
                        b.days.join(", "),
                        b.start,
                        b.end,
                        s.name
                    );
                }
            }
        }
        show("nft schedule rules (the kernel enforces them, core or no core)", out);
        Ok(Applied { summary: format!("{} schedules compiled into nft", d.schedules.len()) })
    }
}

impl Wan for X86TwoNic {
    fn speed_test(&self) -> BoxStream<'static, HookResult<SpeedTestProgress>> {
        futures::stream::iter(1..=5u8)
            .then(|i| async move {
                tokio::time::sleep(Duration::from_millis(600)).await;
                let p = i * 20;
                Ok(SpeedTestProgress {
                    percent: p,
                    down_mbps: (p >= 40).then_some(870.5),
                    up_mbps: (p >= 80).then_some(412.0),
                    done: p == 100,
                })
            })
            .boxed()
    }
}

impl Observe for X86TwoNic {
    /// A fake script per subscriber: the WAN link drops and comes back, then a new device shows up.
    fn observe(&self) -> BoxStream<'static, Observation> {
        let script = vec![
            (8, Observation { kind: ObservationKind::LinkDown, port: Some("wan0".into()), mac: None, detail: None }),
            (3, Observation { kind: ObservationKind::LinkUp, port: Some("wan0".into()), mac: None, detail: Some("1000 Mbit/s".into()) }),
            (3, Observation { kind: ObservationKind::NewMac, port: Some("lan0".into()), mac: Some("02:00:00:00:be:ef".into()), detail: None }),
        ];
        futures::stream::iter(script)
            .then(|(secs, o)| async move {
                tokio::time::sleep(Duration::from_secs(secs)).await;
                o
            })
            .chain(futures::stream::pending())
            .boxed()
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let takes_schedules = !std::env::args().any(|a| a == "--no-schedules");
    let hal = X86TwoNic { takes_schedules, vlans: Default::default() };
    let d = HalDispatch { product: "hal-example-x86-2nic".into(), hal: Arc::new(hal) };
    serve(Arc::new(d), &hal_socket()).await
}
