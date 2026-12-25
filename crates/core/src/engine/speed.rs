//! The speed tests (#417): from the router to the internet, and to each switch and access point that can
//! take part. A test fills the line, so one runs only when someone asks, one at a time, and stops when
//! someone says so.
//!
//! The HAL measures ([`Hal::internet_speed`], [`Hal::node_speed`]). For a node, its driver first has it
//! serve one direction ([`adoption::Driver::serve_speed_test`]), once for each. A test is stopped by
//! dropping the HAL's stream. The last result of each is kept in the store, apart from the state: no
//! rollback changes what was measured.

use std::time::Duration;

use tokio::{task::AbortHandle, time::Instant};
use wrenway_hal::{SpeedPhase, SpeedProgress};

use super::*;
use crate::{
    adoption::Reach,
    derive::SpeedTests,
    resources::{INTERNET, SpeedResult, SpeedRun, SpeedTest, SpeedTestCannot, SpeedTestPhase},
};

/// How long a node has to be ready to serve one direction: the first test installs what it needs.
const READY_WITHIN: Duration = Duration::from_secs(180);

/// How long the HAL may say nothing while it measures: it says how fast it goes at least once a second.
const SILENT_FOR: Duration = Duration::from_secs(20);

/// How often clients hear how fast a test goes.
const TOLD_EVERY: Duration = Duration::from_millis(400);

/// How long after a test was stopped the next one begins: until the HAL has noticed, and the node's
/// server is gone.
const SETTLES: Duration = Duration::from_millis(1500);

/// The speed tests, as the engine keeps them.
#[derive(Default)]
pub(super) struct Speed {
    pub tests: SpeedTests,
    /// Counts the runs and the stops: a run changes nothing once its number has passed.
    number: u64,
    running: Option<AbortHandle>,
    stopped: Option<Instant>,
}

/// What a test has measured so far.
type Measured = (Option<u32>, Option<u64>, Option<u64>);

