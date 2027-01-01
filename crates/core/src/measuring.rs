//! A walk through the home with a phone, to measure the Wi-Fi for the heatmaps (#421): what is taken from
//! what the phone and its access point hear of each other, and when a place is done. No network and no
//! clock here: the engine asks, and says when ([`crate::engine`]).
//!
//! - **The phone is asked about each channel** an access point is on ([`Walk::asks`], #522), until it told of
//!   every radio, or was asked [`TIMES`] about those it doesn't hear. It is asked for its own last scan as
//!   well, for a phone that won't look when asked.
//! - **What the phone told** is what counts, for every radio it told of, once it heard it standing there.
//!   Its own last scan may be of a place it left. Each answer has the time it was heard, by a clock that isn't the
//!   router's, but runs as fast. The smallest difference seen between that clock and the router's tells
//!   when it was heard, to within the time between two questions.
//! - **What the access point hears of the phone** stands in for the radio the phone is on, until the phone
//!   tells of it, and is marked as such ([`HeardBy`]).
//! - **Everything else is not measured.** That is never the same as no signal.
//! - **A place left before it is done** isn't kept: whoever measures was told to hold still, and cancelled.
//! - **Someone may walk on** while the page follows the phone ([`Walk::carry`], #523). What the phone heard is
//!   then of where it was when it heard it, and a place is in the middle of what it heard there.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::Duration,
};

use tokio::time::Instant;
use wrenway_adoption::{Heard, Question};

use crate::{
    resources::{Band, HeardBy, MeasuredSignal, MeasuringPlace, Spot},
    state::InfrastructureId,
};

/// How long someone stands at a place at least.
pub const STANDS: Duration = Duration::from_secs(5);
/// How long a place waits for a phone that has told nothing yet on this walk.
const NEVER_TOLD: Duration = Duration::from_secs(10);
/// How long it waits for one that has: one that won't look when asked may scan every half minute or so.
const TELLS_LATE: Duration = Duration::from_secs(30);

/// How often the phone is asked about a channel at a place before the radios it doesn't tell of there are
/// out of reach. The phone tried missed one in ten.
const TIMES: u32 = 3;
/// How many questions it is asked at a time: few, so that what it tells is soon known.
const AT_A_TIME: usize = 2;

/// How far apart places are measured while someone walks, in parts of the plan's width and height: about a
/// metre in a home. So a walk back and forth leaves a place here and there, and not hundreds.
const APART: f64 = 0.08;
/// How far someone may have walked from where something was heard for it to be of the same place.
const FAR: f64 = 0.25;
/// How long the phone's way is remembered, and how far apart in time two points of it may be to tell where
/// it was between them. Its page tells twice a second.
const WAY: Duration = Duration::from_secs(60);
const BETWEEN: Duration = Duration::from_secs(2);

/// The access points' radios, by BSSID, each with the question that is about it.
pub type Radios = BTreeMap<String, ((InfrastructureId, Band), Question)>;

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
    /// Where it is, or where the phone is just now when it is carried along.
    spot: Spot,
    /// Whether whoever measures walks on.
    walks: bool,
    since: Instant,
    done: bool,
    /// What was heard, and where the phone was then. By BSSID: whose radio it is may be known only later, once its
    /// access point is signed in to.
    phone: BTreeMap<String, (i32, Spot)>,
    /// How often the phone answered each question here.
    answered: BTreeMap<Question, u32>,
    access_point: BTreeMap<(InfrastructureId, Band), Vec<(i32, Spot)>>,
}

impl Standing {
    fn new(spot: Spot, walks: bool, now: Instant) -> Standing {
        Standing {
            spot,
            walks,
            since: now,
            done: false,
            phone: BTreeMap::new(),
            answered: BTreeMap::new(),
            access_point: BTreeMap::new(),
        }
    }

    /// The phone is carried on to `spot`: what was heard far from there is of another place.
    fn carried(&mut self, spot: Spot) {
        let heard = self.phone.len();
        self.phone.retain(|_, (_, at)| apart(at, &spot) < FAR);
        if self.phone.len() < heard {
            self.answered.clear();
        }
        self.access_point.retain(|_, heard| {
            heard.retain(|(_, at)| apart(at, &spot) < FAR);
            !heard.is_empty()
        });
        self.spot = spot;
    }

