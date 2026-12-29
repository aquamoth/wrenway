//! A walk through the home with a phone, to measure the Wi-Fi for the heatmaps (#421): what is taken from
//! what the phone and its access point hear of each other, and when a place is done. No network and no
//! clock here: the engine asks, and says when ([`crate::engine`]).
//!
//! - **What the phone told** is what counts, for every radio it told of, once it heard it standing there.
//!   A phone answers with what it heard at its own last scan, which it does every so often, so an answer
//!   may be of a place it left. Each answer has the time it was heard, by a clock that isn't the
//!   router's, but runs as fast. The smallest difference seen between that clock and the router's tells
//!   when it was heard, to within the time between two questions.
//! - **What the access point hears of the phone** stands in for the radio the phone is on, until the phone
//!   tells of it, and is marked as such ([`HeardBy`]).
//! - **Everything else is not measured.** That is never the same as no signal.

use std::{collections::BTreeMap, time::Duration};

use tokio::time::Instant;
use wrenway_adoption::Heard;

use crate::{
    resources::{Band, HeardBy, MeasuredSignal, Spot},
    state::InfrastructureId,
};

/// How long someone stands at a place at least.
pub const STANDS: Duration = Duration::from_secs(5);
/// How long a place waits for a phone that has told nothing yet on this walk.
const NEVER_TOLD: Duration = Duration::from_secs(10);
/// How long it waits for one that has: some scan only every half minute or so.
const TELLS_LATE: Duration = Duration::from_secs(30);

/// The access points' radios, by BSSID.
pub type Radios = BTreeMap<String, (InfrastructureId, Band)>;

/// What is known of the clock a radio's answers carry.
struct Clock {
    /// The time of the first answer: how old that one is nobody can tell.
    first_us: Option<i128>,
    last_us: i128,
    /// The smallest difference to the router's clock.
    least_us: i128,
}

/// A place that is being measured, or was.
struct Standing {
    spot: Spot,
    since: Instant,
    done: bool,
    phone: BTreeMap<(InfrastructureId, Band), i32>,
    access_point: BTreeMap<(InfrastructureId, Band), Vec<i32>>,
}

impl Standing {
    /// What was heard here so far: what the phone told, and for a radio it told nothing of, the average
    /// of what the access point heard.
    fn signals(&self) -> Vec<MeasuredSignal> {
        let mut signals: BTreeMap<&(InfrastructureId, Band), (i32, HeardBy)> = BTreeMap::new();
        for (radio, heard) in &self.access_point {
            let average = f64::from(heard.iter().sum::<i32>()) / heard.len() as f64;
            signals.insert(radio, (average.round() as i32, HeardBy::AccessPoint));
        }
        signals.extend(self.phone.iter().map(|(radio, dbm)| (radio, (*dbm, HeardBy::Phone))));
        signals
            .into_iter()
            .map(|((access_point, band), (signal_dbm, heard_by))| MeasuredSignal {
                access_point: access_point.clone(),
                band: *band,
                signal_dbm,
                heard_by,
            })
            .collect()
    }
}

/// A place measured, to be kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    pub spot: Spot,
    pub signals: Vec<MeasuredSignal>,
}

/// One phone's walk.
pub struct Walk {
    began: Instant,
    clocks: BTreeMap<String, Clock>,
    /// When the phone last told anything with its time.
    told: Option<Instant>,
    standing: Option<Standing>,
}

impl Walk {
    pub fn new(now: Instant) -> Walk {
        Walk { began: now, clocks: BTreeMap::new(), told: None, standing: None }
    }

    /// The phone is at `spot` now, or at none that is to be measured. The place it leaves is given, if it
    /// wasn't done but was long enough there to have heard something.
    pub fn stand(&mut self, spot: Option<Spot>, now: Instant) -> Option<Measured> {
        if self.standing.as_ref().map(|standing| &standing.spot) == spot.as_ref() {
            return None;
        }
        let standing =
            |spot| Standing { spot, since: now, done: false, phone: BTreeMap::new(), access_point: BTreeMap::new() };
        let left = std::mem::replace(&mut self.standing, spot.map(standing))?;
        let signals = left.signals();
        let counts = !left.done && now.duration_since(left.since) >= STANDS && !signals.is_empty();
        counts.then_some(Measured { spot: left.spot, signals })
    }

