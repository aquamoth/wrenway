//! The phones plugged into the simulated box's USB (#507, `phone`): what the HAL tells of them, by what
//! the core has it do with their lines.

use std::collections::BTreeMap;

use jiff::Timestamp;
use wrenway_hal::{MOBILE_FROM, MobileConnection, MobileConnections, Networks, Time, Upstream, UpstreamLease};

/// How a phone is plugged in, as `phone` says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluggedIn {
    /// Whether it shares its internet.
    pub shares: bool,
    /// Whether its mobile internet is up.
    pub internet: bool,
    /// Its hardware address on the home's own Wi-Fi, for one that is on it.
    pub at_home: Option<String>,
}

/// Every phone that was ever plugged in, by its name, with its number.
#[derive(Debug, Default)]
pub struct Phones(BTreeMap<String, Phone>);

#[derive(Debug)]
struct Phone {
    number: u32,
    plugged_in: Option<PluggedIn>,
    lease: Option<UpstreamLease>,
    /// Whether the HAL has seen that it is on the home's own Wi-Fi: once the internet went over it.
    seen_at_home: bool,
}

impl Phones {
    /// The phone `name` is plugged in like this from now on, or pulled out. Gives its number.
    pub fn plug(&mut self, name: &str, how: Option<PluggedIn>) -> u32 {
        let next = MOBILE_FROM + u32::try_from(self.0.len()).unwrap_or(0);
        let new = Phone { number: next, plugged_in: None, lease: None, seen_at_home: false };
        let phone = self.0.entry(name.into()).or_insert(new);
        phone.plugged_in = how;
        phone.number
    }

    /// Settles each phone's lease, by the networks area the core last handed: one that shares its internet
    /// has one, and only a line in use, or one the core has checked, is known to have internet. Gives what
    /// each line that changed sees upstream now.
    pub fn settle(&mut self, networks: Option<&Networks>, now: Timestamp) -> Vec<Upstream> {
        let mut changed = Vec::new();
        for phone in self.0.values_mut() {
            let in_use = networks.is_some_and(|n| n.wan == Some(phone.number));
            let checked = in_use || networks.is_some_and(|n| n.checked.contains(&phone.number));
            let sharing = phone.plugged_in.as_ref().filter(|how| how.shares);
            phone.seen_at_home |= in_use && sharing.is_some_and(|how| how.at_home.is_some());
            let lease = sharing.map(|how| {
                let internet = how.internet && checked;
                let had = phone.lease.as_ref();
                let reached = had.and_then(|lease| lease.reached_internet);
                UpstreamLease {
                    address: format!("198.51.100.{}", 100 + phone.number),
                    gateway: Some("198.51.100.1".into()),
                    obtained: had.map_or(Time(now), |lease| lease.obtained),
                    internet,
                    reached_internet: reached.or(internet.then_some(Time(now))),
                    server_hardware_address: None,
                }
            });
            if lease != phone.lease {
                phone.lease = lease;
                changed.push(phone.upstream());
            }
        }
        changed
    }

    /// What each phone that shares its internet sees upstream.
    pub fn upstreams(&self) -> Vec<Upstream> {
        self.0.values().filter(|phone| phone.lease.is_some()).map(Phone::upstream).collect()
    }

    /// Every phone plugged in now, in the order of their numbers, as the HAL tells it.
    pub fn connections(&self) -> MobileConnections {
        let told = |(name, phone): (&String, &Phone)| {
            let how = phone.plugged_in.as_ref()?;
            Some(MobileConnection {
                number: phone.number,
                serial: format!("SIMULATED{:04}", phone.number),
                name: name.clone(),
                sharing: how.shares,
                home_address: how.at_home.clone().filter(|_| phone.seen_at_home),
            })
        };
        let mut connections: Vec<MobileConnection> = self.0.iter().filter_map(told).collect();
        connections.sort_by_key(|c| c.number);
        MobileConnections { connections }
    }

    /// The numbers of those plugged in and sharing their internet.
    pub fn numbers(&self) -> Vec<u32> {
        self.0.values().filter(|phone| phone.lease.is_some()).map(|phone| phone.number).collect()
    }
}

impl Phone {
    fn upstream(&self) -> Upstream {
        Upstream { port: self.number, lease: self.lease.clone(), listened: self.lease.is_some() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    #[test]
    fn phones_are_told_in_the_order_they_were_plugged_in() {
        let mut phones = Phones::default();
        for name in ["Pixel 7a", "Fairphone 5"] {
            phones.plug(name, Some(PluggedIn::default()));
        }
        let told: Vec<u32> = phones.connections().connections.iter().map(|c| c.number).collect();
        assert_eq!(told, [101, 102]);
    }

    #[test]
    fn a_phone_has_internet_only_once_the_core_uses_it_or_has_it_checked() {
        let mut phones = Phones::default();
        let shares = PluggedIn { shares: true, internet: true, at_home: Some("02:00:00:00:00:07".into()) };
        assert_eq!(phones.plug("Pixel 7a", Some(shares)), 101);
        let told = phones.settle(None, at(1));
        assert_eq!(told.iter().map(|u| u.lease.as_ref().unwrap().internet).collect::<Vec<_>>(), [false]);
        assert_eq!(phones.connections().connections[0].home_address, None, "nobody has seen it there");

        let used = Networks { wan: Some(101), ..Networks::default() };
        let told = phones.settle(Some(&used), at(2));
        assert_eq!(told[0].lease.as_ref().unwrap().reached_internet, Some(Time(at(2))));
        assert_eq!(phones.connections().connections[0].home_address.as_deref(), Some("02:00:00:00:00:07"));
        assert_eq!(phones.settle(Some(&used), at(3)), vec![], "nothing new");

        phones.plug("Pixel 7a", None);
        let told = phones.settle(Some(&used), at(4));
        assert_eq!((told[0].port, &told[0].lease), (101, &None));
        assert_eq!(phones.connections().connections, vec![]);
        assert_eq!(phones.plug("Another phone", None), 102);
    }
}
