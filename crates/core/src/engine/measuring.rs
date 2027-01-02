//! A phone measures the Wi-Fi for the heatmaps (#421). While its page says so, about once a second, the
//! router asks every access point that can ([`crate::adoption::Registry::hearing_driver`]) what it and
//! the phone hear of each other, and keeps the phone awake to answer ([`Engine::keep_awake`]). What that
//! makes of the place the phone stands at is [`crate::measuring`]'s, and what is done is kept with the
//! floor plans.

use std::time::Duration;

use futures_util::future::join_all;
use tokio::{net::TcpStream, task::JoinSet, time::Instant};

use super::*;
use crate::{
    adoption::{Hearing, Question, Reach},
    engine::firmware::the_root,
    measuring::{Measured, Radios, Walk},
    resources::{HeardBy, MeasuredSignal, Measuring, MeasuringTrouble, Spot},
};

/// How long after the page last asked the phone is asked no more.
const GONE_AFTER: Duration = Duration::from_secs(12);
/// How often the phone is asked at most.
const ASKED_EVERY: Duration = Duration::from_secs(1);
/// How long an access point has to answer.
const ANSWERS_WITHIN: Duration = Duration::from_secs(10);
/// How long one has to be ready to ask: the first time, it may install what it asks with.
const READY_WITHIN: Duration = Duration::from_secs(180);
/// How long after one failed it is tried again.
const TRIED_AGAIN_AFTER: Duration = Duration::from_secs(10);
/// How long the phone is left alone between two things sent to keep it awake, and how long it has to answer
/// one.
const LEFT_ALONE: Duration = Duration::from_millis(40);
const WAKES_WITHIN: Duration = Duration::from_millis(500);
/// A port nobody listens on.
const DISCARD: u16 = 9;
/// How many times in a row the phone is found nowhere before that is said: it may be changing access
/// points.
const LOST_AFTER: u32 = 3;

/// A phone that measures.
pub(super) struct Asked {
    walk: Walk,
    /// When its page last asked.
    last: Instant,
    /// Where it is on the network.
    address: IpAddr,
    /// The access points that can measure, as the last look found them.
    access_points: Vec<InfrastructureId>,
    on: Option<MeasuredSignal>,
    trouble: Option<MeasuringTrouble>,
}

/// An access point signed in to.
struct Ready {
    id: InfrastructureId,
    hearing: Box<dyn Hearing>,
}

impl Engine {
    /// The device at `address` stands at `spot`, or at no place to measure: how it goes. While it is `walking`,
    /// that is where it is just now. The first call begins asking it.
    pub async fn measure_wifi(
        self: &Arc<Self>,
        address: Option<IpAddr>,
        spot: Option<Spot>,
        walking: bool,
        by: Option<Author>,
    ) -> Result<Measuring, Error> {
        the_root(by, "measure the Wi-Fi")?;
        if let Some(spot) = &spot {
            lock(&self.floor_plans).can_measure(spot)?;
        }
        let phone = address.map(|address| Ok::<_, Error>(self.phone_at(address)?.zip(Some(address)))).transpose()?;
        let Some((phone, address)) = phone.flatten() else {
            return Ok(Measuring { trouble: Some(MeasuringTrouble::UnknownDevice), ..Measuring::default() });
        };
        let now = Instant::now();
        let mut asked = lock(&self.measuring);
        let asked = asked.entry(phone.clone()).or_insert_with(|| {
            tokio::spawn(self.clone().ask_phone(phone.clone()));
            Asked { walk: Walk::new(now), last: now, address, access_points: Vec::new(), on: None, trouble: None }
        });
        (asked.last, asked.address) = (now, address);
        match walking {
            true => asked.walk.carry(spot, now),
            false => asked.walk.stand(spot, now),
        }
        Ok(Measuring {
            trouble: asked.trouble,
            access_points: asked.access_points.clone(),
            on: asked.on.clone(),
            place: asked.walk.standing(now),
        })
    }

    /// Removes what was measured at one place, or everywhere.
    pub fn forget_measured(&self, id: Option<&str>, by: Option<Author>) -> Result<(), Error> {
        the_root(by, "remove measurements")?;
        if id.is_none() {
            lock(&self.measuring).values_mut().for_each(|asked| asked.walk.start_over());
        }
        let mut kept = lock(&self.floor_plans);
        match (kept.forget_measured(id)?, id) {
            (Some(now), _) => self.announce(Changed::FloorPlans(now)),
            (None, None) => {}
            (None, Some(_)) => {
                return Err(Refusal::not_found("no_such_measurement", "This measurement isn't there any more.").into());
            }
        }
        Ok(())
    }

