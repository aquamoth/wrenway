use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use tokio::time::Instant;
use wrenway_hal::{DeviceCounters, MOBILE_FROM, PortCounters};

use super::{
    file::{Clock, Counted, File, Kept, Last, Line, Pending, Span},
    recent::{Recent, STRETCH, Sample},
    slots::{DAY, FIVE_MINUTES, HOUR, Slot, Speed, spread},
};
use crate::{
    resources::{Amount, PortBytes, PortsReading, TrafficReading},
    state::{GroupId, InfrastructureId},
    store::StoreError,
};

/// How long slots of 5 minutes are kept, in seconds.
const FIVE_MINUTES_KEPT: i64 = 3 * DAY;

/// How far the clock may drift from the time since the box booted between two readings before it counts
/// as a jump, in milliseconds.
const JUMP: i64 = 5_000;

/// Whose traffic to tell, as the tally counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whose {
    /// The whole home's, by access group; `groups` are those there are, in the order they are offered.
    Home { groups: Vec<GroupId> },
    /// An access group's.
    Group(GroupId),
    /// A device's: its hardware addresses, and when it was first seen (milliseconds since 1970).
    Device { addresses: Vec<String>, first_seen: i64 },
    /// One of the appliance's own ports'.
    Port(u32),
    /// What a way to the internet carried, by its id ([`Line::id`]).
    Line(String),
    /// A port's of another item of infrastructure.
    PortOf(InfrastructureId, u32),
}

/// What was carried between two readings of the counters, as the live topics tell it.
#[derive(Debug, Clone, PartialEq)]
pub struct Carried {
    /// When the later one was read, in seconds since 1970.
    pub at: f64,
    /// How long after the earlier one.
    pub seconds: f64,
    /// Each access group's, by its id, those that carried anything.
    pub groups: BTreeMap<String, Amount>,
    /// Each hardware address's, likewise.
    pub addresses: BTreeMap<String, Amount>,
    /// Every port of the appliance's.
    pub ports: Vec<PortBytes>,
}

/// What was carried since the last stretch of about 10 seconds ended, which the highest speeds are told
/// by, and the slots it put anything in.
struct Stretch {
    sample: Sample,
    slots: BTreeSet<(i64, u32, i64)>,
}

/// What everything sent and received: what is kept, what waits to be written, and the latest readings.
pub struct Tally {
    pub(super) file: File,
    pub(super) series: BTreeMap<Counted, u32>,
    /// The number the next series gets.
    next: u32,
    pending: Pending,
    /// The HAL's counters as last read.
    counters: BTreeMap<Counted, Amount>,
    /// When they were read; `None` while they never were since the box booted.
    last: Option<Clock>,
    /// Which boot of the box they are of.
    boot: String,
    /// How long after that boot the counting began, in milliseconds.
    began: i64,
    /// When it went on before that boot.
    earlier: Option<Span>,
    /// The latest reading of the HAL's clock, and when it was read.
    clock: Option<(Clock, Instant)>,
    stretch: Option<Stretch>,
    pub(super) recent: Recent,
    /// The readings of the other items of infrastructure's ports, in memory alone.
    pub(super) ports: BTreeMap<InfrastructureId, Recent>,
    /// The latest of each, for the live topics' first word.
    pub latest: Option<TrafficReading>,
    pub latest_ports: BTreeMap<InfrastructureId, PortsReading>,
    /// The hardware addresses to start anew in the file too, once it can be opened.
    anew: BTreeSet<String>,
    /// Whether the last write failed: said once.
    failing: bool,
    /// When slots of 5 minutes were last deleted, by the time since the box booted.
    tidied: Option<i64>,
    /// When the oldest hour a small disk still has started, in seconds since 1970 ([`File::thin`]).
    oldest: Option<i64>,
}

impl Tally {
    /// Kept in memory alone, gone when dropped.
    pub fn in_memory() -> Tally {
        Tally::on(File::in_memory(), Kept::default())
    }

    /// Kept in the file at `path` ([`File::open`]): it goes on from what the file holds.
    pub fn kept_in(path: &Path) -> Tally {
        let (file, kept) = File::open(path);
        Tally::on(file, kept)
    }

