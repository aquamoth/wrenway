//! The drift loop's decisions (pure): what the HAL converges and reads back, one part per tool
//! ([`Part`]), when it reads which back on its own, and what it reports.
//!
//! The HAL reads back every area the core has handed it in this run every [`READ_BACK_EVERY`],
//! which catches anything: a hand edit with any tool, a file edited but not loaded yet, a daemon
//! stopped. Two events make it read back sooner, each after [`QUIET`] with no new one, so a burst of
//! changes is read back once:
//!
//! - **any change to the nftables ruleset** (the kernel's `NFNLGRP_NFTABLES` group): the firewall,
//!   since one command can open or close the whole box. The kernel names the process behind each
//!   change ([`changes`]), which the drift's detail carries.
//! - **a new link**, such as a USB NIC plugged in again ([`Links`]): the networks area, since the new
//!   interface is in no bridge until networkd puts it there; the firewall, since kernel 6.12 unhooks
//!   a `netdev` chain from a device that goes away, for good; and the rate limits, since a new device
//!   has no qdiscs. While a port's NIC is gone, what needs its device waits for it: nothing about it
//!   is a drift until it is back ([`crate::render::black_hole::gone_chains`]).
//!
//! Each readback that finds a difference converges the area back at once, then sends one `drift`
//! per area: the differences in the HAL's words ([`detail`]), and whether converging worked.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    time::{Duration, Instant},
};

use wrenway_hal::{Drift, Time};

/// How often the HAL reads back every area the core has handed it.
pub const READ_BACK_EVERY: Duration = Duration::from_secs(30);

/// How long an event waits for quiet before the readback it calls for.
pub const QUIET: Duration = Duration::from_secs(1);

/// What `READ_BACK_EVERY` is called in the HAL's environment, where the behaviour suite sets it in
/// seconds, so its tests don't wait 30 s each. The image never sets it.
pub const READ_BACK_EVERY_VARIABLE: &str = "WRENWAY_HAL_READ_BACK_EVERY";

/// The period in `value` ([`READ_BACK_EVERY_VARIABLE`]'s), or the default when there is none or it
/// isn't a whole number of seconds above 0.
pub fn read_back_every(value: Option<&str>) -> Duration {
    match value.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(seconds) if seconds > 0 => Duration::from_secs(seconds),
        _ => READ_BACK_EVERY,
    }
}

/// An area a drift is reported in: a hook's name, or `standing` for the HAL's standing rules (the
/// resolver).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Area {
    Networks,
    Dhcp,
    Standing,
    Reachability,
    InternetOff,
    RateLimits,
    Radius,
}

impl Area {
    pub fn as_str(self) -> &'static str {
        match self {
            Area::Networks => "networks",
            Area::Dhcp => "dhcp",
            Area::Standing => "standing",
            Area::Reachability => "reachability",
            Area::InternetOff => "internet_off",
            Area::RateLimits => "rate_limits",
            Area::Radius => "radius",
        }
    }
}

impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What the HAL converges and reads back, one part per tool, each converged and read back on its
/// own. A difference in the firewall belongs to the area that rendered its set (each rendered set
/// names its [`Area`]), and one in its rules, chains or tables to the reachability area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The routing rules, the bridge, networkd's links and files: the networks area.
    Networks,
    /// dnsmasq's file and unit: the DHCP area.
    Dhcp,
    /// The nftables ruleset, which the reachability, internet off and rate limits areas share.
    Firewall,
    /// The HTBs: the rate limits area.
    Shaping,
    /// Unbound's file, unit, forwarders and local data: a standing rule.
    Resolver,
    /// FreeRADIUS's files and unit: the RADIUS area.
    Radius,
}

impl Part {
    /// Every part, in the order the HAL converges them: the networks first, which the others are
    /// on, and the resolver last, once the HAL knows the WAN lease's DNS servers.
    pub const ALL: [Part; 6] =
        [Part::Networks, Part::Dhcp, Part::Firewall, Part::Shaping, Part::Resolver, Part::Radius];

