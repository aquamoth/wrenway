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
//!   turns `FAILED`.
//! - **The last hardware address per interface and IP.** `FAILED` and `INCOMPLETE` carry none, so
//!   the one the entry had last tells whose it is.
//! - **A short grace period.** A device whose every entry failed is offline only after [`GRACE`],
//!   unless one turns `REACHABLE` again before that: one missed probe is no departure.
//! - **The address it answered at, and on which VLAN.** A device online is reported with the IPv4
//!   address of an entry that answered, so the core can tell a device with a fixed address, and the
//!   VLAN of the interface that entry is on (a VLAN's device, `lan.<id>`; none on the bridge), so
//!   the core can tell a switch whose management is on the Infrastructure network's VLAN from one
//!   still on the LAN untagged (#199). It keeps that address while the entry still answers; once it
//!   no longer does and another answers, the device is reported again, at that one. A device that
//!   answers only over IPv6 is online with no address and no VLAN.
//! - **A departed device's entries are forgotten**, deleted from the table, so the kernel doesn't
//!   probe them for ever. So is a failed entry of a device that isn't online.

use std::{
    collections::{BTreeMap, BTreeSet, btree_map},
    net::{IpAddr, Ipv4Addr},
    time::{Duration, Instant},
};

use wrenway_hal::Presence;

/// How long a device whose every entry failed is still counted online.
pub const GRACE: Duration = Duration::from_secs(15);

/// How long an entry on the LAN bridge stays `REACHABLE` after an answer, on average (the kernel
/// picks from half to one and a half times it). The kernel's default is 30 s; with it a device
/// that left could still count for most of a minute before its managed entry is probed again.
pub const REACHABLE_FOR_MS: u32 = 10_000;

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
    pub vlan: Option<u16>,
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
#[derive(Debug, Default)]
pub struct Neighbours {
    /// Each entry with a hardware address, by interface and IP.
    entries: BTreeMap<Key, Known>,
    /// The hardware addresses the core was told are online, each with the address it was told, and
    /// the VLAN it answered on there.
    online: BTreeMap<String, Option<(Ipv4Addr, Option<u16>)>>,
    /// Those of them whose every entry failed, with when they count as offline.
    leaving: BTreeMap<String, Instant>,
}

#[derive(Debug)]
struct Known {
    hardware_address: String,
    /// The VLAN of the interface the entry is on; none on the bridge.
    vlan: Option<u16>,
    /// Whether the device answered, as its last state that proved anything said.
    answers: bool,
    /// Whether it is managed, or was asked to be.
    managed: bool,
}

impl Neighbours {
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
                new.insert(Known { hardware_address, vlan: entry.vlan, answers: false, managed: false })
            }
        };
        match entry.state {
            State::Confirmed => known.answers = true,
            State::Failed => known.answers = false,
            State::Unproven | State::Fixed => {}
        }
        known.managed |= entry.managed;
        if !known.managed {
            known.managed = true;
            actions.push(Action::Manage(key));
        }
        let hardware_address = known.hardware_address.clone();
        let failed = entry.state == State::Failed;
        self.settle(&hardware_address, now, actions);
        // A device that isn't online gains nothing from its failed entry being probed again.
        if failed && !self.online.contains_key(&hardware_address) {
            self.entries.remove(&key);
            actions.push(Action::Forget(key));
        }
    }

    /// Works out whether `hardware_address` is online after a change to one of its entries, and at
    /// which address and on which VLAN: the one it was reported at while that still answers, else
    /// the first IPv4 address that does.
    fn settle(&mut self, hardware_address: &str, now: Instant, actions: &mut Vec<Action>) {
        let answering: Vec<(Ipv4Addr, Option<u16>)> = self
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
            let address = match reported {
                Some(Some(kept)) if answering.contains(&kept) => Some(kept),
                _ => answering.first().copied(),
            };
            if reported != Some(address) {
                self.online.insert(hardware_address.to_string(), address);
                let (ip_address, vlan) = (address.map(|(a, _)| a.to_string()), address.and_then(|(_, vlan)| vlan));
                actions.push(Action::Report(Presence::online(hardware_address, ip_address).on_vlan(vlan)));
            }
        } else if self.online.contains_key(hardware_address) && !self.leaving.contains_key(hardware_address) {
            self.leaving.insert(hardware_address.to_string(), now + GRACE);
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
    fn an_entry_from_a_device_is_made_managed_once_and_one_only_asked_for_is_left_alone() {
        let mut table = Neighbours::default();
        let now = Instant::now();
        let unmanaged = |last, state, hardware_address: Option<&str>| Entry {
            managed: false,
            ..entry(last, state, hardware_address)
        };

        let from_the_tablet = table.seen(unmanaged(10, State::Unproven, Some(TABLET)), now);
        let again = table.seen(unmanaged(10, State::Unproven, Some(TABLET)), now);
        let asked_for = table.seen(unmanaged(99, State::Unproven, None), now);
        let nobody_there = table.seen(unmanaged(99, State::Failed, None), now);

        assert_eq!(from_the_tablet, [Action::Manage((LAN, ip(10)))]);
        assert_eq!(again, [], "asked once");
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
        const LAN_99: u32 = 8;
        let on_vlan_99 = |state, hardware_address: Option<&str>| Entry {
            interface: LAN_99,
            vlan: Some(99),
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

    #[test]
    fn an_entry_set_by_hand_is_no_device() {
        let mut table = Neighbours::default();

        let fixed = table.seen(entry(10, State::Fixed, Some(TABLET)), Instant::now());

        assert_eq!(fixed, []);
    }
}