    /// The phone was asked at `asked`, and `heard` is what came of it at `now`. The place it stands at is
    /// given once it is done.
    pub fn heard(&mut self, heard: &Heard, radios: &Radios, asked: Instant, now: Instant) -> Option<Measured> {
        let told_before = self.told;
        let since = self.standing.as_ref().filter(|standing| !standing.done).map(|standing| standing.since);
        // The loudest of an access point's radios on a band, where it has two.
        let mut fresh: BTreeMap<(InfrastructureId, Band), i32> = BTreeMap::new();
        for told in &heard.told {
            let Some(heard_at_us) = told.heard_at_us.map(i128::from) else { continue };
            let answered = now.checked_sub(Duration::from_millis(told.answered_ago_ms)).unwrap_or(now);
            let answered_us = answered.saturating_duration_since(self.began).as_micros() as i128;
            self.told = Some(answered.max(self.told.unwrap_or(answered)));
            let behind = answered_us - heard_at_us;
            let clock = self.clocks.entry(told.bssid.clone()).or_insert_with(|| Clock {
                // One that wasn't among the last answers was heard since then.
                first_us: told_before.is_none().then_some(heard_at_us),
                last_us: heard_at_us,
                least_us: behind,
            });
            if heard_at_us < clock.last_us {
                // It started over, as after a restart.
                *clock = Clock { first_us: Some(heard_at_us), last_us: heard_at_us, least_us: behind };
            }
            clock.last_us = heard_at_us;
            clock.least_us = clock.least_us.min(behind);
            let heard_us = heard_at_us + clock.least_us;
            let here = since.is_some_and(|since| {
                heard_us >= since.saturating_duration_since(self.began).as_micros() as i128
                    && clock.first_us.is_none_or(|first| heard_at_us > first)
            });
            if let Some(radio) = radios.get(&told.bssid).filter(|_| here && told.signal_dbm < 0) {
                let loudest = fresh.entry(radio.clone()).or_insert(told.signal_dbm);
                *loudest = (*loudest).max(told.signal_dbm);
            }
        }
        let standing = self.standing.as_mut().filter(|standing| !standing.done)?;
        standing.phone.extend(fresh);
        if let Some(radio) = radios.get(&heard.on)
            && asked >= standing.since
        {
            let signals = heard.signal_dbm.iter().copied().filter(|dbm| *dbm < 0).peekable();
            let mut signals = signals;
            if signals.peek().is_some() {
                standing.access_point.entry(radio.clone()).or_default().extend(signals);
            }
        }
        let stood = now.duration_since(standing.since);
        let waits = match (standing.phone.is_empty(), self.told) {
            (false, _) => STANDS,
            (true, None) => NEVER_TOLD,
            (true, Some(_)) => TELLS_LATE,
        };
        let signals = standing.signals();
        if stood < waits || signals.is_empty() {
            return None;
        }
        standing.done = true;
        Some(Measured { spot: standing.spot.clone(), signals })
    }

    /// Where the phone stands, what was heard there so far, and whether that is done.
    pub fn standing(&self) -> Option<(&Spot, Vec<MeasuredSignal>, bool)> {
        self.standing.as_ref().map(|standing| (&standing.spot, standing.signals(), standing.done))
    }
}

#[cfg(test)]
mod tests {
    use wrenway_adoption::Told;

    use super::*;

    const ATTIC: &str = "0a:00:00:00:00:21";
    const HALL: &str = "0a:00:00:00:00:22";

    fn radios() -> Radios {
        [(ATTIC, "3"), (HALL, "4")]
            .map(|(bssid, id)| (bssid.to_string(), (InfrastructureId(id.into()), Band::Five)))
            .into()
    }

    fn spot(x: f64) -> Spot {
        Spot { plan: "ground".into(), x, y: 0.5 }
    }

    /// A phone on the attic's access point, heard there at -40, whose clock is 1000 s ahead.
    struct Phone {
        began: Instant,
        walk: Walk,
    }

    impl Phone {
        fn new() -> Phone {
            let began = Instant::now();
            Phone { began, walk: Walk::new(began) }
        }

        fn at(&self, seconds: u64) -> Instant {
            self.began + Duration::from_secs(seconds)
        }

        fn stands(&mut self, x: f64, seconds: u64) -> Option<Measured> {
            self.walk.stand(Some(spot(x)), self.at(seconds))
        }

        /// It is asked at `seconds`, and tells what it heard at `scanned`.
        fn tells(&mut self, seconds: u64, scanned: u64, hears: &[(&str, i32)]) -> Option<Measured> {
            let told = hears.iter().map(|(bssid, signal_dbm)| Told {
                bssid: (*bssid).into(),
                signal_dbm: *signal_dbm,
                heard_at_us: Some((1000 + scanned) * 1_000_000),
                answered_ago_ms: 0,
            });
            let heard = Heard { on: ATTIC.into(), signal_dbm: vec![-40, -42], active: true, told: told.collect() };
            self.walk.heard(&heard, &radios(), self.at(seconds), self.at(seconds))
        }
    }

    fn signals(measured: Option<Measured>) -> Vec<(String, i32, HeardBy)> {
        let measured = measured.expect("done");
        measured.signals.into_iter().map(|s| (s.access_point.0, s.signal_dbm, s.heard_by)).collect()
    }

