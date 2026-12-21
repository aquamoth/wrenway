//! Presence (pure): the neighbour table's entries on the LAN bridge in, `presence` out, and what
//! to ask of the kernel's neighbour table. The netlink edge ([`crate::neighbours`]) feeds it each
//! entry the kernel reports, and carries out what it says.
//!
//! - **Only a confirmed entry counts.** A device is online once one of its entries is
//!   `REACHABLE`: the kernel had an answer from it. `STALE`, `DELAY`, `PROBE` and `INCOMPLETE`
//!   prove nothing either way, so they keep what was known (an idle device can stay `STALE` for
//!   ever, and a sweep of the subnet leaves `INCOMPLETE` entries for addresses nobody holds).
//!   `FAILED`, or the entry gone, means no answer.
//! - **Managed entries.** Each entry that came from a device itself (it carries a hardware
//!   address) is made managed (`NTF_EXT_MANAGED`), so the kernel probes it again by itself: a
//!   silent phone that still answers turns `REACHABLE` again and stays online, and one that left
//!   turns `FAILED`. It is asked again whenever the kernel reports the entry unmanaged: an update
//!   made by hand drops the flag, as dnsmasq's does each time it puts a client in the ARP cache to
//!   unicast it an offer or an ack (`SIOCSARP`, `STALE`). Left unmanaged, the entry would never be
//!   probed again, and the device would count as answering there for good: a switch whose
//!   management moved onto a VLAN stayed reported at its old address, untagged (#199).
//! - **The last hardware address per interface and IP.** `FAILED` and `INCOMPLETE` carry none, so
//!   the one the entry had last tells whose it is.
//! - **A short grace period.** A device whose every entry failed is offline only after [`GRACE`],
//!   unless one turns `REACHABLE` again before that: one missed probe is no departure.
//! - **The address it answered at, and on which VLAN.** A device online is reported with the IPv4
//!   address of an entry that answered, so the core can tell a device with a fixed address, and the
//!   VLAN of the interface that entry is on (a VLAN's device, `lan.<id>`; none on the bridge), so
//!   the core can tell a switch whose management is on the Infrastructure network's VLAN from one
//!   still on the LAN untagged (#199). If the same address also answers on the VLAN whose subnet
//!   holds it, report that confirmed path. Keep the address while it still answers. Once it
//!   no longer does and another answers, the device is reported again, at that one. A device that
//!   answers only over IPv6 is online with no address and no VLAN.
//! - **A departed device's entries are forgotten**, deleted from the table, so the kernel doesn't
//!   probe them for ever. So is a failed entry of a device that isn't online.
//! - **Started again, it takes over what the HAL told** ([`Neighbours::told`]): each device told
//!   online is online until its grace period ends, and stays only if one of its entries answers. A
//!   device that left while presence was down is offline then, as any device that leaves (#284).

use std::{
    collections::{BTreeMap, BTreeSet, btree_map},
    net::{IpAddr, Ipv4Addr},
    time::{Duration, Instant},
};

use wrenway_hal::Presence;

use crate::host_routes::VlanDevice;

/// How long a device whose every entry failed is still counted online.
pub const GRACE: Duration = Duration::from_secs(15);

/// What [`GRACE`] is called in the HAL's environment, in seconds, where the behaviour suite sets it
/// shorter so presence tests don't wait a minute each. The image never sets it.
pub const GRACE_VARIABLE: &str = "WRENWAY_HAL_PRESENCE_GRACE";

/// How long an entry on the LAN bridge stays `REACHABLE` after an answer, on average (the kernel
/// picks from half to one and a half times it). The kernel's default is 30 s; with it a device
/// that left could still count for most of a minute before its managed entry is probed again.
pub const REACHABLE_FOR_MS: u32 = 10_000;

/// What [`REACHABLE_FOR_MS`] is called in the HAL's environment, in milliseconds, for the behaviour
/// suite. The image never sets it.
pub const REACHABLE_FOR_MS_VARIABLE: &str = "WRENWAY_HAL_REACHABLE_MS";

/// The grace period in `value` ([`GRACE_VARIABLE`]'s), or [`GRACE`] when unset or not a positive
/// whole number of seconds.
pub fn grace(value: Option<&str>) -> Duration {
    match value.and_then(|v| v.trim().parse::<u64>().ok()) {
        Some(seconds) if seconds > 0 => Duration::from_secs(seconds),
        _ => GRACE,
    }
}