    /// The place that was measured: where it is, or in the middle of where the phone heard what it told.
    fn place(&self, radios: &Radios) -> Spot {
        if !self.walks {
            return self.spot.clone();
        }
        let told = self.phone.iter().filter(|(bssid, _)| radios.contains_key(*bssid)).map(|(_, (_, at))| at);
        let mut heard: Vec<&Spot> = told.collect();
        if heard.is_empty() {
            heard = self.access_point.values().flatten().map(|(_, at)| at).collect();
        }
        let middle = |of: fn(&Spot) -> f64| heard.iter().map(|at| of(at)).sum::<f64>() / heard.len().max(1) as f64;
        Spot { plan: self.spot.plan.clone(), x: middle(|at| at.x), y: middle(|at| at.y) }
    }

    /// What the phone is still to be asked here, what it answered least first: about the channels of the
    /// radios it hasn't told of, and its own last scan.
    fn asks(&self, radios: &Radios) -> Vec<Question> {
        let mut asks: Vec<Question> = self.looks(radios).into_iter().chain([Question::LastScan]).collect();
        asks.sort_by_key(|question| self.times(question));
        asks
    }

    /// The channels of the radios the phone hasn't told of.
    fn looks(&self, radios: &Radios) -> BTreeSet<Question> {
        let untold = radios.iter().filter(|(bssid, _)| !self.phone.contains_key(*bssid));
        untold.map(|(_, (_, question))| *question).collect()
    }

    fn times(&self, question: &Question) -> u32 {
        self.answered.get(question).copied().unwrap_or_default()
    }