    #[test]
    fn what_the_phone_heard_before_it_stood_there_doesnt_count_and_what_it_hears_there_does() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30), (HALL, -90)]);
        phone.stands(0.2, 5);
        assert_eq!(phone.tells(6, 0, &[(ATTIC, -30), (HALL, -90)]), None, "from its last scan, elsewhere");
        assert_eq!(phone.tells(11, 0, &[(ATTIC, -30), (HALL, -90)]), None, "still waiting for it to scan");
        let (_, so_far, done) = phone.walk.standing().unwrap();
        assert_eq!((so_far.len(), so_far[0].heard_by, done), (1, HeardBy::AccessPoint, false));

        let done = phone.tells(13, 12, &[(ATTIC, -44), (HALL, -71)]);

        assert_eq!(signals(done), [("3".into(), -44, HeardBy::Phone), ("4".into(), -71, HeardBy::Phone)]);
        assert_eq!(phone.tells(20, 19, &[(ATTIC, -80)]), None, "it is done once");
        assert!(phone.walk.standing().unwrap().2);
    }

    #[test]
    fn it_stands_five_seconds_though_the_phone_told_at_once() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 5);
        assert_eq!(phone.tells(7, 6, &[(ATTIC, -44)]), None);
        assert_eq!(signals(phone.tells(10, 6, &[(ATTIC, -44)])), [("3".into(), -44, HeardBy::Phone)]);
    }

    #[test]
    fn how_old_the_first_answer_is_nobody_can_tell() {
        let mut phone = Phone::new();
        phone.stands(0.2, 0);
        assert_eq!(phone.tells(6, 1, &[(ATTIC, -30)]), None, "it may be from before");
        assert_eq!(signals(phone.tells(8, 7, &[(ATTIC, -44)])), [("3".into(), -44, HeardBy::Phone)]);
    }

    #[test]
    fn an_access_point_it_comes_near_counts_at_once() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 5);
        assert_eq!(phone.tells(6, 0, &[(ATTIC, -30)]), None);
        assert_eq!(phone.walk.standing().unwrap().1.len(), 1);
        let done = signals(phone.tells(11, 10, &[(ATTIC, -30), (HALL, -60)]));
        assert_eq!(done, [("3".into(), -30, HeardBy::Phone), ("4".into(), -60, HeardBy::Phone)]);
    }

    #[test]
    fn a_phone_that_tells_nothing_is_heard_by_its_access_point_alone() {
        let mut phone = Phone::new();
        phone.stands(0.2, 0);
        assert_eq!(phone.tells(5, 0, &[]), None);
        assert_eq!(signals(phone.tells(10, 0, &[])), [("3".into(), -41, HeardBy::AccessPoint)]);
    }

    #[test]
    fn one_that_scans_too_seldom_is_waited_for_half_a_minute() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 5);
        assert_eq!(phone.tells(34, 0, &[(ATTIC, -30)]), None);
        assert_eq!(signals(phone.tells(35, 0, &[(ATTIC, -30)])), [("3".into(), -41, HeardBy::AccessPoint)]);
    }

    #[test]
    fn a_place_left_early_is_kept_only_if_it_was_stood_at() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 5);
        phone.tells(7, 0, &[(ATTIC, -30)]);
        assert_eq!(phone.stands(0.2, 8), None, "it stays");
        let left = phone.stands(0.4, 11);
        assert_eq!(left.as_ref().unwrap().spot, spot(0.2));
        assert_eq!(signals(left), [("3".into(), -41, HeardBy::AccessPoint)]);
        phone.tells(12, 0, &[(ATTIC, -30)]);
        assert_eq!(phone.stands(0.6, 13), None, "two seconds");
        assert_eq!(phone.walk.stand(None, phone.at(30)), None, "nothing heard");
        assert!(phone.walk.standing().is_none());
    }

    #[test]
    fn a_clock_that_starts_over_is_learned_again() {
        let mut phone = Phone::new();
        phone.tells(500, 499, &[(ATTIC, -30)]);
        phone.stands(0.2, 505);
        assert_eq!(phone.tells(511, 2, &[(ATTIC, -31)]), None);
        assert_eq!(signals(phone.tells(513, 4, &[(ATTIC, -44)])), [("3".into(), -44, HeardBy::Phone)]);
    }

    #[test]
    fn a_radio_that_is_none_of_the_routers_is_left_out() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[("0a:00:00:00:00:99", -30)]);
        phone.stands(0.2, 5);
        phone.tells(8, 7, &[("0a:00:00:00:00:99", -30)]);
        assert_eq!(phone.walk.standing().unwrap().1.len(), 1, "what its own access point hears");
    }
}
