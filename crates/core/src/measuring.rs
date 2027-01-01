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
//! - **A phone that scanned too long ago is sent off** ([`Walk::wants_scan`], #522), once at each place, since
//!   it scans to join again. Only one that tells what it hears at all, and that has been on its access point
//!   for a while ([`SETTLED`]).
//! - **Everything else is not measured.** That is never the same as no signal.
//! - **A place left before it is done** isn't kept: whoever measures was told to hold still, and cancelled.

use std::{collections::BTreeMap, time::Duration};

use tokio::time::Instant;
use wrenway_adoption::Heard;

use crate::{
    resources::{Band, HeardBy, MeasuredSignal, MeasuringPlace, Spot},
    state::InfrastructureId,
};

/// How long someone stands at a place at least.
pub const STANDS: Duration = Duration::from_secs(5);
/// How long a place waits for a phone that has told nothing yet on this walk.
const NEVER_TOLD: Duration = Duration::from_secs(10);
/// How long a phone has been on a radio before it is sent off it. Android holds a drop within 30 seconds of
/// joining against the access point, and after three keeps away from it for five minutes
/// (`WifiBlocklistMonitor`).
const SETTLED: Duration = Duration::from_secs(35);
/// How long it may be silent before it may have left and joined again.
const LEFT: Duration = Duration::from_secs(6);
/// How long a place waits for a phone that tells: it may have to settle first, and then it is away for some.
const TELLS_LATE: Duration = Duration::from_secs(45);
/// How long a phone that was sent off may take to come back before it is missed.
const COMES_BACK: Duration = Duration::from_secs(25);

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
    /// When the phone was sent off here, to scan.
    sent_off: Option<Instant>,
    /// By BSSID: whose radio it is may be known only later, once its access point is signed in to.
    phone: BTreeMap<String, i32>,
    access_point: BTreeMap<(InfrastructureId, Band), Vec<i32>>,
}

impl Standing {
    /// What was heard here so far: what the phone told, and for a radio it told nothing of, the average
    /// of what the access point heard.
    fn signals(&self, radios: &Radios) -> Vec<MeasuredSignal> {
        // The loudest of an access point's radios on a band, where it has two.
        let mut phone: BTreeMap<&(InfrastructureId, Band), i32> = BTreeMap::new();
        for (bssid, dbm) in &self.phone {
            let Some(radio) = radios.get(bssid) else { continue };
            let loudest = phone.entry(radio).or_insert(*dbm);
            *loudest = (*loudest).max(*dbm);
        }
        let mut signals: BTreeMap<&(InfrastructureId, Band), (i32, HeardBy)> = BTreeMap::new();
        for (radio, heard) in &self.access_point {
            let average = f64::from(heard.iter().sum::<i32>()) / heard.len() as f64;
            signals.insert(radio, (average.round() as i32, HeardBy::AccessPoint));
        }
        signals.extend(phone.into_iter().map(|(radio, dbm)| (radio, (dbm, HeardBy::Phone))));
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
    /// Every radio known on this walk, one whose access point fails meanwhile too.
    radios: Radios,
    /// When the phone last told anything with its time.
    told: Option<Instant>,
    /// The radio the phone is on, since when that is known, and when it was last heard there.
    on: Option<(String, Instant, Instant)>,
    standing: Option<Standing>,
}

impl Walk {
    pub fn new(now: Instant) -> Walk {
        Walk { began: now, clocks: BTreeMap::new(), radios: Radios::new(), told: None, on: None, standing: None }
    }

    /// The phone is at `spot` now, or at none that is to be measured.
    pub fn stand(&mut self, spot: Option<Spot>, now: Instant) {
        if self.standing.as_ref().map(|standing| &standing.spot) == spot.as_ref() {
            return;
        }
        let standing = |spot| Standing {
            spot,
            since: now,
            done: false,
            sent_off: None,
            phone: BTreeMap::new(),
            access_point: BTreeMap::new(),
        };
        self.standing = spot.map(standing);
    }

    /// Whether the phone is to be sent off now, to scan: it told nothing yet of what it hears where it stands,
    /// but does tell, and won't mind.
    pub fn wants_scan(&self, now: Instant) -> bool {
        let waits = |standing: &Standing| !standing.done && standing.sent_off.is_none() && standing.phone.is_empty();
        let settled = self.on.as_ref().is_some_and(|(_, since, _)| now.duration_since(*since) >= SETTLED);
        settled && self.told.is_some() && self.standing.as_ref().is_some_and(waits)
    }

