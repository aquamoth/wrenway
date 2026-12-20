//! A GS1900-class switch as it comes from the factory (`research/gs1900-adoption`, section 1), and
//! as it behaves while it is set up:
//!
//! - **SNMP**: v2c with `public` read-write and no other community; the system group as the factory
//!   leaves it (`sysName` "GS1900", `sysLocation` "Location", `sysContact` "Contact"); Zyxel's
//!   private MIB's firmware and model; the community table, readable with `public`; Q-BRIDGE-MIB's
//!   static VLANs and PVIDs, writable with the agent's quirks ([`wrenway_snmp::Quirks::gs1900`]); and
//!   the private MIB's save and restart.
//! - **Its web UI** ([`web`]): the admin password, `admin`/`1234`, which it forces a change of at the
//!   first login; the SNMP communities; the management VLAN with DHCP; save; restart.
//! - **Running and saved**: every change applies to the running configuration at once; a save makes it
//!   the saved one; a restart or a power cycle ([`Gs1900::power_cycle`]) brings back the saved one.
//!
//! It records what was done to it, in order ([`Gs1900::log`]), and can be told to fail at a step
//! ([`Fault`]), so tests see an adoption stop where it should.

pub mod web;

use std::{
    collections::BTreeSet,
    net::IpAddr,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use wrenway_snmp::{Access, Agent, Oid, PUBLIC, Port, Quirks, SwitchConfig, Value, mib};

/// Replay the hand-configured walk including the links up at recording time.
pub fn configured_agent(management: [u8; 6]) -> Agent {
    crate::profile::recorded(management, true)
}

/// A hand-configured community labelled read-only in the switch UI (#194).
pub fn hand_setup_access() -> Access {
    #[derive(serde::Deserialize)]
    struct Capabilities {
        hand_setup_community_writes: bool,
    }
    let profile: Capabilities = serde_json::from_str(include_str!("../../../drivers/gs1900/profile.json")).unwrap();
    if profile.hand_setup_community_writes { Access::ReadWrite } else { Access::ReadOnly }
}

/// The admin password it comes with.
pub const FACTORY_PASSWORD: &str = "1234";
/// The firmware the bench unit ran, the one tested for adoption.
pub const TESTED_FIRMWARE: &str = "V2.90(AAZI.3) | 10/05/2026";

/// A step it can be told to fail at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fault {
    /// Its SNMP agent refuses every VLAN write (`genErr`).
    Vlans,
    /// It makes VLANs, but refuses every write of a VLAN's ports (`genErr`).
    Ports,
    /// Its web UI takes the new admin password but keeps the old one.
    Password,
    /// Its web UI takes a new community but never adds it.
    Community,
    /// Its management moves onto the VLAN, but its DHCP request never gets through: it is stranded.
    Management,
    /// Its web UI answers a save with an error, and saves nothing.
    Save,
    /// Its pages are another firmware's: its password page's script encodes passwords another way.
    OtherEncoding,
    /// Its pages are another firmware's: its IP page calls the management VLAN's field by another
    /// name.
    OtherIpPage,
}

/// What it is set up as, running or saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub password: String,
    pub communities: Vec<(String, Access)>,
    /// Its management VLAN, 1 as it comes.
    pub management_vlan: u16,
    /// Whether its address comes by DHCP.
    pub dhcp: bool,
    pub vlans: SwitchConfig,
}

pub(crate) struct Inner {
    running: Settings,
    saved: Settings,
    faults: BTreeSet<Fault>,
    log: Vec<String>,
    /// The clients signed in to its web UI, by the session cookie it gave each, with the token its
    /// forms carry.
    sessions: Vec<(String, String)>,
    /// Logins under way, by their `authId`, with whether the password was right.
    logins: Vec<(String, IpAddr, bool)>,
    tokens: u64,
}

impl std::fmt::Debug for Gs1900 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gs1900").finish_non_exhaustive()
    }
}