impl Engine {
    pub(super) fn speed(&self) -> MutexGuard<'_, Speed> {
        lock(&self.speed)
    }

    /// Every speed test: the internet's, then each switch's and access point's the router trusts.
    pub fn speed_tests(&self) -> Result<Vec<SpeedTest>, Error> {
        Ok(self.shown()?.speed_tests)
    }

    pub fn speed_test(&self, id: &str) -> Result<SpeedTest, Error> {
        let test = self.speed_tests()?.into_iter().find(|test| test.id == id);
        Ok(test.ok_or_else(|| no_speed_test(id))?)
    }

    /// Measures `targets`, one after the other, in their order, and gives every speed test as it is once
    /// the first began. Refused while a test runs (409 `testing`), for none (422 `no_targets`), for one
    /// there is no test of (404) and for one that can't be measured now (422 `cant_measure`).
    pub async fn start_speed_tests(
        self: &Arc<Self>,
        targets: &[String],
        by: Option<Author>,
    ) -> Result<Vec<SpeedTest>, Error> {
        if self.connection.lock().await.hal.is_none() {
            return Err(no_hal("it can't measure").into());
        }
        let tests = self.speed_tests()?;
        let mut wanted: Vec<String> = Vec::new();
        for target in targets {
            let test = tests.iter().find(|t| t.id == *target).ok_or_else(|| no_speed_test(target))?;
            if let Some(why) = test.status.cannot {
                return Err(cant_measure(why).into());
            }
            if !wanted.contains(target) {
                wanted.push(target.clone());
            }
        }
        if wanted.is_empty() {
            return Err(Refusal::invalid("no_targets", "Say what to measure.").into());
        }
        {
            let mut speed = self.speed();
            if speed.running.as_ref().is_some_and(|run| !run.is_finished()) {
                return Err(Refusal::conflict("testing", "A speed test is running already.").into());
            }
            speed.number += 1;
            speed.tests.runs = wanted.iter().map(|id| (id.clone(), SpeedRun::at(SpeedTestPhase::Waiting))).collect();
            for id in &wanted {
                speed.tests.failures.remove(id);
            }
            let who = by.map_or_else(|| "someone".into(), |by| by.account.to_string());
            tracing::info!("measuring the speed of {}, as {who} asked", wanted.join(", "));
            let run = self.clone().run_speed_tests(speed.number, wanted);
            speed.running = Some(tokio::spawn(run).abort_handle());
        }
        self.tell_speed_tests();
        self.speed_tests()
    }

    /// Stops the test that runs, and those that wait. What was measured before stands. Nothing runs
    /// once it returns, and it is no error when nothing did.
    pub fn stop_speed_tests(&self) {
        {
            let mut speed = self.speed();
            let Some(running) = speed.running.take() else { return };
            if running.is_finished() {
                return;
            }
            running.abort();
            speed.number += 1;
            speed.stopped = Some(Instant::now());
            speed.tests.runs.clear();
        }
        tracing::info!("the speed test was stopped");
        self.tell_speed_tests();
    }

    async fn run_speed_tests(self: Arc<Self>, number: u64, targets: Vec<String>) {
        let stopped = self.speed().stopped;
        if let Some(stopped) = stopped {
            tokio::time::sleep_until(stopped + SETTLES).await;
        }
        for target in targets {
            self.change_speed(number, |tests| {
                tests.runs.insert(target.clone(), SpeedRun::at(SpeedTestPhase::Starting));
            });
            let measured = if target == INTERNET {
                self.measure_internet(number).await
            } else {
                self.measure_node(number, &InfrastructureId(target.clone())).await
            };
            let result = match measured {
                Ok((delay_us, Some(download_bps), Some(upload_bps))) => {
                    self.speed_result(&target, delay_us, download_bps, upload_bps).await
                }
                Ok(_) => Err("The test stopped before its end.".into()),
                Err(why) => Err(why),
            };
            match &result {
                Ok(result) => {
                    tracing::info!(
                        "the speed of {target}: {} Mbit/s down, {} Mbit/s up",
                        result.download_bps / 1_000_000,
                        result.upload_bps / 1_000_000
                    );
                    if let Err(e) = self.store().save_speed_result(&target, result) {
                        tracing::warn!("the speed test's result isn't kept: {e}");
                    }
                }
                Err(why) => tracing::warn!("the speed of {target} wasn't measured: {why}"),
            }
            self.change_speed(number, |tests| {
                tests.runs.remove(&target);
                match result {
                    Ok(result) => {
                        tests.results.insert(target.clone(), result);
                    }
                    Err(why) => {
                        tests.failures.insert(target.clone(), why);
                    }
                }
            });
        }
    }

    async fn measure_internet(&self, number: u64) -> Result<Measured, String> {
        let hal = self.connection.lock().await.hal.clone().ok_or_else(lost_hardware)?;
        let mut measured = (None, None, None);
        let stream = hal.internet_speed().await.map_err(|e| why_not_internet(&e))?;
        self.follow_speed(number, INTERNET, stream, &mut measured, why_not_internet).await?;
        Ok(measured)
    }

    async fn measure_node(&self, number: u64, id: &InfrastructureId) -> Result<Measured, String> {
        let mut measured = (None, None, None);
        for upload in [false, true] {
            let (at, port) = self.serve_speed_test(id).await?;
            // No burst that locates a device runs meanwhile: the test would drown it.
            let _no_burst = self.bursting.read().await;
            let hal = self.connection.lock().await.hal.clone().ok_or_else(lost_hardware)?;
            let stream = hal.node_speed(&at.to_string(), port, upload).await.map_err(|e| why_not_node(&e))?;
            self.follow_speed(number, &id.0, stream, &mut measured, why_not_node).await?;
        }
        Ok(measured)
    }

    /// Has the switch or access point `id` serve one direction: its address, and the port it serves on.
    async fn serve_speed_test(&self, id: &InfrastructureId) -> Result<(std::net::Ipv4Addr, u16), String> {
        let (state, seen) = {
            let store = self.store();
            let read = store.state().and_then(|state| Ok((state, store.seen_infrastructure()?)));
            read.map_err(|e| format!("The router can't read its settings: {e}"))?
        };
        let gone = || "It isn't there any more.".to_string();
        let node = seen.into_iter().find(|node| node.id == *id).ok_or_else(gone)?;
        let at = node.address().ok_or_else(|| "It has no address.".to_string())?;
        let registry = self.drivers.get().ok_or_else(gone)?;
        let (manifest, driver) = registry.speed_driver(node.model.as_deref()).ok_or_else(gone)?;
        let kept = crate::adoption::kept(&state, &self.adoptions(), id, &node.hardware_address).cloned();
        let kept = kept.filter(|kept| !manifest.requires_pin || kept.pin.is_some()).ok_or("Adopt it first.")?;
        // In a task of its own, so that a stop leaves nothing half installed.
        let serving = tokio::spawn(async move {
            let reach = Reach { pin: kept.pin, ..Reach::direct(at) };
            tokio::time::timeout(READY_WITHIN, driver.serve_speed_test(&reach, &kept.admin_password)).await
        });
        match serving.await {
            Ok(Ok(Ok(port))) => Ok((at, port)),
            Ok(Ok(Err(e))) => Err(format!("It couldn't start the test: {e}.")),
            Ok(Err(_)) => Err("It took too long to start the test.".into()),
            Err(e) => Err(format!("It couldn't start the test: {e}.")),
        }
    }

    /// Follows the HAL's `stream` to its end, keeping what each phase `measured`, and telling clients how
    /// `target` goes.
    async fn follow_speed(
        &self,
        number: u64,
        target: &str,
        mut stream: BoxStream<'static, Result<SpeedProgress, HalError>>,
        measured: &mut Measured,
        why_not: fn(&HalError) -> String,
    ) -> Result<(), String> {
        let mut told: Option<(SpeedPhase, Instant)> = None;
        loop {
            let next = tokio::time::timeout(SILENT_FOR, stream.next()).await;
            let progress = match next.map_err(|_| lost_hardware())? {
                None => return Ok(()),
                Some(progress) => progress.map_err(|e| why_not(&e))?,
            };
            if progress.done {
                match progress.phase {
                    SpeedPhase::Delay => measured.0 = progress.delay_us,
                    SpeedPhase::Download => measured.1 = Some(progress.bits_per_second),
                    SpeedPhase::Upload => measured.2 = Some(progress.bits_per_second),
                }
            } else if told.is_some_and(|(phase, at)| phase == progress.phase && at.elapsed() < TOLD_EVERY) {
                continue;
            }
            told = Some((progress.phase, Instant::now()));
            let phase = match progress.phase {
                SpeedPhase::Delay => SpeedTestPhase::Delay,
                SpeedPhase::Download => SpeedTestPhase::Download,
                SpeedPhase::Upload => SpeedTestPhase::Upload,
            };
            let run = SpeedRun {
                phase,
                bps: (phase != SpeedTestPhase::Delay).then_some(progress.bits_per_second),
                delay_us: measured.0,
                download_bps: measured.1,
            };
            self.change_speed(number, |tests| {
                tests.runs.insert(target.into(), run);
            });
        }
    }

    /// What the test of `target` measured, with when, and the speed of its port.
    async fn speed_result(
        &self,
        target: &str,
        delay_us: Option<u32>,
        download_bps: u64,
        upload_bps: u64,
    ) -> Result<SpeedResult, String> {
        let now = {
            let conn = self.connection.lock().await;
            self.read_clock(&conn).await.map(|r| r.now).or_else(|| self.now())
        };
        let measured_at = now.ok_or_else(lost_hardware)?.timestamp();
        let port_mbps = self.speed_test(target).ok().and_then(|test| test.status.port_mbps);
        let slow = target != INTERNET
            && port_mbps.is_some_and(|mbps| download_bps.min(upload_bps) < u64::from(mbps) * 1_000_000 / 2);
        Ok(SpeedResult { measured_at, download_bps, upload_bps, delay_us, port_mbps, slow })
    }

    /// Changes the tests as run `number` goes on, and tells clients: nothing once it was stopped.
    fn change_speed(&self, number: u64, change: impl FnOnce(&mut SpeedTests)) {
        {
            let mut speed = self.speed();
            if speed.number != number {
                return;
            }
            change(&mut speed.tests);
        }
        self.tell_speed_tests();
    }

    fn tell_speed_tests(&self) {
        match self.speed_tests() {
            Ok(tests) => self.announce(Changed::SpeedTests(tests)),
            Err(e) => tracing::warn!("clients don't hear of the speed test: {e}"),
        }
    }
}