    /// The hardware address the device at `address` is on the network with.
    fn phone_at(&self, address: IpAddr) -> Result<Option<String>, Error> {
        let seen = self.store().seen_device_at(&address.to_canonical().to_string())?;
        let addresses = seen.map(|seen| seen.hardware_addresses).unwrap_or_default();
        let online = self.online().clone();
        Ok(addresses.iter().rfind(|address| online.contains(*address)).or(addresses.last()).cloned())
    }

    async fn keep_measured(&self, measured: &Measured) {
        let now = {
            let conn = self.connection.lock().await;
            self.read_clock(&conn).await.map(|reading| reading.now.timestamp().as_second())
        };
        let mut kept = lock(&self.floor_plans);
        match kept.measured(measured, now) {
            Ok(now) => self.announce(Changed::FloorPlans(now)),
            // Its plan may have been removed meanwhile.
            Err(e) => tracing::warn!("what was measured isn't kept: {e}"),
        }
    }

    /// Asks `phone` what it hears, again and again, until its page has been silent for a while.
    async fn ask_phone(self: Arc<Self>, phone: String) {
        tracing::info!("measuring the Wi-Fi with {phone}");
        let mut ready: Vec<Ready> = Vec::new();
        let mut signing_in = JoinSet::new();
        let mut tried: BTreeMap<InfrastructureId, Instant> = BTreeMap::new();
        let (mut last_on, mut lost) = (None, 0);
        // Dropped with this, so it ends with this.
        let mut awake = JoinSet::new();
        awake.spawn(self.clone().keep_awake(phone.clone()));
        loop {
            let began = Instant::now();
            let can = self.can_measure();
            ready.retain(|ready| can.contains_key(&ready.id));
            for (id, how) in &can {
                let due = tried.get(id).is_none_or(|tried| tried.elapsed() >= TRIED_AGAIN_AFTER);
                if due && !ready.iter().any(|ready| ready.id == *id) {
                    // Not again while it is still at it.
                    tried.insert(id.clone(), began + READY_WITHIN);
                    signing_in.spawn(signed_in(id.clone(), how.clone()));
                }
            }
            // The first is waited for, and those after it as they come.
            if ready.is_empty() && !signing_in.is_empty() {
                let first = tokio::time::timeout(ASKED_EVERY, signing_in.join_next()).await;
                if let Ok(Some(Ok((id, hearing)))) = first {
                    took(id, hearing, &mut ready, &mut tried);
                }
            }
            while let Some(Ok((id, hearing))) = signing_in.try_join_next() {
                took(id, hearing, &mut ready, &mut tried);
            }

            let asks = lock(&self.measuring).get(&phone).map(|asked| asked.walk.asks());
            let questions = asks.unwrap_or_default();
            let heard = ask_all(&mut ready, &phone, &questions, last_on.as_ref()).await;
            let now = Instant::now();
            lost = if heard.is_some() { 0 } else { lost + 1 };
            let radios: Radios = ready
                .iter()
                .flat_map(|ready| {
                    ready.hearing.radios().iter().map(|r| {
                        let question = Question::Channel(r.band, r.channel);
                        (r.bssid.clone(), ((ready.id.clone(), r.band.into()), question))
                    })
                })
                .collect();
            let measured = {
                let mut measuring = lock(&self.measuring);
                let Some(asked) = measuring.get_mut(&phone) else { return };
                asked.access_points = can.into_keys().collect();
                asked.trouble = match () {
                    () if heard.is_some() => None,
                    () if ready.is_empty() && signing_in.is_empty() => Some(MeasuringTrouble::NoAccessPoint),
                    () if !ready.is_empty() && lost >= LOST_AFTER => Some(MeasuringTrouble::NotOnWifi),
                    () => asked.trouble,
                };
                if heard.is_some() || lost >= LOST_AFTER {
                    asked.on = heard.as_ref().and_then(|(_, heard)| {
                        let ((access_point, band), _) = radios.get(&heard.on)?.clone();
                        let signal_dbm = *heard.signal_dbm.last()?;
                        Some(MeasuredSignal { access_point, band, signal_dbm, heard_by: HeardBy::AccessPoint })
                    });
                }
                if now.duration_since(asked.last) >= GONE_AFTER {
                    measuring.remove(&phone);
                    return tracing::info!("done measuring the Wi-Fi with {phone}");
                }
                let more = !signing_in.is_empty();
                heard.as_ref().and_then(|(_, heard)| asked.walk.heard(heard, &questions, &radios, more, began, now))
            };
            last_on = heard.map(|(id, _)| id).or(last_on);
            if let Some(measured) = measured {
                self.keep_measured(&measured).await;
            }
            tokio::time::sleep_until(began + ASKED_EVERY).await;
        }
    }