    /// What it is, for the log.
    pub fn what(self) -> &'static str {
        match self {
            Part::Networks => "the networks area",
            Part::Dhcp => "the DHCP server",
            Part::Firewall => "the firewall",
            Part::Shaping => "the rate limits",
            Part::Resolver => "the resolver",
            Part::Radius => "the RADIUS server",
        }
    }
}

/// What the HAL reads back, by the tool that holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scope {
    /// The routing rules, the bridge, networkd's links and files.
    pub networks: bool,
    /// dnsmasq's file and unit.
    pub dhcp: bool,
    /// Unbound's file, unit, forwarders and local data.
    pub resolver: bool,
    /// The nftables ruleset.
    pub firewall: bool,
    /// The HTBs.
    pub shaping: bool,
    /// FreeRADIUS's files and unit.
    pub radius: bool,
}

impl Scope {
    /// Everything: the timer's.
    pub const ALL: Scope =
        Scope { networks: true, dhcp: true, resolver: true, firewall: true, shaping: true, radius: true };
    /// A change to the ruleset's.
    pub const FIREWALL: Scope = Scope { firewall: true, ..Scope::NOTHING };
    /// A new link's.
    pub const NEW_LINK: Scope = Scope { networks: true, firewall: true, shaping: true, ..Scope::NOTHING };
    const NOTHING: Scope =
        Scope { networks: false, dhcp: false, resolver: false, firewall: false, shaping: false, radius: false };

    /// Whether it reads `part` back.
    pub fn covers(self, part: Part) -> bool {
        match part {
            Part::Networks => self.networks,
            Part::Dhcp => self.dhcp,
            Part::Firewall => self.firewall,
            Part::Shaping => self.shaping,
            Part::Resolver => self.resolver,
            Part::Radius => self.radius,
        }
    }

    fn and(self, other: Scope) -> Scope {
        Scope {
            networks: self.networks || other.networks,
            dhcp: self.dhcp || other.dhcp,
            resolver: self.resolver || other.resolver,
            firewall: self.firewall || other.firewall,
            shaping: self.shaping || other.shaping,
            radius: self.radius || other.radius,
        }
    }
}

/// A change to the ruleset, as the kernel reports it: the process behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub pid: u32,
    pub process: String,
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "process {} ({})", self.pid, self.process)
    }
}

/// What woke the drift loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The ruleset changed, by this process when the kernel said.
    Nftables(Option<Change>),
    /// A link appeared, by its name.
    NewLink(String),
}

/// The events waiting for quiet, and what they call for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pending {
    scope: Option<Scope>,
    /// The last change to the ruleset whose process the kernel named.
    by: Option<Change>,
    quiet_from: Option<Instant>,
}

impl Pending {
    /// `event` came at `now`: it calls for its readback, [`QUIET`] after the last event.
    pub fn add(&mut self, event: Event, now: Instant) {
        let scope = match event {
            Event::Nftables(change) => {
                self.by = change.or(self.by.take());
                Scope::FIREWALL
            }
            Event::NewLink(_) => Scope::NEW_LINK,
        };
        self.scope = Some(self.scope.map_or(scope, |s| s.and(scope)));
        self.quiet_from = Some(now + QUIET);
    }

    /// When the readback is due, if one is.
    pub fn due(&self) -> Option<Instant> {
        self.quiet_from
    }

    /// What to read back now, and who changed the ruleset last; the events are then dealt with.
    pub fn take(&mut self) -> (Scope, Option<Change>) {
        let taken = (self.scope.unwrap_or_default(), self.by.take());
        *self = Pending::default();
        taken
    }
}

/// The netlink message type of a new generation of the ruleset: `NFNL_SUBSYS_NFTABLES << 8 |
/// NFT_MSG_NEWGEN`. Every committed change ends with one.
const NEWGEN: u16 = (10 << 8) | 15;
/// Its attributes: `NFTA_GEN_PROC_PID` and `NFTA_GEN_PROC_NAME`.
const GEN_PROC_PID: u16 = 2;
const GEN_PROC_NAME: u16 = 3;