/// The reachable time in `value` ([`REACHABLE_FOR_MS_VARIABLE`]'s), or [`REACHABLE_FOR_MS`] when
/// unset or not a positive whole number of milliseconds.
pub fn reachable_for_ms(value: Option<&str>) -> u32 {
    match value.and_then(|v| v.trim().parse::<u32>().ok()) {
        Some(ms) if ms > 0 => ms,
        _ => REACHABLE_FOR_MS,
    }
}

/// What one entry's state says about the device behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// `REACHABLE`: the device answered.
    Confirmed,
    /// `FAILED`: the device didn't answer.
    Failed,
    /// `STALE`, `DELAY`, `PROBE`, `INCOMPLETE` or none yet: proves nothing.
    Unproven,
    /// `NOARP` or `PERMANENT`: set by hand or for an interface without ARP, never probed. Not a device.
    Fixed,
}

impl State {
    /// The state of an entry by the kernel's `NUD_*` bits.
    pub fn from_nud(nud: u16) -> State {
        const REACHABLE: u16 = 0x02;
        const FAILED: u16 = 0x20;
        const NOARP: u16 = 0x40;
        const PERMANENT: u16 = 0x80;
        if nud & (NOARP | PERMANENT) != 0 {
            State::Fixed
        } else if nud & REACHABLE != 0 {
            State::Confirmed
        } else if nud & FAILED != 0 {
            State::Failed
        } else {
            State::Unproven
        }
    }
}

/// A hardware address as the contract writes it, lowercase and colon-separated, from its six bytes.
/// Anything but six bytes (none, or another link type's) is none.
pub fn hardware_address(bytes: &[u8]) -> Option<String> {
    (bytes.len() == 6 && bytes.iter().any(|b| *b != 0))
        .then(|| bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":"))
}

/// An entry of the neighbour table, as the kernel reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The interface's index.
    pub interface: u32,
    /// The VLAN of that interface, when it is a VLAN's device (`lan.<id>`); none on the bridge.
    pub vlan: Option<VlanDevice>,
    pub ip: IpAddr,
    pub state: State,
    /// The device's hardware address, when the entry carries one.
    pub hardware_address: Option<String>,
    /// Whether it is managed already.
    pub managed: bool,
}

/// An entry by its interface and IP address.
pub type Key = (u32, IpAddr);

/// What to do about what the table said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Tell the core.
    Report(Presence),
    /// Make this entry managed, so the kernel probes it by itself.
    Manage(Key),
    /// Delete this entry: its device left.
    Forget(Key),
}

/// The neighbour table as presence remembers it, and what it told the core.
#[derive(Debug)]
pub struct Neighbours {
    /// Each entry with a hardware address, by interface and IP.
    entries: BTreeMap<Key, Known>,
    /// The hardware addresses the core was told are online, each with the address it was told, and
    /// the VLAN it answered on there.
    online: BTreeMap<String, Option<(Ipv4Addr, Option<u16>)>>,
    /// Those of them whose every entry failed, with when they count as offline.
    leaving: BTreeMap<String, Instant>,
    /// How long a device whose every entry failed is still counted online ([`GRACE`] by default).
    grace: Duration,
}

impl Default for Neighbours {
    fn default() -> Self {
        Self::with_grace(GRACE)
    }
}

#[derive(Debug)]
struct Known {
    hardware_address: String,
    /// The VLAN of the interface the entry is on; none on the bridge.
    vlan: Option<VlanDevice>,
    /// Whether the device answered, as its last state that proved anything said.
    answers: bool,
}

impl Neighbours {
    /// A neighbour table with `grace` as its offline grace period.
    pub fn with_grace(grace: Duration) -> Self {
        Neighbours { entries: BTreeMap::new(), online: BTreeMap::new(), leaving: BTreeMap::new(), grace }
    }

    /// What the HAL told the core before presence started, `now`: each hardware address `told`
    /// online. Presence starts again after a panic while the HAL keeps what it told (#284); each one
    /// is online as told and counts as leaving, so it stays only if one of its entries answers
    /// within the grace period.
    pub fn told(&mut self, told: impl IntoIterator<Item = Presence>, now: Instant) {
        for presence in told.into_iter().filter(|p| p.online) {
            let at = presence.ip_address.as_deref().and_then(|a| a.parse().ok()).map(|ip| (ip, presence.vlan));
            self.online.insert(presence.hardware_address.clone(), at);
            self.leaving.entry(presence.hardware_address).or_insert(now + self.grace);
        }
    }

    /// The kernel reported `entry`, new or changed.
    pub fn seen(&mut self, entry: Entry, now: Instant) -> Vec<Action> {
        let mut actions = Vec::new();
        self.apply(entry, now, &mut actions);
        actions
    }