    fn on(file: File, kept: Kept) -> Tally {
        let (last, boot, began, earlier) = match kept.last {
            Some(Last { clock, boot, began, earlier }) => (Some(clock), boot, began, earlier),
            None => (None, String::new(), 0, None),
        };
        Tally {
            file,
            next: kept.series.values().max().map_or(1, |last| last + 1),
            series: kept.series,
            pending: Pending::default(),
            counters: kept.counters,
            last,
            boot,
            began,
            earlier,
            clock: None,
            stretch: None,
            recent: Recent::default(),
            ports: BTreeMap::new(),
            latest: None,
            latest_ports: BTreeMap::new(),
            anew: BTreeSet::new(),
            failing: false,
            tidied: None,
            oldest: None,
        }
    }

    /// The HAL's clock read `clock` just now, in the boot `boot` of the box. Every counter counts from
    /// nothing in another boot than the last one's. Answers whether any time went by since the counters
    /// were last read: only then is there anything to count.
    pub fn told(&mut self, clock: Clock, boot: &str) -> bool {
        if self.last.is_some_and(|last| clock.since_boot < last.since_boot || boot != self.boot) {
            self.start_over();
        }
        self.boot = boot.to_string();
        self.clock = Some((clock, Instant::now()));
        self.last.is_none_or(|last| last.since_boot != clock.since_boot)
    }

    /// The time now, by the HAL's clock and how long ago it was read, in milliseconds since 1970.
    pub fn now(&self) -> Option<i64> {
        self.clock.map(|(clock, read)| clock.now + millis(read.elapsed()))
    }

    /// Counts what `devices` and `ports`, read at `clock` ([`Tally::told`] it before), rose by since they
    /// were last read: by all of it for one that is new or started over, and since the box booted when
    /// that is later. Answers what was carried, for the live topics; `None` when no time went by, and
    /// when so much did that it is no reading to go on from. `lines` names the ways to the internet, by the
    /// number the HAL counts each under: the port of the internet cable, and each phone, which is counted from
    /// when it is first the one `in_use`.
    pub fn count(
        &mut self,
        clock: Clock,
        devices: &[DeviceCounters],
        ports: &[PortCounters],
        lines: &BTreeMap<u32, Line>,
        in_use: Option<u32>,
    ) -> Option<Carried> {
        let from = self.last.map_or(0, |last| last.since_boot);
        let length = clock.since_boot - from;
        if length <= 0 {
            return None;
        }
        if let Some(last) = self.last {
            self.follow_jump(&last, &clock);
        }
        self.last = Some(clock);

        let mut carried = Carried {
            at: clock.now as f64 / 1000.0,
            seconds: length as f64 / 1000.0,
            groups: BTreeMap::new(),
            addresses: BTreeMap::new(),
            ports: Vec::new(),
        };
        let mut amounts: BTreeMap<u32, Amount> = BTreeMap::new();
        let mut add = |series: u32, amount: Amount| *amounts.entry(series).or_default() += amount;
        for device in devices {
            let address = device.hardware_address.to_ascii_lowercase();
            let group = device.group.clone();
            let counted = Counted::Address { address: address.clone(), group: group.clone() };
            let now = Amount { received_bytes: device.received_bytes, sent_bytes: device.sent_bytes };
            let amount = rose(self.counters.insert(counted.clone(), now), now);
            if amount.is_zero() {
                continue;
            }
            add(self.series_of(counted), amount);
            add(self.series_of(Counted::Group(group.clone())), amount);
            add(self.series_of(Counted::Home), amount);
            *carried.groups.entry(group).or_default() += amount;
            *carried.addresses.entry(address).or_default() += amount;
        }
        // A phone plugged in again counts from nothing. One that isn't known yet may be any of them.
        let named = |port: &PortCounters| port.port < MOBILE_FROM || lines.contains_key(&port.port);
        if ports.iter().all(named) {
            let there: BTreeSet<&Line> = ports.iter().filter_map(|port| lines.get(&port.port)).collect();
            self.counters.retain(|counted, _| !matches!(counted, Counted::Line(line) if !there.contains(line)));
        }
        for port in ports {
            let now = Amount { received_bytes: port.received_bytes, sent_bytes: port.sent_bytes };
            let line = lines.get(&port.port).map(|line| Counted::Line(line.clone()));
            // A phone is no port, and one that isn't known yet is counted once it is.
            let is_port = port.port < MOBILE_FROM;
            let Some(counted) = is_port.then_some(Counted::Port(port.port)).or(line.clone()) else { continue };
            if !is_port && in_use != Some(port.port) && !self.series.contains_key(&counted) {
                continue;
            }
            let amount = rose(self.counters.insert(counted.clone(), now), now);
            if !amount.is_zero() {
                add(self.series_of(counted), amount);
                if let Some(line) = line.filter(|_| is_port) {
                    add(self.series_of(line), amount);
                }
            }
            if !is_port {
                continue;
            }
            let Amount { received_bytes, sent_bytes } = amount;
            carried.ports.push(PortBytes { port: port.port, received_bytes, sent_bytes });
        }

        let sample = Sample { from, until: clock.since_boot, slot: 0, amounts };
        self.fill_slots(&sample, clock);
        // One so long says nothing of now: the slots have it.
        if length > FIVE_MINUTES * 1000 {
            self.recent.clear();
            return None;
        }
        // A part for each slot of 5 minutes, just what that slot got.
        sample.by_slot(clock.booted()).into_iter().for_each(|part| self.recent.push(part));
        Some(carried)
    }