    /// Whether the phone was sent off a moment ago, and may be on no access point yet.
    pub fn is_coming_back(&self, now: Instant) -> bool {
        let sent_off = self.standing.as_ref().and_then(|standing| standing.sent_off);
        sent_off.is_some_and(|sent_off| now.duration_since(sent_off) < COMES_BACK)
    }

    /// The phone was asked at `asked`, and `heard` is what came of it at `now`. The place it stands at is
    /// given once it is done. While `more` access points are signed in to, a radio nobody knows may be
    /// one of theirs, and is waited for.
    pub fn heard(
        &mut self,
        heard: &Heard,
        radios: &Radios,
        more: bool,
        asked: Instant,
        now: Instant,
    ) -> Option<Measured> {
        self.radios.extend(radios.clone());
        self.on = (!heard.sent_off).then(|| match self.on.take() {
            Some((on, since, last)) if on == heard.on && now.duration_since(last) < LEFT => (on, since, now),
            _ => (heard.on.clone(), now, now),
        });
        let told_before = self.told;
        let since = self.standing.as_ref().filter(|standing| !standing.done).map(|standing| standing.since);
        let mut fresh: BTreeMap<String, i32> = BTreeMap::new();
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
            if here && told.signal_dbm < 0 {
                fresh.insert(told.bssid.clone(), told.signal_dbm);
            }
        }
        let standing = self.standing.as_mut().filter(|standing| !standing.done)?;
        standing.phone.extend(fresh);
        if heard.sent_off {
            standing.sent_off = Some(now);
        }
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
        let (known, unknown): (Vec<_>, Vec<_>) =
            standing.phone.keys().partition(|bssid| self.radios.contains_key(*bssid));
        let waits = match self.told {
            _ if !known.is_empty() && (unknown.is_empty() || !more) => STANDS,
            None => NEVER_TOLD,
            Some(_) => TELLS_LATE,
        };
        let signals = standing.signals(&self.radios);
        if stood < waits || signals.is_empty() {
            return None;
        }
        standing.done = true;
        Some(Measured { spot: standing.spot.clone(), signals })
    }

    /// Where the phone stands, and how that goes.
    pub fn standing(&self, now: Instant) -> Option<MeasuringPlace> {
        self.standing.as_ref().map(|standing| {
            let left = match standing.done {
                true => Duration::ZERO,
                false => TELLS_LATE.saturating_sub(now.duration_since(standing.since)),
            };
            MeasuringPlace {
                spot: standing.spot.clone(),
                signals: standing.signals(&self.radios),
                done: standing.done,
                seconds_left: left.as_secs_f64().ceil() as u32,
            }
        })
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

        fn stands(&mut self, x: f64, seconds: u64) {
            self.walk.stand(Some(spot(x)), self.at(seconds));
        }

        fn standing(&self, seconds: u64) -> MeasuringPlace {
            self.walk.standing(self.at(seconds)).expect("it stands somewhere")
        }

        /// It is asked every second from `from` up to `to`, and tells what it heard at `scanned`.
        fn stays(&mut self, from: u64, to: u64, scanned: u64, hears: &[(&str, i32)]) {
            (from..=to).for_each(|seconds| assert_eq!(self.tells(seconds, scanned, hears), None));
        }

        fn is_sent_off(&mut self, seconds: u64) {
            let (told, at) = (Vec::new(), self.at(seconds));
            let heard = Heard { on: ATTIC.into(), signal_dbm: vec![-40], active: false, told, sent_off: true };
            assert_eq!(self.walk.heard(&heard, &radios(), false, at, at), None);
        }

        /// It is asked at `seconds`, and tells what it heard at `scanned`.
        fn tells(&mut self, seconds: u64, scanned: u64, hears: &[(&str, i32)]) -> Option<Measured> {
            self.tells_while(seconds, scanned, hears, &radios(), false)
        }

        fn tells_while(
            &mut self,
            seconds: u64,
            scanned: u64,
            hears: &[(&str, i32)],
            radios: &Radios,
            more: bool,
        ) -> Option<Measured> {
            let told = hears.iter().map(|(bssid, signal_dbm)| Told {
                bssid: (*bssid).into(),
                signal_dbm: *signal_dbm,
                heard_at_us: Some((1000 + scanned) * 1_000_000),
                answered_ago_ms: 0,
            });
            let heard = Heard {
                on: ATTIC.into(),
                signal_dbm: vec![-40, -42],
                active: true,
                told: told.collect(),
                sent_off: false,
            };
            self.walk.heard(&heard, radios, more, self.at(seconds), self.at(seconds))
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
        let so_far = phone.standing(11);
        assert_eq!((so_far.signals.len(), so_far.signals[0].heard_by), (1, HeardBy::AccessPoint));
        assert_eq!((so_far.done, so_far.seconds_left), (false, 39));

        let done = phone.tells(13, 12, &[(ATTIC, -44), (HALL, -71)]);

        assert_eq!(signals(done), [("3".into(), -44, HeardBy::Phone), ("4".into(), -71, HeardBy::Phone)]);
        assert_eq!(phone.tells(20, 19, &[(ATTIC, -80)]), None, "it is done once");
        let standing = phone.standing(20);
        assert_eq!((standing.done, standing.seconds_left), (true, 0));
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
        assert_eq!(phone.standing(6).signals.len(), 1);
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
    fn one_that_scans_too_seldom_is_waited_for_three_quarters_of_a_minute() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 5);
        assert_eq!(phone.tells(49, 0, &[(ATTIC, -30)]), None);
        assert_eq!(signals(phone.tells(50, 0, &[(ATTIC, -30)])), [("3".into(), -41, HeardBy::AccessPoint)]);
    }