    /// Sends the phone something many times a second while it is measured with. One that dozes misses the
    /// question, and an OpenWrt then holds the next ones back for some 20 seconds, though everything else gets
    /// through. A connection it refuses is the least that it answers.
    async fn keep_awake(self: Arc<Self>, phone: String) {
        let at = || lock(&self.measuring).get(&phone).map(|asked| asked.address);
        while let Some(address) = at() {
            let _ = tokio::time::timeout(WAKES_WITHIN, TcpStream::connect((address, DISCARD))).await;
            tokio::time::sleep(LEFT_ALONE).await;
        }
    }

    /// The access points that can measure, each with how it is signed in to.
    fn can_measure(&self) -> BTreeMap<InfrastructureId, HowIn> {
        let read = {
            let store = self.store();
            store.state().and_then(|state| Ok((state, store.seen_infrastructure()?)))
        };
        let (Some(registry), Ok((state, seen))) = (self.drivers.get(), read) else { return BTreeMap::new() };
        let adoptions = self.adoptions();
        seen.iter()
            .filter_map(|node| {
                let (manifest, driver) = registry.hearing_driver(node.model.as_deref())?;
                let kept = crate::adoption::kept(&state, &adoptions, &node.id, &node.hardware_address)?;
                let reach = Reach { pin: kept.pin.clone(), ..Reach::direct(node.address()?) };
                let pinned = !manifest.requires_pin || reach.pin.is_some();
                pinned.then(|| (node.id.clone(), HowIn { driver, reach, password: kept.admin_password.clone() }))
            })
            .collect()
    }
}

/// How an access point is signed in to.
#[derive(Clone)]
struct HowIn {
    driver: Arc<dyn crate::adoption::Driver>,
    reach: Reach,
    password: String,
}

async fn signed_in(id: InfrastructureId, how: HowIn) -> (InfrastructureId, Option<Box<dyn Hearing>>) {
    let hearing = how.driver.hearing(&how.reach, &how.password);
    match tokio::time::timeout(READY_WITHIN, hearing).await {
        Ok(Ok(hearing)) => return (id, Some(hearing)),
        Ok(Err(e)) => tracing::warn!("access point {id} can't measure the Wi-Fi: {e}"),
        Err(_) => tracing::warn!("access point {id} took too long to be ready to measure the Wi-Fi"),
    }
    (id, None)
}

fn took(
    id: InfrastructureId,
    hearing: Option<Box<dyn Hearing>>,
    ready: &mut Vec<Ready>,
    tried: &mut BTreeMap<InfrastructureId, Instant>,
) {
    tried.insert(id.clone(), Instant::now());
    ready.extend(hearing.map(|hearing| Ready { id, hearing }));
}

/// Asks `phone` through every access point that is `ready` at once: the one it left goes on listing it for
/// a while, so the one it answered on is where it is, else the one it sent something on, else the one it
/// was `last_on`. One that fails is ready no more.
async fn ask_all(
    ready: &mut Vec<Ready>,
    phone: &str,
    questions: &[Question],
    last_on: Option<&InfrastructureId>,
) -> Option<(InfrastructureId, crate::adoption::Heard)> {
    let asked = join_all(ready.iter_mut().map(async |ready| {
        let heard = tokio::time::timeout(ANSWERS_WITHIN, ready.hearing.hears(phone, questions)).await;
        heard.unwrap_or_else(|_| Err(crate::adoption::Failure::new("it took too long to answer")))
    }))
    .await;
    let mut heard = Vec::new();
    let mut answers = asked.into_iter();
    ready.retain(|ready| match answers.next().expect("one each") {
        Ok(one) => {
            heard.extend(one.map(|one| (ready.id.clone(), one)));
            true
        }
        Err(e) => {
            tracing::warn!("access point {} couldn't measure the Wi-Fi: {e}", ready.id);
            false
        }
    });
    heard.into_iter().max_by_key(|(id, heard)| (heard.answered, heard.active, Some(id) == last_on))
}