/// The changes to the ruleset in one datagram of the `NFNLGRP_NFTABLES` group: one per new
/// generation, with the process the kernel names. Every other message is skipped.
pub fn changes(datagram: &[u8]) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut rest = datagram;
    // nlmsghdr: length (u32), type (u16), flags (u16), sequence (u32), port (u32), all native.
    while rest.len() >= 16 {
        let length = u32::from_ne_bytes(rest[0..4].try_into().expect("4 bytes")) as usize;
        if length < 16 || length > rest.len() {
            break;
        }
        let kind = u16::from_ne_bytes(rest[4..6].try_into().expect("2 bytes"));
        // After the header, nfgenmsg (4 bytes), then the attributes.
        if kind == NEWGEN && length >= 20 {
            let (mut pid, mut process) = (None, None);
            for (kind, value) in attributes(&rest[20..length]) {
                match kind {
                    GEN_PROC_PID if value.len() == 4 => {
                        pid = Some(u32::from_be_bytes(value.try_into().expect("4 bytes")));
                    }
                    GEN_PROC_NAME => {
                        let name = value.split(|b| *b == 0).next().unwrap_or_default();
                        process = Some(String::from_utf8_lossy(name).into_owned());
                    }
                    _ => {}
                }
            }
            if let (Some(pid), Some(process)) = (pid, process) {
                changes.push(Change { pid, process });
            }
        }
        rest = &rest[align(length).min(rest.len())..];
    }
    changes
}

/// The netlink attributes in `bytes`: each one's type (without its flags) and value.
fn attributes(mut bytes: &[u8]) -> Vec<(u16, &[u8])> {
    let mut attributes = Vec::new();
    while bytes.len() >= 4 {
        let length = usize::from(u16::from_ne_bytes([bytes[0], bytes[1]]));
        let kind = u16::from_ne_bytes([bytes[2], bytes[3]]) & 0x3fff;
        if length < 4 || length > bytes.len() {
            break;
        }
        attributes.push((kind, &bytes[4..length]));
        bytes = &bytes[align(length).min(bytes.len())..];
    }
    attributes
}

fn align(length: usize) -> usize {
    (length + 3) & !3
}

/// The links on the box, by index, to tell a new one from a change to one there already.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Links(BTreeSet<u32>);

impl Links {
    /// The links there now, as listed.
    pub fn listed(indexes: impl IntoIterator<Item = u32>) -> Self {
        Links(indexes.into_iter().collect())
    }

    /// The link `index` was reported, new or changed: whether it is new.
    pub fn reported(&mut self, index: u32) -> bool {
        self.0.insert(index)
    }

    /// The link `index` went away.
    pub fn gone(&mut self, index: u32) {
        self.0.remove(&index);
    }
}

/// Whether a unit in `state` (systemd's `ActiveState`) is on its way somewhere: started, stopped or
/// restarted by systemd itself, as after a crash. It is read back again next time.
pub fn unit_settling(state: &str) -> bool {
    matches!(state, "activating" | "deactivating" | "reloading" | "refreshing")
}

/// Whether networkd's `state` for a link is on its way to `configured`: it is read back again next
/// time.
pub fn link_settling(state: &str) -> bool {
    matches!(state, "pending" | "initialized" | "configuring")
}

/// What one readback found, by area: one drift each.
#[derive(Debug, Default)]
pub struct Found(BTreeMap<Area, Finding>);

#[derive(Debug)]
struct Finding {
    differences: Vec<String>,
    repaired: bool,
    in_the_ruleset: bool,
}

impl Found {
    /// `area` differed so, and converging it back worked or not. `in_the_ruleset` when it is the
    /// firewall that differed, whose last change the kernel named. An area found twice (the rate
    /// limits, in their HTBs and in the firewall's maps) is one drift, repaired when both were.
    pub fn add(&mut self, area: Area, differences: Vec<String>, repaired: bool, in_the_ruleset: bool) {
        let finding =
            self.0.entry(area).or_insert(Finding { differences: Vec::new(), repaired: true, in_the_ruleset: false });
        finding.differences.extend(differences);
        finding.repaired &= repaired;
        finding.in_the_ruleset |= in_the_ruleset;
    }

