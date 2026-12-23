//! The leases OpenWrt's dnsmasq hands out. It has no D-Bus to signal them on, so the HAL looks at the
//! lease file, which dnsmasq writes again at each change: a lease that is new there, one whose end
//! moved, and one that is gone. The file outlives a dnsmasq that restarts, and so does what the HAL
//! knows of it.

use std::time::{Duration, SystemTime};

use wrenway_hal::Time;

use crate::{
    leases::{self, Event, Held},
    observations::Observations,
    render::dnsmasq::LEASE_FILE,
};

/// How often the HAL looks whether the file changed. A change is read once the file has stood for one
/// look, since dnsmasq writes it in place.
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// What happened between the leases `before` and `now`, each with where it ends now.
pub fn changes(before: &[Held], now: &[Held]) -> Vec<(Event, Option<i64>)> {
    let of = |held: &[Held], address: &str| held.iter().find(|h| h.lease.hardware_address == address).cloned();
    let ended = before
        .iter()
        .filter(|h| of(now, &h.lease.hardware_address).is_none())
        .map(|h| (Event::Ended(h.lease.hardware_address.clone()), None));
    let here = now.iter().filter_map(|h| match of(before, &h.lease.hardware_address) {
        None => Some((Event::Added(h.lease.clone()), Some(h.ends))),
        Some(known) if known == *h => None,
        // Another address is another lease.
        Some(known) if known.lease.ip_address != h.lease.ip_address => {
            Some((Event::Added(h.lease.clone()), Some(h.ends)))
        }
        Some(_) => Some((Event::Updated(h.lease.clone()), Some(h.ends))),
    });
    ended.chain(here).collect()
}

/// Follows the lease file into `observations`, for as long as the HAL runs.
pub async fn follow(observations: &Observations) {
    let now = || jiff::Timestamp::now().as_second();
    let read = || std::fs::read_to_string(LEASE_FILE).unwrap_or_default();
    let stamp = || std::fs::metadata(LEASE_FILE).and_then(|m| Ok((m.modified()?, m.len()))).ok();
    let mut taken: Option<(SystemTime, u64)> = stamp();
    let mut known = leases::in_file(&read(), now());
    observations.leases_in_file(known.clone());
    let mut last = taken;
    let mut every = tokio::time::interval(LOOK_EVERY);
    loop {
        every.tick().await;
        let seen = stamp();
        let stands = seen == last;
        last = seen;
        if !stands || seen == taken {
            continue;
        }
        taken = seen;
        let held = leases::in_file(&read(), now());
        for (event, ends) in changes(&known, &held) {
            match event {
                Event::Added(lease) => observations.leased(lease, true, ends, Time(jiff::Timestamp::now())),
                Event::Updated(lease) => observations.leased(lease, false, ends, Time(jiff::Timestamp::now())),
                Event::Ended(address) => observations.lease_ended(&address),
            }
        }
        known = held;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(text: &str) -> Vec<Held> {
        leases::in_file(text, 1_900_000_000)
    }

    #[test]
    fn a_lease_new_in_the_file_is_added_a_renewed_one_updated_and_one_that_is_gone_ended() {
        let before = held(
            "1924991000 02:00:00:00:00:01 192.168.37.86 tablet *\n\
             1924991000 02:00:00:00:00:02 192.168.37.87 * *\n\
             1924991000 02:00:00:00:00:03 192.168.37.88 phone *\n",
        );
        let now = held(
            "1924992000 02:00:00:00:00:01 192.168.37.86 tablet *\n\
             1924991000 02:00:00:00:00:03 192.168.37.88 phone *\n\
             1924993000 02:00:00:00:00:04 192.168.37.89 printer *\n",
        );

        let changes = changes(&before, &now);

        assert_eq!(changes.len(), 3, "the phone's lease stands: {changes:?}");
        assert_eq!(changes[0], (Event::Ended("02:00:00:00:00:02".into()), None));
        assert!(matches!(&changes[1], (Event::Updated(l), Some(1_924_992_000)) if l.ip_address == "192.168.37.86"));
        assert!(matches!(&changes[2], (Event::Added(l), Some(1_924_993_000)) if l.ip_address == "192.168.37.89"));
    }

    #[test]
    fn a_device_that_got_another_address_has_a_new_lease() {
        let before = held("1924991000 02:00:00:00:00:01 192.168.37.86 tablet *\n");
        let now = held("1924991000 02:00:00:00:00:01 192.168.42.9 tablet *\n");

        assert!(matches!(&changes(&before, &now)[..], [(Event::Added(l), _)] if l.ip_address == "192.168.42.9"));
    }
}