    /// The kernel deleted the entry for `key`.
    pub fn deleted(&mut self, key: Key, now: Instant) -> Vec<Action> {
        let mut actions = Vec::new();
        if let Some(known) = self.entries.remove(&key) {
            self.settle(&known.hardware_address, now, &mut actions);
        }
        actions
    }

    /// The whole table now, as a dump lists it: when presence starts, and again after the kernel
    /// dropped reports. An entry remembered and no longer listed is gone.
    pub fn dumped(&mut self, entries: Vec<Entry>, now: Instant) -> Vec<Action> {
        let listed: BTreeSet<Key> = entries.iter().map(|e| (e.interface, e.ip)).collect();
        let gone: Vec<Key> = self.entries.keys().filter(|k| !listed.contains(k)).copied().collect();
        let mut actions = Vec::new();
        for key in gone {
            actions.extend(self.deleted(key, now));
        }
        for entry in entries {
            self.apply(entry, now, &mut actions);
        }
        actions
    }

    /// When [`Self::tick`] has something to do next, if ever.
    pub fn next_tick(&self) -> Option<Instant> {
        self.leaving.values().min().copied()
    }

    /// Time passed: each device whose grace period ended by `now` is offline, and its entries are
    /// forgotten.
    pub fn tick(&mut self, now: Instant) -> Vec<Action> {
        let left: Vec<String> = self.leaving.iter().filter(|(_, at)| **at <= now).map(|(a, _)| a.clone()).collect();
        let mut actions = Vec::new();
        for hardware_address in left {
            self.leaving.remove(&hardware_address);
            self.online.remove(&hardware_address);
            let forgotten: Vec<Key> =
                self.entries.iter().filter(|(_, k)| k.hardware_address == hardware_address).map(|(k, _)| *k).collect();
            for key in forgotten {
                self.entries.remove(&key);
                actions.push(Action::Forget(key));
            }
            actions.push(Action::Report(Presence::offline(hardware_address)));
        }
        actions
    }

    fn apply(&mut self, entry: Entry, now: Instant, actions: &mut Vec<Action>) {
        if entry.state == State::Fixed {
            return;
        }
        let key = (entry.interface, entry.ip);
        // An entry the address moved to another device is that device's, from scratch.
        if let (Some(known), Some(now_there)) = (self.entries.get(&key), &entry.hardware_address)
            && known.hardware_address != *now_there
        {
            let before = known.hardware_address.clone();
            self.entries.remove(&key);
            self.settle(&before, now, actions);
        }
        let known = match self.entries.entry(key) {
            btree_map::Entry::Occupied(known) => known.into_mut(),
            btree_map::Entry::Vacant(new) => {
                let Some(hardware_address) = entry.hardware_address else {
                    // One the HAL made managed before it restarted, whose device left meanwhile.
                    if entry.managed && entry.state == State::Failed {
                        actions.push(Action::Forget(key));
                    }
                    // Else nothing ever came from a device here: an address that was only asked for.
                    return;
                };
                new.insert(Known { hardware_address, vlan: entry.vlan, answers: false })
            }
        };
        match entry.state {
            State::Confirmed => known.answers = true,
            State::Failed => known.answers = false,
            State::Unproven | State::Fixed => {}
        }
        let hardware_address = known.hardware_address.clone();
        // A device that isn't online gains nothing from its failed entry being probed again. (Whether
        // it is online doesn't change by an entry failing, only once its grace period ends.)
        let forget = entry.state == State::Failed && !self.online.contains_key(&hardware_address);
        // Asked again each time the kernel reports it unmanaged: an update made by hand drops the
        // flag, as dnsmasq's is each time it puts a client in the ARP cache to unicast it an offer or
        // an ack. Unmanaged, the entry is never probed again, so it stays as it was for ever, and a
        // device that answered there would count there for good (#199). Asking again when it is
        // managed already changes nothing, and the kernel reports nothing.
        if !forget && !entry.managed {
            actions.push(Action::Manage(key));
        }
        self.settle(&hardware_address, now, actions);
        if forget {
            self.entries.remove(&key);
            actions.push(Action::Forget(key));
        }
    }

    /// A bridge answer usually means the host route to a VLAN should go. Keep
    /// it while the same device still answers at that IP on its subnet's VLAN.
    pub fn also_tagged(&self, entry: &Entry) -> bool {
        let (None, State::Confirmed, IpAddr::V4(ip), Some(mac)) =
            (entry.vlan, entry.state, entry.ip, &entry.hardware_address)
        else {
            return false;
        };
        self.entries.iter().any(|((_, at), k)| {
            *at == entry.ip && k.answers && k.hardware_address == *mac && k.vlan.is_some_and(|v| v.holds(ip))
        })
    }