    #[test]
    fn a_phone_that_scanned_too_long_ago_is_sent_off_once_at_each_place() {
        let mut phone = Phone::new();
        let wants = |phone: &Phone, seconds| phone.walk.wants_scan(phone.at(seconds));
        phone.stays(0, 36, 0, &[]);
        phone.stands(0.2, 36);
        assert!(!wants(&phone, 36), "it tells nothing, and wouldn't after a scan either");
        phone.tells(37, 0, &[(ATTIC, -30)]);
        assert!(wants(&phone, 37));
        phone.is_sent_off(38);
        assert!(!wants(&phone, 39) && phone.walk.is_coming_back(phone.at(50)));
        assert!(!phone.walk.is_coming_back(phone.at(70)));
        assert_eq!(signals(phone.tells(43, 41, &[(ATTIC, -44), (HALL, -71)])).len(), 2);

        phone.stands(0.6, 50);
        phone.stays(45, 77, 41, &[(ATTIC, -44)]);
        assert!(!wants(&phone, 77), "it joined 34 seconds ago");
        phone.tells(78, 41, &[(ATTIC, -44)]);
        assert!(wants(&phone, 78));
        phone.tells(79, 78, &[(ATTIC, -50)]);
        assert!(!wants(&phone, 79), "it scanned by itself");
        phone.walk.stand(None, phone.at(80));
        assert!(!wants(&phone, 80));
    }

    #[test]
    fn a_phone_that_left_for_a_while_has_to_settle_again() {
        let mut phone = Phone::new();
        phone.stays(0, 40, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 40);
        assert!(phone.walk.wants_scan(phone.at(40)));
        phone.tells(50, 0, &[(ATTIC, -30)]);
        assert!(!phone.walk.wants_scan(phone.at(51)));
    }

    #[test]
    fn a_place_left_before_it_is_done_is_measured_from_the_start_again() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 5);
        phone.tells(7, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 8);
        assert_eq!(phone.standing(8).seconds_left, 42, "it stays");
        phone.walk.stand(None, phone.at(12));
        assert_eq!(phone.walk.standing(phone.at(12)), None);
        phone.stands(0.2, 13);
        let again = phone.standing(13);
        assert_eq!((again.signals, again.seconds_left), (vec![], 45));
    }

    #[test]
    fn an_access_point_still_signed_in_to_is_waited_for_when_the_phone_hears_it() {
        let attic = || radios().into_iter().filter(|(bssid, _)| bssid == ATTIC).collect::<Radios>();
        let hears = [(ATTIC, -44), (HALL, -71)];
        let mut phone = Phone::new();
        phone.tells_while(1, 0, &hears, &attic(), true);
        phone.stands(0.2, 5);
        assert_eq!(phone.tells_while(11, 10, &hears, &attic(), true), None);
        let done = signals(phone.tells_while(14, 10, &hears, &radios(), false));
        assert_eq!(done, [("3".into(), -44, HeardBy::Phone), ("4".into(), -71, HeardBy::Phone)]);

        phone.stands(0.4, 20);
        let done = signals(phone.tells_while(26, 25, &hears, &attic(), true));
        assert_eq!(done.len(), 2, "known, though it failed since");
        phone.stands(0.6, 30);
        let others = [(ATTIC, -44), ("0a:00:00:00:00:99", -50)];
        assert_eq!(signals(phone.tells_while(36, 35, &others, &radios(), false)).len(), 1, "nobody's");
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
        assert_eq!(phone.standing(8).signals.len(), 1, "what its own access point hears");
    }
}