    /// Every counter starts from nothing, since the box restarted.
    fn start_over(&mut self) {
        if let Some(last) = self.last.take() {
            let span = Span { from: last.booted() + self.began, until: last.now };
            self.earlier = Some(self.earlier.map_or(span, |earlier| earlier.join(span)));
        }
        self.began = 0;
        self.counters.clear();
        self.stretch = None;
        self.recent.clear();
        self.ports.clear();
        self.latest = None;
        self.latest_ports.clear();
    }

    /// When the clock jumped between `last` and `now`, the slots stay where it had them, so what memory
    /// has of the time before would be told twice.
    fn follow_jump(&mut self, last: &Clock, now: &Clock) {
        if (now.booted() - last.booted()).abs() > JUMP {
            self.recent.clear();
        }
    }

    /// Since when anything is counted that is still kept, in milliseconds since 1970; `None` while nothing
    /// is. What was counted since the box booted moves along when its clock is set.
    pub(super) fn counted_since(&self) -> Option<i64> {
        let this_boot = self.last.map(|last| {
            let clock = self.clock.map_or(last, |(clock, _)| clock);
            Span { from: clock.booted() + self.began, until: clock.now }
        });
        let since = match (self.earlier, this_boot) {
            (Some(earlier), Some(now)) if earlier.goes_on_in(&now) => Some(earlier.from.min(now.from)),
            (earlier, now) => now.or(earlier).map(|span| span.from),
        };
        since.map(|since| self.oldest.map_or(since, |oldest| since.max(oldest * 1000)))
    }

    /// Every way to the internet that ever carried anything: the cable first, then each phone by the name
    /// it last had.
    pub fn ways_out(&self) -> Vec<Line> {
        let mut latest: BTreeMap<&str, (u32, &Line)> = BTreeMap::new();
        for (counted, series) in &self.series {
            let Counted::Line(line) = counted else { continue };
            let named = latest.entry(line.id()).or_insert((*series, line));
            if *series > named.0 {
                *named = (*series, line);
            }
        }
        let mut ways: Vec<Line> = latest.into_values().map(|(_, line)| line.clone()).collect();
        ways.sort_by(|a, b| (a.name(), a.id()).cmp(&(b.name(), b.id())));
        ways
    }

    /// The number of `counted`'s series, a new one when there is none.
    fn series_of(&mut self, counted: Counted) -> u32 {
        if let Some(id) = self.series.get(&counted) {
            return *id;
        }
        let id = self.next;
        self.next += 1;
        self.pending.series.insert(id, counted.clone());
        self.series.insert(counted, id);
        id
    }

    /// Adds `sample`, read at `clock`, to the slots its time crosses, and once about 10 seconds are
    /// over, the speeds of those.
    fn fill_slots(&mut self, sample: &Sample, clock: Clock) {
        let nothing = Sample { until: sample.from, amounts: BTreeMap::new(), ..sample.clone() };
        let stretch = self.stretch.get_or_insert(Stretch { sample: nothing, slots: BTreeSet::new() });
        for (series, amount) in &sample.amounts {
            for (key, amount) in in_slots(*series, *amount, sample, clock) {
                self.pending.slots.entry(key).or_default().amount += amount;
                stretch.slots.insert(key);
            }
        }
        stretch.sample.join(sample.clone());
        let Some(stretch) = self.stretch.take_if(|stretch| stretch.sample.length() >= STRETCH) else { return };
        for key in stretch.slots {
            let peak = stretch.sample.amounts.get(&key.1).map(|amount| stretch.sample.speed(*amount));
            let slot = self.pending.slots.entry(key).or_default();
            slot.peak = slot.peak.max(peak.unwrap_or_default());
        }
    }