    /// Works out whether a device is online, at which address and on which VLAN.
    fn settle(&mut self, hardware_address: &str, now: Instant, actions: &mut Vec<Action>) {
        let answering: Vec<(Ipv4Addr, Option<VlanDevice>)> = self
            .entries
            .iter()
            .filter(|(_, k)| k.hardware_address == hardware_address && k.answers)
            .filter_map(|((_, ip), k)| match ip {
                IpAddr::V4(v4) => Some((*v4, k.vlan)),
                IpAddr::V6(_) => None,
            })
            .collect();
        let answers = self.entries.values().any(|k| k.hardware_address == hardware_address && k.answers);
        if answers {
            self.leaving.remove(hardware_address);
            let reported = self.online.get(hardware_address).copied();
            // Keep the address stable. A GS108T can keep answering untagged and
            // on other VLANs too. Prefer a confirmed reply on the VLAN for this
            // exact address, regardless of which neighbour entry arrived first.
            let previous = reported.flatten();
            let address = answering
                .iter()
                .min_by_key(|(ip, vlan)| {
                    let path = (*ip, vlan.map(|v| v.id));
                    (
                        previous.is_none_or(|(old, _)| old != *ip),
                        !vlan.is_some_and(|v| v.holds(*ip)),
                        previous != Some(path),
                        vlan.is_some(),
                    )
                })
                .map(|(ip, vlan)| (*ip, vlan.map(|v| v.id)));
            if reported != Some(address) {
                self.online.insert(hardware_address.to_string(), address);
                let (ip_address, vlan) = (address.map(|(a, _)| a.to_string()), address.and_then(|(_, vlan)| vlan));
                actions.push(Action::Report(Presence::online(hardware_address, ip_address).on_vlan(vlan)));
            }
        } else if self.online.contains_key(hardware_address) && !self.leaving.contains_key(hardware_address) {
            self.leaving.insert(hardware_address.to_string(), now + self.grace);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAN: u32 = 7;
    const TABLET: &str = "02:00:00:00:00:01";
    const PHONE: &str = "02:00:00:00:00:02";

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([192, 168, 37, last])
    }

    fn entry(last: u8, state: State, hardware_address: Option<&str>) -> Entry {
        Entry {
            interface: LAN,
            vlan: None,
            ip: ip(last),
            state,
            hardware_address: hardware_address.map(String::from),
            managed: true,
        }
    }

    fn online(hardware_address: &str, last: u8) -> Action {
        Action::Report(Presence::online(hardware_address, Some(ip(last).to_string())))
    }

    fn offline(hardware_address: &str) -> Action {
        Action::Report(Presence::offline(hardware_address))
    }

    fn reports(actions: Vec<Action>) -> Vec<Action> {
        actions.into_iter().filter(|a| matches!(a, Action::Report(_))).collect()
    }

    #[test]
    fn the_kernels_states_say_answered_failed_or_nothing() {
        assert_eq!(State::from_nud(0x02), State::Confirmed, "REACHABLE");
        assert_eq!(State::from_nud(0x20), State::Failed, "FAILED");
        for unproven in [0x00, 0x01, 0x04, 0x08, 0x10] {
            assert_eq!(State::from_nud(unproven), State::Unproven, "{unproven:#x}");
        }
        assert_eq!(State::from_nud(0x40), State::Fixed, "NOARP");
        assert_eq!(State::from_nud(0x80), State::Fixed, "PERMANENT");
    }

    #[test]
    fn a_hardware_address_is_six_bytes_written_lowercase() {
        assert_eq!(hardware_address(&[0x02, 0, 0, 0, 0, 0x0a]), Some("02:00:00:00:00:0a".into()));
        assert_eq!(hardware_address(&[]), None);
        assert_eq!(hardware_address(&[0; 6]), None);
    }

    #[test]
    fn a_device_is_online_once_one_of_its_entries_is_reachable_and_is_told_once() {
        let mut table = Neighbours::default();
        let now = Instant::now();

        let stale = table.seen(entry(10, State::Unproven, Some(TABLET)), now);
        let reachable = table.seen(entry(10, State::Confirmed, Some(TABLET)), now);
        let again = table.seen(entry(10, State::Confirmed, Some(TABLET)), now);

        assert_eq!(stale, [], "STALE proves nothing");
        assert_eq!(reachable, [online(TABLET, 10)]);
        assert_eq!(again, []);
    }

    #[test]
    fn an_entry_from_a_device_is_made_managed_while_the_kernel_reports_it_unmanaged_and_one_only_asked_for_is_left_alone()
     {
        let mut table = Neighbours::default();
        let now = Instant::now();
        let unmanaged = |last, state, hardware_address: Option<&str>| Entry {
            managed: false,
            ..entry(last, state, hardware_address)
        };

        let from_the_tablet = table.seen(unmanaged(10, State::Unproven, Some(TABLET)), now);
        let managed = table.seen(entry(10, State::Unproven, Some(TABLET)), now);
        let asked_for = table.seen(unmanaged(99, State::Unproven, None), now);
        let nobody_there = table.seen(unmanaged(99, State::Failed, None), now);

        assert_eq!(from_the_tablet, [Action::Manage((LAN, ip(10)))]);
        assert_eq!(managed, [], "managed now");
        assert_eq!((asked_for, nobody_there), (vec![], vec![]), "a sweep's address is no device");
    }

    #[test]
    fn a_device_whose_entries_failed_is_offline_after_the_grace_period_and_its_entries_forgotten() {
        let mut table = Neighbours::default();
        let start = Instant::now();
        table.seen(entry(10, State::Confirmed, Some(TABLET)), start);

        // FAILED carries no hardware address: the one the entry had tells whose it is.
        let failed = table.seen(entry(10, State::Failed, None), start);
        let before = table.tick(start + GRACE - Duration::from_millis(1));
        let after = table.tick(start + GRACE);

        assert_eq!((failed, before), (vec![], vec![]));
        assert_eq!(table.next_tick(), None);
        assert_eq!(after, [Action::Forget((LAN, ip(10))), offline(TABLET)]);
    }

    /// Presence starts again after a panic (#284) while the HAL keeps what it told the core: the
    /// tablet still answers, and the phone left meanwhile, its managed entry failed with no hardware
    /// address. The phone is offline within the grace period, like any device that leaves.
    #[test]
    fn presence_started_again_takes_over_who_was_told_online_and_one_that_left_meanwhile_goes_offline() {
        let mut table = Neighbours::default();
        let start = Instant::now();
        let told =
            [Presence::online(TABLET, Some(ip(10).to_string())), Presence::online(PHONE, Some(ip(11).to_string()))];

        table.told(told, start);
        let listed =
            table.dumped(vec![entry(10, State::Confirmed, Some(TABLET)), entry(11, State::Failed, None)], start);
        let within = table.tick(start + GRACE - Duration::from_millis(1));
        let after = table.tick(start + GRACE);

        assert_eq!(listed, [Action::Forget((LAN, ip(11)))], "the tablet as told; the phone's entry left over");
        assert_eq!(within, []);
        assert_eq!(after, [offline(PHONE)]);
        assert_eq!(table.next_tick(), None, "the tablet stays");
    }

    #[test]
    fn an_answer_within_the_grace_period_keeps_a_device_online() {
        let mut table = Neighbours::default();
        let start = Instant::now();
        table.seen(entry(10, State::Confirmed, Some(TABLET)), start);
        table.seen(entry(10, State::Failed, None), start);

        let probed_again = table.seen(entry(10, State::Unproven, None), start + Duration::from_secs(5));
        let answered = table.seen(entry(10, State::Confirmed, Some(TABLET)), start + Duration::from_secs(6));

        assert_eq!((probed_again, answered), (vec![], vec![]));
        assert_eq!(table.next_tick(), None);
        assert_eq!(table.tick(start + GRACE * 2), []);
    }

    #[test]
    fn a_device_is_online_while_any_of_its_entries_answers() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        table.seen(entry(10, State::Confirmed, Some(TABLET)), now);
        table.seen(entry(11, State::Confirmed, Some(TABLET)), now);

        table.seen(entry(10, State::Failed, None), now);

        assert_eq!(table.next_tick(), None);
    }