    /// What was heard here so far: what the phone told, and for a radio it told nothing of, the average
    /// of what the access point heard.
    fn signals(&self, radios: &Radios) -> Vec<MeasuredSignal> {
        // The loudest of an access point's radios on a band, where it has two.
        let mut phone: BTreeMap<&(InfrastructureId, Band), i32> = BTreeMap::new();
        for (bssid, (dbm, _)) in &self.phone {
            let Some((radio, _)) = radios.get(bssid) else { continue };
            let loudest = phone.entry(radio).or_insert(*dbm);
            *loudest = (*loudest).max(*dbm);
        }
        let mut signals: BTreeMap<&(InfrastructureId, Band), (i32, HeardBy)> = BTreeMap::new();
        for (radio, heard) in &self.access_point {
            let average = f64::from(heard.iter().map(|(dbm, _)| dbm).sum::<i32>()) / heard.len() as f64;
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

/// How far apart two places are, in parts of the plan's width and height.
fn apart(a: &Spot, b: &Spot) -> f64 {
    if a.plan == b.plan { (a.x - b.x).hypot(a.y - b.y) } else { f64::INFINITY }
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
    standing: Option<Standing>,
    /// Where the phone was carried along, and when; nowhere while that isn't known.
    way: VecDeque<(Instant, Option<Spot>)>,
    /// The places measured on the way.
    passed: Vec<Spot>,
}

impl Walk {
    pub fn new(now: Instant) -> Walk {
        Walk {
            began: now,
            clocks: BTreeMap::new(),
            radios: Radios::new(),
            told: None,
            standing: None,
            way: VecDeque::new(),
            passed: Vec::new(),
        }
    }

    /// The phone is at `spot` now, or at none that is to be measured.
    pub fn stand(&mut self, spot: Option<Spot>, now: Instant) {
        let stays = match &self.standing {
            Some(standing) => !standing.walks && Some(&standing.spot) == spot.as_ref(),
            None => spot.is_none(),
        };
        if stays {
            return;
        }
        self.standing = spot.map(|spot| Standing::new(spot, false, now));
    }

    /// The phone is carried along, and is at `spot` just now, or nobody can tell. Once a place is done the
    /// next one begins, away from every place that was measured on the way.
    pub fn carry(&mut self, spot: Option<Spot>, now: Instant) {
        self.way.push_back((now, spot.clone()));
        while self.way.front().is_some_and(|(at, _)| now.duration_since(*at) > WAY) {
            self.way.pop_front();
        }
        let Some(spot) = spot else {
            self.standing = None;
            return;
        };
        match &mut self.standing {
            Some(standing) if standing.walks && !standing.done && standing.spot.plan == spot.plan => {
                standing.carried(spot);
            }
            _ => {
                let away = self.passed.iter().all(|passed| apart(passed, &spot) >= APART);
                self.standing = away.then(|| Standing::new(spot, true, now));
            }
        }
    }

    /// Everything measured was removed: the places passed are measured again.
    pub fn start_over(&mut self) {
        self.passed.clear();
    }

    /// Where the phone was carried at `then`.
    fn was_at(&self, then: Instant) -> Option<Spot> {
        let after = self.way.partition_point(|(at, _)| *at <= then);
        let (from, before) = self.way.get(after.checked_sub(1)?)?;
        let before = before.as_ref()?;
        let Some((to, next)) = self.way.get(after) else {
            return (then.duration_since(*from) < BETWEEN).then(|| before.clone());
        };
        let next = next.as_ref().filter(|next| next.plan == before.plan)?;
        let between = to.duration_since(*from);
        let part = then.duration_since(*from).as_secs_f64() / between.as_secs_f64();
        let on = |from: f64, to: f64| from + (to - from) * part;
        (between < BETWEEN).then(|| Spot {
            plan: before.plan.clone(),
            x: on(before.x, next.x),
            y: on(before.y, next.y),
        })
    }

    /// What to ask the phone now.
    pub fn asks(&self) -> Vec<Question> {
        let standing = self.standing.as_ref().filter(|standing| !standing.done);
        let mut asks = standing.map_or(vec![Question::LastScan], |standing| standing.asks(&self.radios));
        asks.truncate(AT_A_TIME);
        asks
    }

    /// The phone was asked `questions` at `asked`, and `heard` is what came of it at `now`. The place it stands at is
    /// given once it is done. While `more` access points are signed in to, a radio nobody knows may be
    /// one of theirs, and is waited for.
    pub fn heard(
        &mut self,
        heard: &Heard,
        questions: &[Question],
        radios: &Radios,
        more: bool,
        asked: Instant,
        now: Instant,
    ) -> Option<Measured> {
        self.radios.extend(radios.clone());
        let told_before = self.told;
        let since = self.standing.as_ref().filter(|standing| !standing.done).map(|standing| standing.since);
        let mut fresh: BTreeMap<String, (i32, Spot)> = BTreeMap::new();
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
            let at = u64::try_from(heard_us).ok().map(|us| self.began + Duration::from_micros(us));
            let spot = at.filter(|_| here && told.signal_dbm < 0).and_then(|at| self.spot_at(at));
            fresh.extend(spot.map(|spot| (told.bssid.clone(), (told.signal_dbm, spot))));
        }
        let spot = self.spot_at(now);
        let standing = self.standing.as_mut().filter(|standing| !standing.done)?;
        standing.phone.extend(fresh);
        if heard.answered && asked >= standing.since {
            questions.iter().for_each(|question| *standing.answered.entry(*question).or_default() += 1);
        }
        if let Some((radio, _)) = radios.get(&heard.on)
            && asked >= standing.since
            && let Some(spot) = spot
        {
            let signals = heard.signal_dbm.iter().filter(|dbm| **dbm < 0).map(|dbm| (*dbm, spot.clone()));
            let signals: Vec<_> = signals.collect();
            if !signals.is_empty() {
                standing.access_point.entry(radio.clone()).or_default().extend(signals);
            }
        }
        let stood = now.duration_since(standing.since);
        let (known, unknown): (Vec<_>, Vec<_>) =
            standing.phone.keys().partition(|bssid| self.radios.contains_key(*bssid));
        let looked = standing.looks(&self.radios).iter().all(|question| standing.times(question) >= TIMES);
        let waits = match self.told {
            _ if !known.is_empty() && looked && (unknown.is_empty() || !more) => match standing.walks {
                true => Duration::ZERO,
                false => STANDS,
            },
            None => NEVER_TOLD,
            Some(_) => TELLS_LATE,
        };
        let signals = standing.signals(&self.radios);
        if stood < waits || signals.is_empty() {
            return None;
        }
        standing.done = true;
        let spot = standing.place(&self.radios);
        if standing.walks {
            self.passed.push(spot.clone());
        }
        Some(Measured { spot, signals })
    }

    /// Where what was heard at `then` is of: where they stand, or where the phone was carried then.
    fn spot_at(&self, then: Instant) -> Option<Spot> {
        let standing = self.standing.as_ref()?;
        if standing.walks { self.was_at(then) } else { Some(standing.spot.clone()) }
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
    use wrenway_adoption::{Band::Five, Told};

    use super::*;

    const ATTIC: &str = "0a:00:00:00:00:21";
    const HALL: &str = "0a:00:00:00:00:22";
    const ATTICS: Question = Question::Channel(Five, 36);
    const HALLS: Question = Question::Channel(Five, 44);

    fn radios() -> Radios {
        [(ATTIC, "3", ATTICS), (HALL, "4", HALLS)]
            .map(|(bssid, id, question)| (bssid.to_string(), ((InfrastructureId(id.into()), Band::Five), question)))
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

        /// It is carried from `from` at a steady pace, along the plan's width, `to` there at the second given.
        fn walks(&mut self, from: (u64, f64), to: (u64, f64)) {
            for half in from.0 * 2..=to.0 * 2 {
                let part = (half - from.0 * 2) as f64 / ((to.0 - from.0) * 2) as f64;
                let now = self.began + Duration::from_millis(half * 500);
                self.walk.carry(Some(spot(from.1 + (to.1 - from.1) * part)), now);
            }
        }

        fn standing(&self, seconds: u64) -> MeasuringPlace {
            self.walk.standing(self.at(seconds)).expect("it stands somewhere")
        }

        /// It is asked what the walk asks at `seconds`, and looks: what it was asked, and what comes of it.
        fn looks(&mut self, seconds: u64, hears: &[(&str, i32)]) -> (Vec<Question>, Option<Measured>) {
            let asked = self.walk.asks();
            let there =
                hears.iter().filter(|(bssid, _)| asked.contains(&radios()[*bssid].1)).copied().collect::<Vec<_>>();
            let measured = self.answers(&asked, seconds, seconds, &there, &radios(), false);
            (asked, measured)
        }

        /// It was asked about everything often enough at `seconds`, and tells what it heard at `scanned`.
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
            let asked = [ATTICS, HALLS].repeat(TIMES as usize);
            self.answers(&asked, seconds, scanned, hears, radios, more)
        }

        fn answers(
            &mut self,
            asked: &[Question],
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
                answered: true,
                told: told.collect(),
            };
            self.walk.heard(&heard, asked, radios, more, self.at(seconds), self.at(seconds))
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
        assert_eq!((so_far.done, so_far.seconds_left), (false, 24));

        let done = phone.tells(13, 12, &[(ATTIC, -44), (HALL, -71)]);

        assert_eq!(signals(done), [("3".into(), -44, HeardBy::Phone), ("4".into(), -71, HeardBy::Phone)]);
        assert_eq!(phone.tells(20, 19, &[(ATTIC, -80)]), None, "it is done once");
        let standing = phone.standing(20);
        assert_eq!((standing.done, standing.seconds_left), (true, 0));
    }

    #[test]
    fn the_phone_is_asked_about_each_channel_until_it_told_of_every_radio() {
        let hears = [(ATTIC, -44), (HALL, -71)];
        let mut phone = Phone::new();
        assert_eq!(phone.looks(1, &[]).0, [Question::LastScan], "it stands nowhere, and nothing is known");
        phone.looks(2, &[]);
        phone.stands(0.2, 5);
        let (asked, done) = phone.looks(6, &[(ATTIC, -40)]);
        assert_eq!((asked, done), (vec![ATTICS, HALLS], None));
        assert_eq!(
            phone.looks(8, &hears),
            (vec![Question::LastScan, ATTICS], None),
            "how old the first was isn't known"
        );
        let (asked, done) = phone.looks(10, &hears);
        assert_eq!(asked, [HALLS, Question::LastScan], "not about the one it told of");
        assert_eq!(signals(done), [("3".into(), -44, HeardBy::Phone), ("4".into(), -71, HeardBy::Phone)]);
        assert_eq!(phone.looks(12, &hears).0, [Question::LastScan]);
    }

    #[test]
    fn a_radio_it_was_asked_about_three_times_is_out_of_reach() {
        let hears = [(ATTIC, -44)];
        let mut phone = Phone::new();
        phone.tells(1, 0, &hears);
        phone.stands(0.2, 5);
        let times: Vec<_> = (3..)
            .map(|n| n * 2)
            .map_while(|seconds| match phone.looks(seconds, &hears) {
                (asked, None) => Some(asked.contains(&HALLS)),
                (_, Some(done)) => {
                    assert_eq!(signals(Some(done)), [("3".into(), -44, HeardBy::Phone)]);
                    None
                }
            })
            .collect();
        assert_eq!(times, [true, true], "done the third time, within ten seconds");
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
    fn one_that_scans_too_seldom_is_waited_for_half_a_minute() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 5);
        assert_eq!(phone.tells(34, 0, &[(ATTIC, -30)]), None);
        assert_eq!(signals(phone.tells(35, 0, &[(ATTIC, -30)])), [("3".into(), -41, HeardBy::AccessPoint)]);
    }

    #[test]
    fn a_place_left_before_it_is_done_is_measured_from_the_start_again() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 5);
        phone.tells(7, 0, &[(ATTIC, -30)]);
        phone.stands(0.2, 8);
        assert_eq!(phone.standing(8).seconds_left, 27, "it stays");
        phone.walk.stand(None, phone.at(12));
        assert_eq!(phone.walk.standing(phone.at(12)), None);
        phone.stands(0.2, 13);
        let again = phone.standing(13);
        assert_eq!((again.signals, again.seconds_left), (vec![], 30));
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
    fn on_a_walk_a_place_is_in_the_middle_of_where_the_phone_heard_it() {
        let mut phone = Phone::new();
        phone.tells(1, 1, &[(ATTIC, -30), (HALL, -90)]);
        phone.walks((2, 0.2), (4, 0.3));
        assert_eq!(phone.answers(&[ATTICS], 4, 3, &[(ATTIC, -44)], &radios(), false), None);
        phone.walks((5, 0.35), (7, 0.45));
        // Told of at 7, heard at 6, where it was at 0.4.
        let done = phone.answers(&[HALLS], 7, 6, &[(HALL, -71)], &radios(), false).expect("nobody has to stand still");
        assert!((done.spot.x - (0.25 + 0.4) / 2.0).abs() < 0.001, "{:?}", done.spot);
        assert_eq!(signals(Some(done)), [("3".into(), -44, HeardBy::Phone), ("4".into(), -71, HeardBy::Phone)]);

        phone.walks((8, 0.4), (9, 0.38));
        assert_eq!(phone.walk.standing(phone.at(9)), None, "too near the one before");
        phone.walk.start_over();
        phone.walks((10, 0.38), (11, 0.38));
        assert!(phone.walk.standing(phone.at(11)).is_some());
    }