/// What is told of its management's VLAN.
type Told = Arc<dyn Fn(u16) + Send + Sync>;

/// A fake GS1900. A clone is the same switch.
#[derive(Clone)]
pub struct Gs1900 {
    agent: Agent,
    inner: Arc<Mutex<Inner>>,
    /// Told whenever its management moves to another VLAN, as the box hears it answer there.
    on_management: Arc<Mutex<Option<Told>>>,
}

impl Gs1900 {
    /// A GS1900 of `model` with `ports` ports (its last the uplink, with a link), with the hardware
    /// address `hardware_address`, running `firmware`, as it comes from
    /// the factory. Its writes apply `delay` after they are made, as a real one's 0.5 to 4 s.
    pub fn factory(hardware_address: [u8; 6], model: &str, firmware: &str, ports: u32, delay: Duration) -> Gs1900 {
        let wired: Vec<Port> =
            (1..=ports).map(|p| Port { speed_mbps: (p == ports).then_some(1000), ..Port::default() }).collect();
        let agent = crate::profile::gs1900(hardware_address, model, &wired, false);
        let bridge_ports: Vec<u32> = (1..=ports).chain(1000..=1007).collect();
        let vlans = SwitchConfig::factory(&bridge_ports, 128);
        agent.switch_config(Some(vlans.clone()), Quirks::gs1900(delay));
        for (oid, value) in [
            (mib::SYS_NAME, Value::text("GS1900")),
            (mib::SYS_LOCATION, Value::text("Location")),
            (mib::SYS_CONTACT, Value::text("Contact")),
            (mib::ZYXEL_SYS_SW_VERSION_STRING, Value::text(firmware)),
            (mib::ZYXEL_SYS_PRODUCT_MODEL, Value::text(model)),
            (mib::ZYXEL_SYS_MGMT_REBOOT, Value::Integer(0)),
            (mib::ZYXEL_SYS_MGMT_CONFIG_SAVE, Value::Integer(0)),
        ] {
            agent.set_value(Oid::new(oid), value);
        }
        // Its own, whatever the simulator tells of its wiring.
        agent.keep(Oid::new(&[1, 3, 6, 1, 2, 1, 1]));
        agent.keep(Oid::new(&[1, 3, 6, 1, 4, 1, 890]));
        agent.community_table(true);
        let factory = Settings {
            password: FACTORY_PASSWORD.into(),
            communities: vec![(PUBLIC.into(), Access::ReadWrite)],
            management_vlan: 1,
            dhcp: true,
            vlans,
        };
        let switch = Gs1900 {
            agent,
            inner: Arc::new(Mutex::new(Inner {
                running: factory.clone(),
                saved: factory,
                faults: BTreeSet::new(),
                log: Vec::new(),
                sessions: Vec::new(),
                logins: Vec::new(),
                tokens: 0,
            })),
            on_management: Arc::default(),
        };
        switch.hook_private_mib();
        switch
    }

    /// The private MIB's save and restart, written with a community that may write.
    fn hook_private_mib(&self) {
        let me = self.clone();
        self.agent.on_write(
            Oid::new(mib::ZYXEL_SYS_MGMT_CONFIG_SAVE),
            Some(Arc::new(move |value| {
                if *value == Value::Integer(1) {
                    me.save("snmp");
                }
                Ok(())
            })),
        );
        let me = self.clone();
        self.agent.on_write(
            Oid::new(mib::ZYXEL_SYS_MGMT_REBOOT),
            Some(Arc::new(move |value| {
                if *value == Value::Integer(1) {
                    me.note("snmp: restart");
                    me.power_cycle();
                }
                Ok(())
            })),
        );
    }

    /// From now on its agent tells of `ports` as its wiring (what each runs at, learned and hears
    /// over LLDP), with the hardware address `hardware_address`, as [`Agent::wired`] does; its system
    /// group, private MIB and VLANs stay its own.
    pub fn wire(&self, hardware_address: [u8; 6], model: &str, ports: &[Port]) {
        self.agent.replace(&crate::profile::gs1900(hardware_address, model, ports, false));
    }