    #[test]
    fn a_deleted_entry_counts_as_no_answer() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        table.seen(entry(10, State::Confirmed, Some(TABLET)), now);

        table.deleted((LAN, ip(10)), now);

        assert_eq!(table.tick(now + GRACE), [offline(TABLET)]);
    }

    #[test]
    fn a_failed_entry_of_a_device_that_isnt_online_is_forgotten_at_once() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        table.seen(entry(10, State::Unproven, Some(TABLET)), now);

        let failed = table.seen(entry(10, State::Failed, None), now);

        assert_eq!(failed, [Action::Forget((LAN, ip(10)))]);
        assert_eq!(table.next_tick(), None);
    }

    #[test]
    fn a_managed_entry_that_failed_before_the_hal_started_is_forgotten() {
        let mut table = Neighbours::default();

        let dumped = table.dumped(vec![entry(10, State::Failed, None)], Instant::now());

        assert_eq!(dumped, [Action::Forget((LAN, ip(10)))]);
    }

    #[test]
    fn an_address_that_moved_to_another_device_is_the_new_ones() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        table.seen(entry(10, State::Confirmed, Some(TABLET)), now);

        let moved = table.seen(entry(10, State::Confirmed, Some(PHONE)), now);

        assert_eq!(moved, [online(PHONE, 10)]);
        assert_eq!(table.tick(now + GRACE), [offline(TABLET)]);
    }

    #[test]
    fn a_dump_tells_whats_reachable_and_counts_an_entry_no_longer_listed_as_gone() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        table.seen(entry(10, State::Confirmed, Some(TABLET)), now);

        let dumped = table.dumped(vec![entry(11, State::Confirmed, Some(PHONE))], now);

        assert_eq!(reports(dumped), [online(PHONE, 11)]);
        assert_eq!(table.tick(now + GRACE), [offline(TABLET)]);
    }

    #[test]
    fn a_device_is_reported_at_the_address_it_answered_at_and_again_once_that_one_no_longer_answers() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        table.seen(entry(10, State::Confirmed, Some(TABLET)), now);

        let another_too = table.seen(entry(11, State::Confirmed, Some(TABLET)), now);
        let first_fails = table.seen(entry(10, State::Failed, None), now);
        let back_at_the_first = table.seen(entry(10, State::Confirmed, Some(TABLET)), now);

        assert_eq!(another_too, [], "it still answers where it was reported");
        assert_eq!(first_fails, [online(TABLET, 11)]);
        assert_eq!(back_at_the_first, [], "it still answers at 11");
    }

    #[test]
    fn a_device_that_answers_only_over_ipv6_is_online_with_no_address_until_ipv4_answers() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        let link_local = Entry { ip: "fe80::1".parse().unwrap(), ..entry(10, State::Confirmed, Some(TABLET)) };

        let over_ipv6 = table.seen(link_local, now);
        let over_ipv4 = table.seen(entry(10, State::Confirmed, Some(TABLET)), now);

        assert_eq!(over_ipv6, [Action::Report(Presence::online(TABLET, None))]);
        assert_eq!(over_ipv4, [online(TABLET, 10)]);
    }

    #[test]
    fn a_device_is_reported_on_the_vlan_it_answers_on_and_again_once_it_answers_only_on_another() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        let on_vlan_99 = |state, hardware_address: Option<&str>| Entry {
            interface: LAN_99,
            vlan: Some(INFRA),
            ..entry(10, state, hardware_address)
        };
        table.seen(entry(10, State::Confirmed, Some(TABLET)), now);

        let also_on_99 = table.seen(on_vlan_99(State::Confirmed, Some(TABLET)), now);
        let bridge_fails = table.seen(entry(10, State::Failed, None), now);
        let back_on_the_bridge = table.seen(entry(10, State::Confirmed, Some(TABLET)), now);
        let vlan_fails = table.seen(on_vlan_99(State::Failed, None), now);

        let on_99 = Action::Report(Presence::online(TABLET, Some(ip(10).to_string())).on_vlan(Some(99)));
        assert_eq!(also_on_99, [], "it still answers untagged, where it was reported");
        assert_eq!(bridge_fails, [on_99], "its management moved onto VLAN 99");
        assert_eq!(back_on_the_bridge, [], "it still answers on VLAN 99");
        assert_eq!(vlan_fails, [online(TABLET, 10)], "on the LAN untagged again");
    }

    /// The switch's management interface, and the bridge's and VLAN 99's devices, for the sequences
    /// below: the kernel's reports as a real box had them when the owner moved a switch's management
    /// from the LAN untagged onto the Infrastructure network's VLAN (#199).
    const SWITCH: &str = "02:00:00:00:00:21";
    const LAN_99: u32 = 8;

    const INFRA: VlanDevice = VlanDevice { index: LAN_99, id: 99, address: Ipv4Addr::new(192, 168, 61, 1), prefix: 24 };

    /// An address in the Infrastructure network's subnet, which the bridge carries untagged too.
    fn infra(last: u8) -> IpAddr {
        IpAddr::from([192, 168, 61, last])
    }

    /// An entry from the switch on `interface` (the bridge, or VLAN 99's device) for `ip`: `FAILED`
    /// and `INCOMPLETE` carry no hardware address, the other states carry the one it had.
    fn switch(interface: u32, ip: IpAddr, state: State, managed: bool) -> Entry {
        let hardware_address = (state != State::Failed).then(|| SWITCH.to_string());
        let vlan = (interface == LAN_99).then_some(INFRA);
        Entry { interface, vlan, ip, state, hardware_address, managed }
    }

    /// dnsmasq unicasts an offer or an ack to a client without an address by putting its hardware
    /// address in the ARP cache itself (`SIOCSARP`): an update made by hand, so the kernel makes
    /// the entry `STALE` and drops its managed flag.
    fn injected(interface: u32, ip: IpAddr) -> Entry {
        switch(interface, ip, State::Unproven, false)
    }

    fn reported(ip: IpAddr, vlan: Option<u16>) -> Action {
        Action::Report(Presence::online(SWITCH, Some(ip.to_string())).on_vlan(vlan))
    }

    /// The switch untagged at `ip` on the bridge, as dnsmasq leases it and the kernel probes it.
    fn untagged_at(table: &mut Neighbours, ip: IpAddr, now: Instant) {
        assert_eq!(table.seen(injected(LAN, ip), now), [Action::Manage((LAN, ip))]);
        table.seen(switch(LAN, ip, State::Unproven, true), now);
        table.seen(switch(LAN, ip, State::Confirmed, true), now);
    }

    #[test]
    fn a_switch_that_keeps_answering_untagged_is_also_confirmed_on_its_subnets_vlan() {
        let now = Instant::now();
        let mut table = Neighbours::default();
        let address = infra(21);
        untagged_at(&mut table, address, now);
        // A GS108T sends DHCP on all its trunks. An offer alone proves nothing.
        let stale = switch(LAN_99, address, State::Unproven, true);
        let bridge = switch(LAN, address, State::Confirmed, true);
        assert_eq!(table.seen(stale.clone(), now), []);
        let elsewhere = Entry {
            interface: 9,
            vlan: Some(VlanDevice { index: 9, id: 10, address: Ipv4Addr::new(192, 168, 37, 1), prefix: 24 }),
            ..switch(LAN_99, address, State::Confirmed, true)
        };
        assert_eq!(table.seen(elsewhere, now), []);
        assert!(!table.also_tagged(&bridge));
        let tagged = switch(LAN_99, address, State::Confirmed, true);
        assert_eq!(table.seen(tagged, now), [reported(address, Some(99))]);
        assert!(table.also_tagged(&bridge));
        assert!(!table.also_tagged(&Entry { hardware_address: Some(PHONE.into()), ..bridge.clone() }));
        assert_eq!(table.seen(bridge.clone(), now), []);
        assert_eq!(table.seen(stale, now), []);
        assert_eq!(table.deleted((LAN_99, address), now), [reported(address, None)]);
        assert!(!table.also_tagged(&bridge));
    }

    #[test]
    fn an_entry_the_kernel_reports_unmanaged_again_is_made_managed_again() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        untagged_at(&mut table, ip(21), now);

        // The switch asks for its address again from scratch, as when its settings change.
        let injected_again = table.seen(injected(LAN, ip(21)), now);
        let managed_again = table.seen(switch(LAN, ip(21), State::Unproven, true), now);

        assert_eq!(injected_again, [Action::Manage((LAN, ip(21)))], "else the kernel never probes it again");
        assert_eq!(managed_again, []);
    }

    #[test]
    fn a_switch_whose_management_moves_from_the_lan_untagged_onto_vlan_99_is_reported_on_it_and_untagged_again_once_back()
     {
        let mut table = Neighbours::default();
        let now = Instant::now();
        untagged_at(&mut table, ip(21), now);

        // Trusted, it asks again and is served from the Infrastructure subnet, still untagged: dnsmasq
        // puts it in the ARP cache at its old address (it asked for that one) and then at its new.
        assert_eq!(table.seen(injected(LAN, ip(21)), now), [Action::Manage((LAN, ip(21)))]);
        table.seen(switch(LAN, ip(21), State::Unproven, true), now);
        assert_eq!(table.seen(injected(LAN, infra(21)), now), [Action::Manage((LAN, infra(21)))]);
        table.seen(switch(LAN, infra(21), State::Unproven, true), now);
        assert_eq!(table.seen(switch(LAN, infra(21), State::Confirmed, true), now), [], "still at its old address");
        // The kernel probes the old one, which nobody holds now.
        assert_eq!(table.seen(switch(LAN, ip(21), State::Unproven, true), now), [], "PROBE");
        let old_one_fails = table.seen(switch(LAN, ip(21), State::Failed, true), now);
        assert_eq!(old_one_fails, [reported(infra(21), None)]);

        // Its management moves onto VLAN 99: dnsmasq serves it on lan.99 and the kernel confirms it
        // there, while the bridge's entry still answers until its next probe.
        assert_eq!(table.seen(injected(LAN_99, infra(21)), now), [Action::Manage((LAN_99, infra(21)))]);
        table.seen(switch(LAN_99, infra(21), State::Unproven, true), now);
        assert_eq!(table.seen(switch(LAN_99, infra(21), State::Confirmed, true), now), [reported(infra(21), Some(99))]);
        for (state, what) in [(State::Unproven, "STALE"), (State::Unproven, "PROBE")] {
            assert_eq!(table.seen(switch(LAN, infra(21), state, true), now), [], "{what}");
        }
        let bridge_fails = table.seen(switch(LAN, infra(21), State::Failed, true), now);
        assert_eq!(bridge_fails, [], "already reported on lan.99");
        // The kernel probes the bridge's entry again by itself, and it fails again.
        assert_eq!(table.seen(switch(LAN, infra(21), State::Failed, true), now), []);
        assert_eq!(table.next_tick(), None, "online all along");

        // Reset, the switch is back on the LAN untagged.
        assert_eq!(table.seen(switch(LAN, infra(21), State::Confirmed, true), now), [], "it still answers on 99");
        table.seen(switch(LAN_99, infra(21), State::Unproven, true), now);
        let vlan_fails = table.seen(switch(LAN_99, infra(21), State::Failed, true), now);
        assert_eq!(vlan_fails, [reported(infra(21), None)]);
    }

    #[test]
    fn a_dump_after_an_overrun_makes_an_entry_the_kernel_reports_unmanaged_managed_again() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        untagged_at(&mut table, ip(21), now);

        // The report of dnsmasq's injection was among those the kernel dropped.
        let dumped = table.dumped(vec![injected(LAN, ip(21))], now);

        assert_eq!(dumped, [Action::Manage((LAN, ip(21)))]);
    }

    #[test]
    fn a_switch_is_reported_on_vlan_99_whichever_comes_first_the_bridge_failing_or_going_or_vlan_99_answering() {
        let now = Instant::now();
        let on_the_bridge = || {
            let mut table = Neighbours::default();
            untagged_at(&mut table, infra(21), now);
            table.seen(injected(LAN_99, infra(21)), now);
            table
        };

        // The bridge's entry fails before lan.99's is confirmed: in grace meanwhile.
        let mut table = on_the_bridge();
        assert_eq!(table.seen(switch(LAN, infra(21), State::Failed, true), now), []);
        assert!(table.next_tick().is_some(), "leaving");
        let answers_on_99 = table.seen(switch(LAN_99, infra(21), State::Confirmed, true), now);
        assert_eq!(answers_on_99, [reported(infra(21), Some(99))]);
        assert_eq!(table.next_tick(), None);

        // The kernel deletes the bridge's entry instead (DelNeighbour), after lan.99's answered.
        let mut table = on_the_bridge();
        assert_eq!(table.seen(switch(LAN_99, infra(21), State::Confirmed, true), now), [reported(infra(21), Some(99))]);
        assert_eq!(table.deleted((LAN, infra(21)), now), []);
    }

    #[test]
    fn an_entry_set_by_hand_is_no_device() {
        let mut table = Neighbours::default();

        let fixed = table.seen(entry(10, State::Fixed, Some(TABLET)), Instant::now());

        assert_eq!(fixed, []);
    }

    #[test]
    fn grace_and_reachable_time_keep_their_defaults_unless_the_environment_names_others() {
        assert_eq!(grace(None), GRACE);
        assert_eq!(grace(Some("3")), Duration::from_secs(3));
        assert_eq!(grace(Some("0")), GRACE);
        assert_eq!(grace(Some("soon")), GRACE);
        assert_eq!(reachable_for_ms(None), REACHABLE_FOR_MS);
        assert_eq!(reachable_for_ms(Some("2000")), 2000);
        assert_eq!(reachable_for_ms(Some("0")), REACHABLE_FOR_MS);
        assert_eq!(reachable_for_ms(Some("fast")), REACHABLE_FOR_MS);
    }
}
