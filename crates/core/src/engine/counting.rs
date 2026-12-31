//! Counting what every device, access group and port sent and received, and telling it (#386, #387).
//!
//! The HAL's byte counters are read every [`COUNT_EVERY`], and every [`COUNT_WATCHED_EVERY`] while a
//! page shows a live chart ([`Engine::watch_traffic`]) or watches the appliance
//! ([`Engine::watch_item`]). What they rose by goes in the tally ([`Tally`]), and out on the live topics
//! `traffic` and `port_traffic`. The ports of the switches and access points come from their own
//! readings instead ([`Engine::note_ports`]).

use std::{collections::HashMap, path::Path, sync::atomic::Ordering, time::Duration};

use super::{watching::WATCHED_READ_WITHIN, *};
use crate::{
    resources::{
        Amount, DeviceBytes, GroupBytes, LineUsage, PortsReading, TrafficHistory, TrafficReading, Usage, UsagePeriod,
        WanUsage,
    },
    usage::{Clock, Line, Of, Tally, Whose},
};

/// How often the counters are read.
pub const COUNT_EVERY: Duration = Duration::from_secs(10);

/// How often they are read while a page watches.
pub const COUNT_WATCHED_EVERY: Duration = Duration::from_secs(1);

/// How often what was counted is written to the usage's file. It is written before it is told, and as
/// the core stops, too.
const WRITE_EVERY: Duration = Duration::from_secs(5 * 60);

/// Which device has each hardware address, and which access groups there are: whose the counters are.
#[derive(Debug, Default)]
pub(super) struct Addresses {
    devices: HashMap<String, DeviceId>,
    groups: BTreeSet<GroupId>,
}

impl Addresses {
    /// The device with hardware address `address`, in lower case.
    pub(super) fn device_of(&self, address: &str) -> Option<&DeviceId> {
        self.devices.get(address)
    }
}

impl Engine {
    /// Keeps the usage in the file at `path` from now on, going on from what it holds. Named before
    /// anything is counted.
    pub fn keeps_usage_in(&self, path: &Path) {
        *self.tally() = Tally::kept_in(path);
    }

    /// Writes what was counted since the last write, the sites too: as the core stops.
    pub fn write_usage(&self) {
        self.tally().write();
        self.write_sites();
    }

