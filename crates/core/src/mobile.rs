//! Mobile internet over a phone's USB (#507, pure): which line the home's internet goes over now, the
//! internet cable or a phone, and when what is still open on a phone is ended.
//!
//! - **The cable comes first.** While it has internet, everything new goes out there.
//! - **Without it, a phone that shares its internet takes over at once.** The one in use stays while
//!   it works; else the one that reached the internet first, else the one in use still, else the one
//!   with the lowest number.
//! - **Back on the cable, what is open on the phone goes on there** until the cable has worked for as
//!   long as the owner chose ([`EndMobileAfter`]). Should the cable fail before that, the phone is
//!   used again, and nothing that was open on it was cut.
//! - **A phone that waits is never checked**, since a check uses its data: only while the line in use
//!   has no internet, and then every phone is.
//!
//! None of it is saved: it is what the appliance does by itself, not what anyone chose.

use jiff::Timestamp;

use crate::{
    derive,
    observations::Ports,
    state::{EndMobileAfter, State},
};

/// Which phone the home's internet goes over, when it isn't the cable, and which it is leaving.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Line {
    /// The number of the phone in use; `None` while the cable is, or nothing.
    pub phone: Option<u32>,
    pub leaving: Option<Leaving>,
}

/// A phone the home is back on the cable from, where what was open on it goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leaving {
    pub phone: u32,
    /// Since when the cable has worked.
    pub since: Timestamp,
}

impl Leaving {
    /// When what is still open on the phone is ended; `None` for never.
    pub fn ends_at(&self, after: EndMobileAfter) -> Option<Timestamp> {
        Some(self.since + after.duration()?)
    }
}

/// Whether the home uses the mobile internet of a phone: unless the owner turned it off.
fn uses_phones(state: &State) -> bool {
    state.internet().is_none_or(|internet| internet.mobile)
}

/// The line from now on, by what the ports and the phones see `now`.
pub fn next(state: &State, ports: &Ports, now: Option<Timestamp>) -> Line {
    if !uses_phones(state) {
        return Line::default();
    }
    let Line { phone, leaving } = ports.line;
    let shares = |phone: &u32| ports.phone_leases.contains_key(phone);
    let cable = derive::wan_port(state, Some(ports)).and_then(|port| ports.leases.get(&port));
    if cable.is_some_and(|lease| lease.internet) {
        let leaving = match phone {
            Some(phone) => now.map(|since| Leaving { phone, since }),
            None => leaving,
        };
        let goes_on = |leaving: &Leaving| {
            let ended = leaving.ends_at(state.end_mobile_after).is_some_and(|at| now.is_none_or(|now| now >= at));
            shares(&leaving.phone) && !ended
        };
        return Line { phone: None, leaving: leaving.filter(goes_on) };
    }
    let current = phone.or(leaving.map(|leaving| leaving.phone)).filter(shares);
    let online = |phone: &u32| ports.phone_leases.get(phone).is_some_and(|lease| lease.internet);
    let first_online = || {
        let online = ports.phone_leases.iter().filter(|(_, lease)| lease.internet);
        online.min_by_key(|(phone, lease)| (lease.reached_internet, **phone)).map(|(phone, _)| *phone)
    };
    let phone =
        current.filter(online).or_else(first_online).or(current).or_else(|| ports.phone_leases.keys().next().copied());
    Line { phone, leaving: None }
}