    /// Writes what waits, with the counters as last read, so nothing is lost or counted twice however
    /// the core stops. What can't be written is logged once, and waits for the next time.
    pub fn write(&mut self) {
        self.go_on_in_the_file();
        let Some(clock) = self.last else { return };
        let mut written = self.write_once(clock);
        if let Err(e) = &written
            && File::damaged(e)
        {
            self.start_the_file_over(e);
            written = self.write_once(clock);
        }
        let before = clock.now.div_euclid(1000) - FIVE_MINUTES_KEPT;
        if let Err(e) = written {
            if !self.failing {
                tracing::warn!("the usage couldn't be written, and is tried again: {e}");
            }
            self.failing = true;
            // So that a full disk doesn't fill the memory too.
            self.pending.slots.retain(|(seconds, _, start), _| *seconds == HOUR || *start >= before);
            return;
        }
        self.pending = Pending::default();
        self.failing = false;
        // Now and then, since it looks through them all.
        if self.tidied.is_none_or(|at| (clock.since_boot - at).abs() >= HOUR * 1000) {
            self.tidied = Some(clock.since_boot);
            let thinned = self.file.delete_before(FIVE_MINUTES, before);
            match thinned.and_then(|()| self.file.thin(clock.now.div_euclid(1000))) {
                Ok(oldest) => self.oldest = oldest,
                Err(e) if File::damaged(&e) => self.start_the_file_over(&e),
                Err(e) => tracing::warn!("the usage's oldest slots couldn't be deleted: {e}"),
            }
        }
    }

    fn write_once(&mut self, clock: Clock) -> rusqlite::Result<()> {
        let last = Last { clock, boot: self.boot.clone(), began: self.began, earlier: self.earlier };
        self.file.write(&self.pending, &self.counters, &last)
    }

    /// Sets the file aside, which `why` says is damaged: the counting starts over with what waits.
    fn start_the_file_over(&mut self, why: &rusqlite::Error) {
        self.file.start_over(why);
        self.pending.deleted.clear();
        self.pending.series = self.series.iter().map(|(counted, id)| (*id, counted.clone())).collect();
        self.earlier = None;
        self.stretch = None;
        if let Some(last) = self.last {
            let lately = self.pending.slots.keys().filter(|(seconds, ..)| *seconds == FIVE_MINUTES);
            let first = lately.map(|(.., start)| start * 1000).min().unwrap_or(last.now);
            self.began = self.began.max(first - last.booted());
        }
    }

    /// Goes on in the file, when it couldn't be opened before and can be now, as a core that starts
    /// does: from the counters it holds, so nothing counted since is lost.
    fn go_on_in_the_file(&mut self) {
        let Some((file, kept)) = self.file.again() else { return };
        let mut on_disk = Tally::on(file, kept);
        if let Some((clock, _)) = self.clock {
            on_disk.told(clock, &self.boot);
        }
        on_disk.start_anew(&std::mem::take(&mut self.anew).into_iter().collect::<Vec<_>>());
        *self = Tally {
            clock: self.clock,
            ports: std::mem::take(&mut self.ports),
            latest: self.latest.take(),
            latest_ports: std::mem::take(&mut self.latest_ports),
            ..on_disk
        };
    }

    /// What `read` answers of the file, with what waits written to it first. A file it finds damaged is
    /// set aside, and the new one read.
    pub(super) fn read<T>(&mut self, read: impl Fn(&Tally) -> rusqlite::Result<T>) -> Result<T, StoreError> {
        self.write();
        let mut answer = read(self);
        if let Err(e) = &answer
            && File::damaged(e)
        {
            self.start_the_file_over(e);
            self.write();
            answer = read(self);
        }
        Ok(answer?)
    }