    /// Its SNMP agent, to serve on a socket.
    pub fn agent(&self) -> Agent {
        self.agent.clone()
    }

    /// From now on, `told` is told the VLAN its management moves to, whenever it does, as the box
    /// hears it answer there; a VLAN it can't get an address on ([`Fault::Management`]) is told
    /// nothing.
    pub fn on_management(&self, told: impl Fn(u16) + Send + Sync + 'static) {
        *lock(&self.on_management) = Some(Arc::new(told));
    }

    /// From now on it fails at `fault`.
    pub fn fail(&self, fault: Fault) {
        self.inner().faults.insert(fault);
        let refuse: wrenway_snmp::Hook = Arc::new(|_| Err(5));
        match fault {
            Fault::Vlans => self.agent.on_write(Oid::new(mib::DOT1Q_VLAN_STATIC_TABLE), Some(refuse)),
            Fault::Ports => {
                self.agent.on_write(Oid::new(mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS), Some(refuse.clone()));
                self.agent.on_write(Oid::new(mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS), Some(refuse));
            }
            _ => {}
        }
    }

    pub(crate) fn fails(&self, fault: Fault) -> bool {
        self.inner().faults.contains(&fault)
    }

    /// What was done to it, in order: each SNMP write and web form it took, each save and restart.
    pub fn log(&self) -> Vec<String> {
        self.inner().log.clone()
    }

    pub(crate) fn note(&self, what: impl Into<String>) {
        self.inner().log.push(what.into());
    }

    /// How it is set up now, its running configuration.
    pub fn running(&self) -> Settings {
        let mut inner = self.inner();
        inner.running.communities = self.agent.answers();
        inner.running.vlans = self.agent.config().unwrap_or_else(|| inner.running.vlans.clone());
        inner.running.clone()
    }

    /// What it was last saved as, which a restart brings back.
    pub fn saved(&self) -> Settings {
        self.inner().saved.clone()
    }

    /// Saves its running configuration: from now on a restart brings it back.
    pub(crate) fn save(&self, by: &str) {
        let running = self.running();
        let mut inner = self.inner();
        inner.saved = running;
        inner.log.push(format!("{by}: save"));
    }

    /// It loses power and starts again on its saved configuration: its VLANs, communities, admin
    /// password and management as last saved (as it came, if never), and nobody signed in.
    pub fn power_cycle(&self) {
        let saved = self.saved();
        let moved = {
            let mut inner = self.inner();
            let moved = inner.running.management_vlan != saved.management_vlan;
            inner.running = saved.clone();
            inner.sessions.clear();
            inner.logins.clear();
            inner.log.push("power cycle".into());
            moved
        };
        self.agent.restore_config(saved.vlans.clone());
        self.agent.communities(saved.communities.iter().map(|(c, a)| (c.as_str(), *a)));
        if moved {
            self.tell_management(saved.management_vlan);
        }
    }

    pub(crate) fn tell_management(&self, vlan: u16) {
        let told = lock(&self.on_management).clone();
        if let Some(told) = told {
            told(vlan);
        }
    }

    pub(crate) fn inner(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// The obfuscation its pages' script puts a password through before it sends it, at the login and
/// the password change, and its reverse: the password reversed into every fifth of 321 less its
/// length random characters, its length's tens at position 123 and its units at 289 (positions
/// from 1). The fake reads it its own way, so a client that writes it wrongly is refused.
pub fn deobfuscate(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let digit = |at: usize| chars.get(at - 1)?.to_digit(10);
    let length = (digit(123)? * 10 + digit(289)?) as usize;
    if chars.len() + length != 321 {
        return None;
    }
    let reversed: Vec<char> = (1..=length).map(|n| chars.get(n * 5 - 1).copied()).collect::<Option<_>>()?;
    Some(reversed.into_iter().rev().collect())
}