    #[test]
    fn on_a_walk_what_was_heard_far_from_here_is_heard_again() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.walks((2, 0.1), (4, 0.1));
        phone.answers(&[ATTICS], 4, 3, &[(ATTIC, -44)], &radios(), false);
        phone.walks((5, 0.1), (9, 0.6));
        assert_eq!(phone.answers(&[HALLS], 9, 8, &[(HALL, -71)], &radios(), false), None);
        assert_eq!(phone.walk.asks(), [ATTICS, Question::LastScan]);
    }

    #[test]
    fn on_a_walk_nothing_counts_from_where_nobody_knows_it_was() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.walks((2, 0.2), (4, 0.2));
        phone.walk.carry(None, phone.at(5));
        assert_eq!(phone.walk.standing(phone.at(5)), None);
        assert_eq!(phone.tells(6, 5, &[(ATTIC, -44), (HALL, -71)]), None);
        phone.walks((8, 0.3), (9, 0.3));
        assert_eq!(phone.tells(9, 6, &[(ATTIC, -44), (HALL, -71)]), None, "from while it was lost");
        assert_eq!(signals(phone.tells(10, 9, &[(ATTIC, -44), (HALL, -71)])).len(), 2);
    }

    #[test]
    fn whoever_stops_the_walk_stands_where_they_tap() {
        let mut phone = Phone::new();
        phone.tells(1, 0, &[(ATTIC, -30)]);
        phone.walks((2, 0.2), (4, 0.2));
        phone.stands(0.2, 5);
        assert_eq!(phone.standing(5).seconds_left, 30);
        assert_eq!(phone.tells(7, 6, &[(ATTIC, -44), (HALL, -71)]), None, "five seconds, as ever");
        assert_eq!(phone.tells(10, 9, &[(ATTIC, -44), (HALL, -71)]).expect("done").spot, spot(0.2));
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