    /// What the hardware addresses `addresses` sent and received so far is no longer told of them, since
    /// the device they are of was forgotten and is new now. What the home and its groups did stays. It is
    /// written at once.
    pub fn start_anew(&mut self, addresses: &[String]) {
        if self.file.waits() {
            self.anew.extend(addresses.iter().cloned());
        }
        let anew: Vec<Counted> = self
            .series
            .keys()
            .filter(|c| matches!(c, Counted::Address { address, .. } if addresses.contains(address)))
            .cloned()
            .collect();
        for counted in anew {
            let Some(id) = self.series.remove(&counted) else { continue };
            // One never written has nothing to delete.
            if self.pending.series.remove(&id).is_none() {
                self.pending.deleted.push(id);
            }
            self.pending.slots.retain(|(_, series, _), _| *series != id);
            if let Some(stretch) = &mut self.stretch {
                stretch.slots.retain(|(_, series, _)| *series != id);
            }
        }
        self.write();
    }

    /// The ports of `id`, another item of infrastructure than the appliance, carried `ports` between
    /// `from` and `until`. Answers the reading, for the live topic; `None` while nobody can tell the
    /// time.
    pub fn note_ports(
        &mut self,
        id: &InfrastructureId,
        (from, until): (Instant, Instant),
        ports: BTreeMap<u32, Amount>,
    ) -> Option<PortsReading> {
        let (clock, read) = self.clock?;
        // Both by the time since the box booted, as the clock was read.
        let since_boot = |at: Instant| {
            clock.since_boot + millis(at.saturating_duration_since(read)) - millis(read.saturating_duration_since(at))
        };
        let sample = Sample { from: since_boot(from), until: since_boot(until), slot: 0, amounts: ports };
        let reading = PortsReading {
            id: id.clone(),
            at: (clock.booted() + sample.until) as f64 / 1000.0,
            seconds: sample.length() as f64 / 1000.0,
            ports: sample
                .amounts
                .iter()
                .map(|(port, amount)| PortBytes {
                    port: *port,
                    received_bytes: amount.received_bytes,
                    sent_bytes: amount.sent_bytes,
                })
                .collect(),
        };
        self.ports.entry(id.clone()).or_default().push(sample);
        self.latest_ports.insert(id.clone(), reading.clone());
        Some(reading)
    }

    /// Lets go of the ports of every item of infrastructure that `known` says is gone.
    pub fn keep_items(&mut self, known: impl Fn(&InfrastructureId) -> bool) {
        self.ports.retain(|id, _| known(id));
        self.latest_ports.retain(|id, _| known(id));
    }

    /// When the box booted, by the clock as last read, in milliseconds since 1970: what the times in
    /// memory count from.
    pub(super) fn booted(&self) -> i64 {
        self.clock.map_or(0, |(clock, _)| clock.booted())
    }
}

/// What a counter that was `before` rose by to be `now`: the whole of one that is new, or lower, since
/// it started over.
fn rose(before: Option<Amount>, now: Amount) -> Amount {
    let before = before.unwrap_or_default();
    let rose = |before: u64, now: u64| now.checked_sub(before).unwrap_or(now);
    Amount {
        received_bytes: rose(before.received_bytes, now.received_bytes),
        sent_bytes: rose(before.sent_bytes, now.sent_bytes),
    }
}

/// The parts of `amount`, of `series`, in the slots the time of `sample` crosses by `clock`; a slot of
/// 5 minutes too old to be kept is left out.
fn in_slots(
    series: u32,
    amount: Amount,
    sample: &Sample,
    clock: Clock,
) -> impl Iterator<Item = ((i64, u32, i64), Amount)> {
    let (from, until) = (clock.booted() + sample.from, clock.booted() + sample.until);
    let lately = clock.now - FIVE_MINUTES_KEPT * 1000;
    let part =
        if from >= lately || amount.is_zero() { amount } else { amount.part(until - lately.min(until), until - from) };
    let five_minutes = spread(part, from.max(lately), until, FIVE_MINUTES);
    let hours = spread(amount, from, until, HOUR);
    let keyed = move |seconds: i64, parts: Vec<(i64, Amount)>| {
        parts.into_iter().map(move |(start, part)| ((seconds, series, start), part))
    };
    keyed(FIVE_MINUTES, five_minutes).chain(keyed(HOUR, hours))
}

fn millis(duration: std::time::Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

/// A slot whose highest speed is no lower than its average over `milliseconds`, which it can be where
/// several series were joined.
pub(super) fn told_peak(slot: Slot, milliseconds: i64) -> Speed {
    slot.peak.max(slot.amount.speed(milliseconds))
}
