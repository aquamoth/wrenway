//! The clock: the time now, how long ago the box booted, and the core's alarm. The box runs on UTC,
//! kept by systemd-timesyncd; a reading is a moment, and the time since boot ([`since_boot`]), which
//! no jump moves.
//!
//! One timer does both of the clock's jobs: it is armed at the alarm (or never, when there is
//! none), and it says so when the clock jumps, as when NTP steps it ([`Tick`]). What each tick and
//! each alarm the core hands over means is decided here, the same whatever the timer is:
//!
//! - The clock reaches the alarm: one clock reading on the observation stream, and no alarm until
//!   the core hands one again. An alarm whose time has passed already goes off at once.
//! - The clock jumps: one clock reading, whatever the alarm. A jump past the alarm makes that same
//!   reading the alarm's, so it goes off once, not twice. The HAL logs the jump at INFO: the new
//!   time, and about what the clock said before.
//!
//! On the box the timer is a `CLOCK_REALTIME` timerfd with cancel-on-set ([`crate::timerfd`]).
//! A container can't set the clock, so the jumps are tested here with a timer of the tests' own.

use std::{future::Future, io, time::Instant};

use jiff::{SignedDuration, Timestamp, Unit};
use tokio::sync::{broadcast, watch};
use wrenway_hal::{Alarm, ClockReading};

/// What the timer says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    /// The clock reached the time the timer was armed at.
    Fired,
    /// The clock jumped: it was set, by NTP or by hand, or the box resumed.
    Jumped,
}

/// The clock's one timer: the real one on the box, a fake in the tests.
pub trait Timer {
    /// The time now, by the clock the timer follows.
    fn now(&self) -> Timestamp;
    /// Arms it at `at` by that clock, or never. It replaces the time armed before.
    fn arm(&mut self, at: Option<Timestamp>) -> io::Result<()>;
    /// The next thing it says.
    fn tick(&mut self) -> impl Future<Output = io::Result<Tick>> + Send;
}

/// The HAL's clock: the alarm the core set last, and the readings it sends the core.
#[derive(Debug)]
pub struct Clock {
    alarm: watch::Sender<Alarm>,
    readings: broadcast::Sender<ClockReading>,
}

impl Default for Clock {
    fn default() -> Self {
        Clock { alarm: watch::Sender::new(Alarm::default()), readings: broadcast::Sender::new(16) }
    }
}

impl Clock {
    /// The time now, in UTC, and how long ago the box booted.
    pub fn now(&self) -> ClockReading {
        reading(Timestamp::now())
    }

    /// The core's alarm, which replaces the one before. [`Clock::run`] acts on it.
    pub fn set_alarm(&self, alarm: Alarm) {
        self.alarm.send_replace(alarm);
    }

    /// The readings sent from now on: when the alarm goes off, and when the clock jumps.
    pub fn readings(&self) -> broadcast::Receiver<ClockReading> {
        self.readings.subscribe()
    }

    /// Runs the alarm and watches for jumps with `timer`, for as long as the HAL runs. It ends
    /// only when the timer fails.
    pub async fn run(&self, mut timer: impl Timer) -> io::Result<()> {
        let mut handed = self.alarm.subscribe();
        // An alarm handed before this started counts too.
        let mut event = Event::Handed(handed.borrow_and_update().clone());
        let mut alarm = None;
        // The clock's last reading and when it was, by a clock that never jumps: what the clock
        // said just before it jumped, near enough.
        let mut last = (timer.now(), Instant::now());
        loop {
            let now = timer.now();
            if matches!(event, Event::Ticked(Tick::Jumped)) {
                let was = last.0 + last.1.elapsed();
                tracing::info!("the clock jumped to {} (was about {})", seconds(now), seconds(was));
            }
            last = (now, Instant::now());
            if let Some(now) = on(&mut alarm, event, now) {
                // Nobody listening is no failure: no core is connected.
                let _ = self.readings.send(reading(now));
            }
            timer.arm(alarm)?;
            event = tokio::select! {
                // `self` holds the sender, so this never fails.
                Ok(()) = handed.changed() => Event::Handed(handed.borrow_and_update().clone()),
                tick = timer.tick() => Event::Ticked(tick?),
            };
        }
    }
}

/// `t` to the second, as a log line shows it.
fn seconds(t: Timestamp) -> Timestamp {
    t.round(Unit::Second).unwrap_or(t)
}

/// What the clock acts on.
#[derive(Debug)]
enum Event {
    Handed(Alarm),
    Ticked(Tick),
}