fn no_speed_test(id: &str) -> Refusal {
    Refusal::not_found("no_speed_test", format!("There is no speed test of {id}."))
}

fn cant_measure(why: SpeedTestCannot) -> Refusal {
    let message = match why {
        SpeedTestCannot::Model => "This model can't be measured.",
        SpeedTestCannot::NotAdopted => "Adopt it first.",
        SpeedTestCannot::Offline => "It is offline.",
        SpeedTestCannot::NoInternet => "The router has no internet.",
    };
    Refusal::invalid("cant_measure", message)
}

fn lost_hardware() -> String {
    "The router lost its hardware. Try again in a moment.".into()
}

/// Why the internet wasn't measured, for people: the HAL's refusals carry a code at the start of their
/// text, as an upgrade's do.
fn why_not_internet(e: &HalError) -> String {
    let HalError::Failed(message) = e else { return lost_hardware() };
    if message.contains("no_internet:") {
        "The router has no internet.".into()
    } else if let Some((_, why)) = message.split_once("busy: the ") {
        format!("The {why}.")
    } else if message.contains("no_answer:") {
        "The test server didn't answer.".into()
    } else {
        format!("The test failed: {}.", said(message))
    }
}

/// What the HAL itself said, without what carried it here (`org.wrenway.hal.Speed.Failed: the HAL
/// failed: …`).
fn said(message: &str) -> &str {
    message.rsplit_once("the HAL failed: ").map_or(message, |(_, said)| said)
}

/// Why a switch or an access point wasn't measured, for people.
fn why_not_node(e: &HalError) -> String {
    match e {
        HalError::Unreachable(_) => lost_hardware(),
        HalError::Failed(message) if message.contains("no_answer:") => "It didn't answer.".into(),
        HalError::Failed(message) => format!("The test failed: {}.", said(message)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_says_what_people_can_do_with() {
        let failed = |message: &str| why_not_internet(&HalError::Failed(message.into()));

        assert_eq!(failed("no_internet: the WAN port has no address"), "The router has no internet.");
        assert_eq!(
            failed("busy: the test server takes no more tests for 57 minutes"),
            "The test server takes no more tests for 57 minutes."
        );
        assert_eq!(failed("no_answer: x didn't answer within 5 s"), "The test server didn't answer.");
        assert_eq!(
            failed("org.wrenway.hal.Speed.Failed: the HAL failed: can't run it"),
            "The test failed: can't run it."
        );
        assert_eq!(why_not_node(&HalError::Unreachable("gone".into())), lost_hardware());
    }
}