    pub(super) fn tally(&self) -> MutexGuard<'_, Tally> {
        lock(&self.tally)
    }

    /// Reads the HAL's counters every `every`, or every `watched` while a page watches, for as long as
    /// the core runs, and at once when one starts to; a page's word lasts `lasts`.
    pub async fn keep_counting(self: Arc<Self>, every: Duration, watched: Duration, lasts: Duration) {
        let mut written = tokio::time::Instant::now();
        let mut failing = false;
        loop {
            let started = tokio::time::Instant::now();
            match self.count().await {
                Ok(()) => failing = false,
                Err(e) if !failing => {
                    failing = true;
                    tracing::warn!("the HAL's traffic counters couldn't be read: {e}");
                }
                Err(_) => {}
            }
            if written.elapsed() >= WRITE_EVERY {
                self.write_usage();
                written = tokio::time::Instant::now();
            }
            let every = if self.traffic_is_watched(lasts) { watched } else { every };
            tokio::select! {
                () = tokio::time::sleep_until(started + every) => {}
                () = self.count_soon.notified() => {}
            }
        }
    }

    /// Whether a page said within `lasts` that it shows the traffic, or the appliance.
    fn traffic_is_watched(&self, lasts: Duration) -> bool {
        let traffic = {
            let mut said = lock(&self.traffic_watched);
            *said = said.filter(|said| said.elapsed() < lasts);
            said.is_some()
        };
        traffic || lock(&self.watched).get(&crate::wiring::appliance()).is_some_and(|said| said.elapsed() < lasts)
    }

    /// Reads the counters once, and keeps and tells what they rose by. While no HAL is connected there
    /// is nothing to read, and while no time went by there is nothing to count.
    async fn count(&self) -> Result<(), Error> {
        let Some(hal) = self.connection.lock().await.hal.clone() else { return Ok(()) };
        let within = |call: &'static str| {
            move |_| HalError::Failed(format!("{call} wasn't answered within {} s", WATCHED_READ_WITHIN.as_secs()))
        };
        let reading = tokio::time::timeout(WATCHED_READ_WITHIN, hal.now()).await.map_err(within("now"))??;
        let clock = Clock {
            now: reading.now.0.as_millisecond(),
            since_boot: i64::try_from(reading.since_boot().as_millis()).unwrap_or(i64::MAX),
        };
        if !self.tally().told(clock, &reading.boot) {
            return Ok(());
        }
        let both = async { tokio::try_join!(hal.device_counters(), hal.port_counters()) };
        let (devices, ports) =
            tokio::time::timeout(WATCHED_READ_WITHIN, both).await.map_err(within("the counters"))??;
        let (lines, in_use) = self.ways_out()?;
        let Some(carried) = self.tally().count(clock, &devices, &ports, &lines, in_use) else { return Ok(()) };

        let whose = self.whose_addresses()?;
        let mut groups: BTreeMap<Option<GroupId>, Amount> = BTreeMap::new();
        for (group, amount) in carried.groups {
            let group = GroupId(group);
            let there = whose.groups.contains(&group);
            *groups.entry(there.then_some(group)).or_default() += amount;
        }
        let mut devices: BTreeMap<DeviceId, Amount> = BTreeMap::new();
        for (address, amount) in carried.addresses {
            // An address of no device, such as a switch's, is told in its group alone.
            if let Some(device) = whose.device_of(&address) {
                *devices.entry(device.clone()).or_default() += amount;
            }
        }
        let (at, seconds) = (carried.at, carried.seconds);
        let reading = TrafficReading {
            at,
            seconds,
            groups: groups
                .into_iter()
                .map(|(group, Amount { received_bytes, sent_bytes })| GroupBytes { group, received_bytes, sent_bytes })
                .collect(),
            devices: devices
                .into_iter()
                .map(|(device, Amount { received_bytes, sent_bytes })| DeviceBytes {
                    device,
                    received_bytes,
                    sent_bytes,
                })
                .collect(),
        };
        let ports = PortsReading { id: crate::wiring::appliance(), at, seconds, ports: carried.ports };
        {
            let mut tally = self.tally();
            tally.latest = Some(reading.clone());
            tally.latest_ports.insert(ports.id.clone(), ports.clone());
        }
        self.announce(Changed::Traffic(reading));
        self.announce(Changed::PortTraffic(ports));
        Ok(())
    }

    /// The ways to the internet now, by the number the HAL counts each under, and the phone in use.
    fn ways_out(&self) -> Result<(BTreeMap<u32, Line>, Option<u32>), Error> {
        let state = self.store().state()?;
        let ports = self.ports();
        let phones = ports.iter().flat_map(|ports| &ports.phones);
        let phones = phones.map(|phone| (phone.number, Line::phone(&phone.serial, &phone.name)));
        let cable = derive::wan_port(&state, ports.as_ref()).map(|port| (port, Line::cable()));
        Ok((phones.chain(cable).collect(), ports.as_ref().and_then(|ports| ports.line.phone)))
    }

    /// How much went over each way the WAN `id` reaches the internet by, in the `period` that `date` is in.
    pub fn wan_usage(
        &self,
        id: &WanId,
        period: UsagePeriod,
        date: Option<jiff::civil::Date>,
    ) -> Result<WanUsage, Error> {
        self.wan(id)?;
        let now = self.time_now()?;
        let mut tally = self.tally();
        let mut lines = Vec::new();
        for line in tally.ways_out() {
            let usage = tally.usage(&Whose::Line(line.id().into()), period, date, &now)?;
            lines.push(LineUsage { id: line.id().into(), name: line.name().map(Into::into), usage });
        }
        Ok(WanUsage { lines })
    }

    /// The ports of the switch or access point `id` carried `carried` between its last two readings:
    /// kept in memory for their live charts, and told.
    pub(super) fn note_ports(&self, id: &InfrastructureId, carried: crate::traffic::Carried) {
        let reading = self.tally().note_ports(id, (carried.from, carried.until), carried.ports);
        if let Some(reading) = reading {
            self.announce(Changed::PortTraffic(reading));
        }
    }

    /// Which device has each hardware address. Worked out from the store only when clients were told of
    /// a change to the devices or the groups since, since it is asked for every second.
    pub(super) fn whose_addresses(&self) -> Result<Arc<Addresses>, Error> {
        // Read before the store is, so a change made meanwhile has it worked out again.
        let changed = self.devices_changed.load(Ordering::Relaxed);
        if let Some((as_of, whose)) = lock(&self.addresses).as_ref()
            && *as_of == changed
        {
            return Ok(whose.clone());
        }
        let (state, seen) = {
            let store = self.store();
            (store.state()?, store.seen_devices()?)
        };
        let mut devices = HashMap::new();
        for seen in derive::known_devices(&state, &seen).iter() {
            devices.extend(seen.hardware_addresses.iter().map(|a| (a.to_ascii_lowercase(), seen.id.clone())));
        }
        let groups = state.group_ids().into_iter().chain([GroupId::infrastructure()]).collect();
        let whose = Arc::new(Addresses { devices, groups });
        *lock(&self.addresses) = Some((changed, whose.clone()));
        Ok(whose)
    }

    /// The history of `of`'s traffic, for a live chart.
    pub fn traffic(&self, of: &Of) -> Result<TrafficHistory, Error> {
        let whose = self.whose(of)?;
        let now = self.time_now()?.timestamp().as_millisecond();
        Ok(self.tally().history(&whose, now)?)
    }

    /// How much `of` used in the `period` that `date` is in: today, unless given.
    pub fn usage(&self, of: &Of, period: UsagePeriod, date: Option<jiff::civil::Date>) -> Result<Usage, Error> {
        let whose = self.whose(of)?;
        let now = self.time_now()?;
        Ok(self.tally().usage(&whose, period, date, &now)?)
    }

    /// The time now, in the appliance's time zone, by the HAL's clock as the counting last read it, or
    /// the engine did. Refused while no HAL has connected since the core started: nobody can tell.
    pub(super) fn time_now(&self) -> Result<Zoned, Error> {
        let now = self.tally().now().and_then(|now| jiff::Timestamp::from_millisecond(now).ok());
        match now {
            Some(now) => Ok(self.in_the_time_zone(now)),
            None => Ok(self.now().ok_or_else(|| no_hal("nobody can tell the time"))?),
        }
    }

    /// `of` as the tally counts it; refused for one there isn't.
    pub(super) fn whose(&self, of: &Of) -> Result<Whose, Error> {
        match of {
            Of::Home => Ok(Whose::Home { groups: self.store().state()?.group_ids() }),
            Of::Group(id) => {
                let there = self.store().state()?.group_ids().contains(id) || *id == GroupId::infrastructure();
                there.then(|| Whose::Group(id.clone())).ok_or_else(|| no_group(id).into())
            }
            Of::Device(id) => {
                let store = self.store();
                let device = derive::known_device(&store.state()?, &store.seen_devices()?, id);
                let device = device.ok_or_else(|| no_device(id))?;
                Ok(Whose::Device {
                    addresses: device.hardware_addresses.iter().map(|a| a.to_ascii_lowercase()).collect(),
                    first_seen: device.first_seen.as_millisecond(),
                })
            }
            Of::Port(id, port) => {
                let item = self.infrastructure_item(id)?;
                if !item.status.ports.iter().any(|p| p.port == *port) {
                    let message = format!("There is no port {port} on item of infrastructure {id}.");
                    return Err(Refusal::not_found("no_such_port", message).into());
                }
                Ok(match *id == crate::wiring::appliance() {
                    true => Whose::Port(*port),
                    false => Whose::PortOf(id.clone(), *port),
                })
            }
        }
    }

    /// A page shows a live chart: the traffic is read every second for the next [`WATCH_LASTS`].
    pub fn watch_traffic(&self) {
        let new = lock(&self.traffic_watched).replace(tokio::time::Instant::now()).is_none();
        if new {
            self.count_soon.notify_one();
        }
    }

    /// The latest reading, for the `traffic` topic; `None` until there are two to tell between.
    pub fn traffic_reading(&self) -> Option<TrafficReading> {
        self.tally().latest.clone()
    }

    /// Each item of infrastructure's latest, for the `port_traffic` topic.
    pub fn port_readings(&self) -> Vec<PortsReading> {
        self.tally().latest_ports.values().cloned().collect()
    }
}