/// The clock's reading at `now`.
fn reading(now: Timestamp) -> ClockReading {
    ClockReading::new(now, since_boot()).in_boot(boot())
}

/// Which boot this is: the kernel's own random id of it. Empty where there is none (not Linux).
fn boot() -> &'static str {
    static BOOT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id").map(|id| id.trim().to_string()).unwrap_or_default()
    });
    &BOOT
}

/// How long ago the box booted: `CLOCK_BOOTTIME`, which runs on while the box sleeps and which no
/// jump of the clock moves. Zero where there is none (not Linux), which no box runs.
pub fn since_boot() -> SignedDuration {
    #[cfg(target_os = "linux")]
    {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
        SignedDuration::new(t.tv_sec, i32::try_from(t.tv_nsec).unwrap_or(0))
    }
    #[cfg(not(target_os = "linux"))]
    {
        SignedDuration::ZERO
    }
}

/// What `event` at `now` means: the moment to send the core a reading of, if any, with `alarm`
/// (when it is set) left as it is now.
fn on(alarm: &mut Option<Timestamp>, event: Event, now: Timestamp) -> Option<Timestamp> {
    let jumped = match event {
        Event::Handed(handed) => {
            *alarm = handed.wake_at.map(|t| t.0);
            false
        }
        Event::Ticked(Tick::Fired) => false,
        Event::Ticked(Tick::Jumped) => true,
    };
    let goes_off = alarm.is_some_and(|at| at <= now);
    if goes_off {
        *alarm = None;
    }
    (goes_off || jumped).then_some(now)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};

    use tokio::sync::mpsc;

    use super::*;
    use wrenway_hal::Time;

    fn at(time: &str) -> Timestamp {
        time.parse().unwrap()
    }

    /// The moment a reading tells, which is what these tests check: the time since boot is the box's.
    fn reading(time: &str) -> Time {
        Time(at(time))
    }

    fn alarm(time: &str) -> Alarm {
        Alarm { wake_at: Some(Time(at(time))) }
    }

    /// The tests' timer: its clock stands still until a test moves it, and it ticks when a test
    /// says. Each time the clock arms it is reported, so a test knows the clock has acted.
    pub(crate) struct Fake {
        pub now: Arc<Mutex<Timestamp>>,
        pub ticks: mpsc::UnboundedReceiver<Tick>,
        pub armed: mpsc::UnboundedSender<Option<Timestamp>>,
    }

    impl Timer for Fake {
        fn now(&self) -> Timestamp {
            *self.now.lock().unwrap()
        }

        fn arm(&mut self, at: Option<Timestamp>) -> io::Result<()> {
            let _ = self.armed.send(at);
            Ok(())
        }

        async fn tick(&mut self) -> io::Result<Tick> {
            Ok(self.ticks.recv().await.expect("the test is still running"))
        }
    }

    /// A clock running on a [`Fake`] timer whose clock stands at 2030-01-01T00:00:00Z, and the
    /// test's ends of it.
    struct Running {
        clock: Arc<Clock>,
        now: Arc<Mutex<Timestamp>>,
        ticks: mpsc::UnboundedSender<Tick>,
        armed: mpsc::UnboundedReceiver<Option<Timestamp>>,
        readings: broadcast::Receiver<ClockReading>,
    }

    impl Running {
        async fn start() -> Self {
            let clock = Arc::new(Clock::default());
            let now = Arc::new(Mutex::new(at("2030-01-01T00:00:00Z")));
            let (ticks, tick_source) = mpsc::unbounded_channel();
            let (armed_sink, armed) = mpsc::unbounded_channel();
            let readings = clock.readings();
            let timer = Fake { now: now.clone(), ticks: tick_source, armed: armed_sink };
            tokio::spawn({
                let clock = clock.clone();
                async move { clock.run(timer).await }
            });
            let mut running = Running { clock, now, ticks, armed, readings };
            assert_eq!(running.armed().await, None, "at first the timer is armed only for jumps");
            running
        }

        fn set_clock(&self, time: &str) {
            *self.now.lock().unwrap() = at(time);
        }

        /// Hands the clock an alarm, and returns what the timer is armed at once it has acted.
        async fn hand(&mut self, alarm: Alarm) -> Option<Timestamp> {
            self.clock.set_alarm(alarm);
            self.armed().await
        }

        /// The timer ticks, and returns what it is armed at once the clock has acted.
        async fn tick(&mut self, tick: Tick) -> Option<Timestamp> {
            self.ticks.send(tick).unwrap();
            self.armed().await
        }

        async fn armed(&mut self) -> Option<Timestamp> {
            self.armed.recv().await.expect("the clock is running")
        }

        /// Every reading sent so far, which are all sent before the clock arms its timer.
        fn sent(&mut self) -> Vec<Time> {
            std::iter::from_fn(|| self.readings.try_recv().ok()).map(|r| r.now).collect()
        }
    }

    #[tokio::test]
    async fn the_alarm_goes_off_once_when_the_clock_reaches_it_and_none_is_held_after() {
        let mut clock = Running::start().await;

        let armed = clock.hand(alarm("2030-01-01T00:00:02Z")).await;
        clock.set_clock("2030-01-01T00:00:02.000001Z");
        let after = clock.tick(Tick::Fired).await;

        assert_eq!(armed, Some(at("2030-01-01T00:00:02Z")));
        assert_eq!(clock.sent(), [reading("2030-01-01T00:00:02.000001Z")]);
        assert_eq!(after, None);
    }

    #[tokio::test]
    async fn an_alarm_whose_time_has_passed_goes_off_at_once() {
        let mut clock = Running::start().await;

        let armed = clock.hand(alarm("2029-12-31T23:00:00Z")).await;

        assert_eq!(clock.sent(), [reading("2030-01-01T00:00:00Z")]);
        assert_eq!(armed, None);
    }

    #[tokio::test]
    async fn a_new_alarm_replaces_the_one_before_and_no_alarm_disarms_it() {
        let mut clock = Running::start().await;

        let first = clock.hand(alarm("2030-01-01T01:00:00Z")).await;
        let second = clock.hand(alarm("2030-01-01T02:00:00Z")).await;
        let none = clock.hand(Alarm { wake_at: None }).await;

        assert_eq!([first, second, none], [Some(at("2030-01-01T01:00:00Z")), Some(at("2030-01-01T02:00:00Z")), None]);
        assert_eq!(clock.sent(), []);
    }

    #[tokio::test]
    async fn a_jump_sends_the_new_time_and_keeps_an_alarm_still_ahead() {
        let mut clock = Running::start().await;
        clock.hand(alarm("2030-01-02T00:00:00Z")).await;

        clock.set_clock("2030-01-01T12:00:00Z");
        let armed = clock.tick(Tick::Jumped).await;

        assert_eq!(clock.sent(), [reading("2030-01-01T12:00:00Z")]);
        assert_eq!(armed, Some(at("2030-01-02T00:00:00Z")));
    }

    #[tokio::test]
    async fn a_jump_back_sends_the_new_time_too() {
        let mut clock = Running::start().await;

        clock.set_clock("2001-01-01T00:00:00Z");
        let armed = clock.tick(Tick::Jumped).await;

        assert_eq!(clock.sent(), [reading("2001-01-01T00:00:00Z")]);
        assert_eq!(armed, None);
    }

    #[tokio::test]
    async fn a_jump_past_the_alarm_sends_one_reading_which_is_the_alarm_going_off() {
        let mut clock = Running::start().await;
        clock.hand(alarm("2030-01-01T06:00:00Z")).await;

        clock.set_clock("2030-01-01T07:00:00Z");
        let armed = clock.tick(Tick::Jumped).await;

        assert_eq!(clock.sent(), [reading("2030-01-01T07:00:00Z")]);
        assert_eq!(armed, None);
    }

    #[tokio::test]
    async fn a_timer_that_fires_before_the_alarm_sends_nothing_and_is_armed_again() {
        // As when the clock jumped back between the timer firing and the clock acting on it.
        let mut clock = Running::start().await;
        clock.hand(alarm("2030-01-01T00:00:02Z")).await;

        let armed = clock.tick(Tick::Fired).await;

        assert_eq!(clock.sent(), []);
        assert_eq!(armed, Some(at("2030-01-01T00:00:02Z")));
    }

    #[tokio::test]
    async fn an_alarm_handed_before_the_clock_runs_counts() {
        let clock = Arc::new(Clock::default());
        clock.set_alarm(alarm("2029-01-01T00:00:00Z"));
        let mut readings = clock.readings();
        let (_ticks, tick_source) = mpsc::unbounded_channel();
        let (armed_sink, mut armed) = mpsc::unbounded_channel();
        let now = Arc::new(Mutex::new(at("2030-01-01T00:00:00Z")));
        tokio::spawn({
            let clock = clock.clone();
            async move { clock.run(Fake { now, ticks: tick_source, armed: armed_sink }).await }
        });

        assert_eq!(armed.recv().await, Some(None));
        assert_eq!(readings.try_recv().map(|r| r.now), Ok(reading("2030-01-01T00:00:00Z")));
    }
}