    /// One drift per area, `seen` then; the ruleset last changed `by` this process, if the kernel
    /// said.
    pub fn drifts(self, seen: Time, by: Option<&Change>) -> Vec<Drift> {
        self.0
            .into_iter()
            .map(|(area, finding)| Drift {
                area: area.as_str().into(),
                detail: detail(&finding.differences, by.filter(|_| finding.in_the_ruleset)),
                seen,
                repaired: finding.repaired,
            })
            .collect()
    }
}

/// The units the HAL runs its daemons in, and the `InvocationID` each ran as when the HAL last
/// looked: a new one means systemd started it again.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Invocations(BTreeMap<String, String>);

impl Invocations {
    /// `unit` runs as `id` now: whether it was started again since the HAL last looked. An empty
    /// `id` (the unit never ran) changes nothing.
    pub fn seen(&mut self, unit: &str, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        match self.0.insert(unit.into(), id.into()) {
            Some(before) => before != id,
            None => false,
        }
    }
}

/// A drift's detail, for the log: the differences in the HAL's words, and who changed the ruleset
/// last when the kernel said.
pub fn detail(differences: &[String], by: Option<&Change>) -> String {
    let mut detail = differences.join("; ");
    if let Some(by) = by {
        detail.push_str(&format!("; the ruleset was last changed by {by}"));
    }
    detail
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new generation, generation 7, as the kernel sends it to the group: by process `pid`, named
    /// `name`.
    fn newgen(pid: u32, name: &str) -> Vec<u8> {
        let mut attributes = Vec::new();
        let mut attribute = |kind: u16, value: &[u8]| {
            let length = 4 + value.len();
            attributes.extend_from_slice(&(length as u16).to_ne_bytes());
            attributes.extend_from_slice(&kind.to_ne_bytes());
            attributes.extend_from_slice(value);
            attributes.resize(align(attributes.len()), 0);
        };
        attribute(1, &7u32.to_be_bytes());
        attribute(GEN_PROC_PID, &pid.to_be_bytes());
        let mut name = name.as_bytes().to_vec();
        name.push(0);
        attribute(GEN_PROC_NAME, &name);
        // As the kernel numbers it: NFNL_SUBSYS_NFTABLES is 10, NFT_MSG_NEWGEN 15.
        message(0x0a0f, &attributes)
    }

    fn message(kind: u16, payload: &[u8]) -> Vec<u8> {
        let mut message = Vec::new();
        message.extend_from_slice(&((16 + 4 + payload.len()) as u32).to_ne_bytes());
        message.extend_from_slice(&kind.to_ne_bytes());
        message.extend_from_slice(&[0; 10]);
        message.extend_from_slice(&[2, 0, 0, 7]);
        message.extend_from_slice(payload);
        message.resize(align(message.len()), 0);
        message
    }

    #[test]
    fn each_new_generation_names_the_process_behind_it_and_other_messages_are_skipped() {
        let mut datagram = message((10 << 8) | 6, &[8, 0, 1, 0, 0, 0, 0, 1]);
        datagram.extend(newgen(4242, "nft"));
        datagram.extend(newgen(17, "wrenway-debian-h"));

        assert_eq!(
            changes(&datagram),
            [Change { pid: 4242, process: "nft".into() }, Change { pid: 17, process: "wrenway-debian-h".into() }]
        );
        assert_eq!(changes(&datagram[..10]), [], "a truncated datagram holds nothing");
    }

    #[test]
    fn events_wait_for_a_second_of_quiet_and_are_read_back_once() {
        let start = Instant::now();
        let mut pending = Pending::default();
        assert_eq!(pending.due(), None);

        pending.add(Event::Nftables(Some(Change { pid: 1, process: "nft".into() })), start);
        pending.add(Event::Nftables(None), start + Duration::from_millis(600));
        pending.add(Event::NewLink("wp2".into()), start + Duration::from_millis(900));

        assert_eq!(pending.due(), Some(start + Duration::from_millis(1900)));
        let (scope, by) = pending.take();
        assert_eq!(scope, Scope { networks: true, firewall: true, shaping: true, ..Scope::default() });
        assert_eq!(by, Some(Change { pid: 1, process: "nft".into() }), "the last process the kernel named");
        assert_eq!(pending, Pending::default());
    }

    #[test]
    fn a_link_is_new_once() {
        let mut links = Links::listed([1, 2]);

        assert!(!links.reported(2), "a change to a link there already");
        assert!(links.reported(5));
        assert!(!links.reported(5));
        links.gone(5);
        assert!(links.reported(5), "plugged in again");
    }

    #[test]
    fn a_scope_covers_the_parts_it_reads_back() {
        let covered = |scope: Scope| Part::ALL.into_iter().filter(|p| scope.covers(*p)).collect::<Vec<_>>();

        assert_eq!(covered(Scope::ALL), Part::ALL);
        assert_eq!(covered(Scope::FIREWALL), [Part::Firewall]);
        assert_eq!(covered(Scope::NEW_LINK), [Part::Networks, Part::Firewall, Part::Shaping]);
    }

    #[test]
    fn the_period_is_30_s_unless_the_environment_names_another() {
        assert_eq!(read_back_every(None), Duration::from_secs(30));
        assert_eq!(read_back_every(Some("2")), Duration::from_secs(2));
        assert_eq!(read_back_every(Some("0")), Duration::from_secs(30));
        assert_eq!(read_back_every(Some("soon")), Duration::from_secs(30));
    }

    #[test]
    fn one_drift_per_area_repaired_only_when_every_part_was_and_named_by_the_ruleset_only_when_it_differed() {
        let seen = Time("2030-01-01T10:00:00Z".parse().unwrap());
        let by = Change { pid: 4242, process: "nft".into() };
        let mut found = Found::default();
        found.add(Area::RateLimits, vec!["wp1: the class 1:100 is missing".into()], true, false);
        found.add(Area::RateLimits, vec!["inet wrenway throttled_up lacks 02:00:00:00:00:21".into()], false, true);
        found.add(Area::Networks, vec!["rule priority 900: lookup 250 isn't the HAL's".into()], true, false);

        let drifts = found.drifts(seen, Some(&by));

        assert_eq!(
            drifts,
            [
                Drift {
                    area: "networks".into(),
                    detail: "rule priority 900: lookup 250 isn't the HAL's".into(),
                    seen,
                    repaired: true
                },
                Drift {
                    area: "rate_limits".into(),
                    detail: "wp1: the class 1:100 is missing; inet wrenway throttled_up lacks 02:00:00:00:00:21; \
                             the ruleset was last changed by process 4242 (nft)"
                        .into(),
                    seen,
                    repaired: false
                },
            ]
        );
    }

    #[test]
    fn a_unit_started_again_has_a_new_invocation_id() {
        let mut invocations = Invocations::default();

        assert!(!invocations.seen("unbound.service", "a1"), "the first look");
        assert!(!invocations.seen("unbound.service", "a1"));
        assert!(!invocations.seen("unbound.service", ""), "not running: nothing to tell");
        assert!(invocations.seen("unbound.service", "b2"));
        assert!(!invocations.seen("wrenway-dnsmasq.service", "c3"), "each unit its own");
    }

    #[test]
    fn the_detail_says_what_differed_and_who_changed_the_ruleset() {
        let by = Change { pid: 4242, process: "nft".into() };

        assert_eq!(
            detail(&["bridge wrenway paused lacks 02:00:00:00:00:03".into()], Some(&by)),
            "bridge wrenway paused lacks 02:00:00:00:00:03; the ruleset was last changed by process 4242 (nft)"
        );
        assert_eq!(detail(&["a".into(), "b".into()], None), "a; b");
    }
}