/// The phones, besides the one in use, that the HAL checks: every one that shares its internet, while
/// the line in use has none.
pub fn checked(state: &State, ports: &Ports) -> Vec<u32> {
    let internet = match ports.line.phone {
        Some(phone) => ports.phone_leases.get(&phone),
        None => derive::wan_port(state, Some(ports)).and_then(|port| ports.leases.get(&port)),
    };
    if !uses_phones(state) || internet.is_some_and(|lease| lease.internet) {
        return Vec::new();
    }
    ports.phone_leases.keys().copied().filter(|phone| Some(*phone) != ports.line.phone).collect()
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;
    use crate::state::Internet;

    const PIXEL: u32 = 101;
    const OTHER: u32 = 102;

    fn at(second: i64) -> Timestamp {
        "2030-01-01T10:00:00Z".parse::<Timestamp>().unwrap() + jiff::SignedDuration::from_secs(second)
    }

    fn lease(internet: bool, reached: i64) -> UpstreamLease {
        UpstreamLease {
            address: "192.0.2.20".into(),
            gateway: Some("192.0.2.1".into()),
            obtained: Time(at(0)),
            internet,
            reached_internet: internet.then(|| Time(at(reached))),
            server_hardware_address: None,
        }
    }

    /// A home whose cable is on port 1.
    fn home() -> State {
        State { activated: true, wan_port: Some(1), ..State::default() }
    }

    /// The cable, with internet or without, or out of its port, and the phones that share theirs, each
    /// with internet or without as far as anyone checked, while the home goes over `line`.
    fn ports(cable: Option<bool>, phones: &[(u32, bool)], line: Line) -> Ports {
        Ports {
            all: vec![1, 2],
            leases: cable.map(|internet| (1, lease(internet, 0))).into_iter().collect(),
            phone_leases: phones.iter().map(|(phone, internet)| (*phone, lease(*internet, 0))).collect(),
            line,
            ..Ports::default()
        }
    }

    fn on(phone: u32) -> Line {
        Line { phone: Some(phone), leaving: None }
    }

    fn leaving(phone: u32, since: i64) -> Line {
        Line { phone: None, leaving: Some(Leaving { phone, since: at(since) }) }
    }

    fn cable() -> Line {
        Line::default()
    }

    #[test]
    fn a_phone_is_used_as_soon_as_the_cable_has_no_internet_or_is_pulled() {
        let next = |cable: Option<bool>| next(&home(), &ports(cable, &[(PIXEL, false)], Line::default()), Some(at(0)));
        assert_eq!(next(Some(true)), cable(), "it waits while the cable works");
        assert_eq!(next(Some(false)), on(PIXEL));
        assert_eq!(next(None), on(PIXEL));
        let alone = ports(None, &[], Line::default());
        assert_eq!(super::next(&home(), &alone, Some(at(0))), cable(), "nothing to go over to");
    }

    #[test]
    fn back_on_the_cable_what_is_open_on_the_phone_goes_on_for_as_long_as_the_owner_chose() {
        let back = next(&home(), &ports(Some(true), &[(PIXEL, true)], on(PIXEL)), Some(at(10)));
        assert_eq!(back, leaving(PIXEL, 10));

        let still = |after, second| {
            let state = State { end_mobile_after: after, ..home() };
            next(&state, &ports(Some(true), &[(PIXEL, false)], back), Some(at(second))).leaving.is_some()
        };
        assert!(still(EndMobileAfter::OneMinute, 69));
        assert!(!still(EndMobileAfter::OneMinute, 70));
        assert!(still(EndMobileAfter::FifteenMinutes, 909));
        assert!(!still(EndMobileAfter::AtOnce, 10));
        assert!(still(EndMobileAfter::Never, 1_000_000));
    }

    #[test]
    fn the_cable_failing_again_goes_back_to_the_same_phone() {
        let phones = [(PIXEL, false), (OTHER, false)];
        assert_eq!(next(&home(), &ports(Some(false), &phones, leaving(OTHER, 0)), Some(at(5))), on(OTHER));
    }

    #[test]
    fn a_phone_that_stops_sharing_is_left() {
        assert_eq!(next(&home(), &ports(Some(false), &[], on(PIXEL)), Some(at(5))), cable());
        assert_eq!(next(&home(), &ports(Some(true), &[], leaving(PIXEL, 0)), Some(at(5))), cable());
        assert_eq!(next(&home(), &ports(None, &[(OTHER, false)], on(PIXEL)), Some(at(5))), on(OTHER));
    }

    #[test]
    fn the_phone_in_use_stays_while_it_works_and_then_the_first_with_internet_takes_over() {
        let next = |phones: &[(u32, bool)]| next(&home(), &ports(None, phones, on(OTHER)), Some(at(0)));
        assert_eq!(next(&[(PIXEL, true), (OTHER, true)]), on(OTHER));
        assert_eq!(next(&[(PIXEL, true), (OTHER, false)]), on(PIXEL));
        assert_eq!(next(&[(PIXEL, false), (OTHER, false)]), on(OTHER));
    }

    #[test]
    fn only_a_line_with_no_internet_has_the_other_phones_checked() {
        let checked = |plugged, phones: &[(u32, bool)], line| checked(&home(), &ports(plugged, phones, line));
        assert_eq!(checked(Some(true), &[(PIXEL, false)], cable()), Vec::<u32>::new(), "a waiting phone");
        assert_eq!(checked(None, &[(PIXEL, true), (OTHER, false)], on(PIXEL)), Vec::<u32>::new());
        assert_eq!(checked(None, &[(PIXEL, false), (OTHER, false)], on(PIXEL)), vec![OTHER]);
    }

    #[test]
    fn mobile_internet_alone_goes_over_a_phone_whatever_the_ports_see_and_turned_off_over_none() {
        let seen = ports(Some(true), &[(PIXEL, true)], cable());
        let mut state = home();
        state.set_internet(Internet { port: None, mobile: true });
        assert_eq!(next(&state, &seen, Some(at(0))), on(PIXEL));
        for port in [None, Some(1)] {
            state.set_internet(Internet { port, mobile: false });
            let seen = ports(Some(false), &[(PIXEL, true), (OTHER, false)], on(PIXEL));
            assert_eq!((next(&state, &seen, Some(at(0))), checked(&state, &seen)), (cable(), vec![]));
        }
    }
}
