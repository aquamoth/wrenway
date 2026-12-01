//! The clock's timer on the box: one `CLOCK_REALTIME` timerfd, armed at an absolute time with
//! cancel-on-set, as systemd's own is. It fires at the time it is armed at, and a read fails with
//! `ECANCELED` whenever the clock is set (a step by NTP, `date -s`, a resume), but never on a slew.
//!
//! A container can't set the clock, so the `ECANCELED` path is checked by hand in the lab: `date -s`
//! on the debug console, then NTP stepping back.

use std::{io, os::fd::OwnedFd};

use jiff::Timestamp;
use rustix::{
    io::Errno,
    time::{Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create, timerfd_settime},
};
use tokio::io::{Interest, unix::AsyncFd};

use crate::clock::{Tick, Timer};

/// The clock's timerfd, read through Tokio.
pub struct Timerfd(AsyncFd<OwnedFd>);

impl Timerfd {
    /// A timerfd on the real-time clock, armed at no time yet: [`Timer::arm`] arms it.
    pub fn new() -> io::Result<Self> {
        let fd = timerfd_create(TimerfdClockId::Realtime, TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC)?;
        // SAFETY: an `OwnedFd` is an open descriptor that is the same one for as long as it is
        // owned, here by the `AsyncFd`, which is what Tokio asks for.
        let fd = unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }?;
        Ok(Timerfd(fd))
    }
}

impl Timer for Timerfd {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }

    fn arm(&mut self, at: Option<Timestamp>) -> io::Result<()> {
        let it_value = match at {
            Some(at) => {
                let (secs, nanos) = (at.as_second(), at.subsec_nanosecond());
                // A time before 1970 has passed, and an all-zero time would disarm it: the
                // earliest time there is fires at once.
                if secs < 0 || (secs, nanos) == (0, 0) {
                    Timespec { tv_sec: 0, tv_nsec: 1 }
                } else {
                    Timespec { tv_sec: secs, tv_nsec: nanos.into() }
                }
            }
            // Never, but still told of every jump.
            None => Timespec { tv_sec: i64::MAX, tv_nsec: 0 },
        };
        let spec = Itimerspec { it_interval: Timespec::default(), it_value };
        timerfd_settime(self.0.get_ref(), TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET, &spec)?;
        Ok(())
    }

    async fn tick(&mut self) -> io::Result<Tick> {
        loop {
            let mut ready = self.0.readable().await?;
            // The number of expirations since the last read, which the clock doesn't need.
            let mut expirations = [0u8; 8];
            match rustix::io::read(self.0.get_ref(), &mut expirations) {
                Ok(_) => return Ok(Tick::Fired),
                Err(Errno::CANCELED) => return Ok(Tick::Jumped),
                Err(Errno::AGAIN) => ready.clear_ready(),
                Err(Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn it_fires_once_the_clock_reaches_the_time_it_is_armed_at() {
        let mut timer = Timerfd::new().unwrap();
        let at = timer.now() + Duration::from_millis(50);

        timer.arm(Some(at)).unwrap();
        let tick = tokio::time::timeout(Duration::from_secs(5), timer.tick()).await.expect("it fires");

        assert_eq!(tick.unwrap(), Tick::Fired);
        assert!(timer.now() >= at);
    }

    #[tokio::test]
    async fn armed_at_a_time_that_has_passed_it_fires_at_once() {
        let mut timer = Timerfd::new().unwrap();

        timer.arm(Some("2001-01-01T00:00:00Z".parse().unwrap())).unwrap();
        let tick = tokio::time::timeout(Duration::from_secs(5), timer.tick()).await.expect("it fires");

        assert_eq!(tick.unwrap(), Tick::Fired);
    }

    #[tokio::test]
    async fn armed_at_no_time_it_stays_quiet() {
        let mut timer = Timerfd::new().unwrap();
        timer.arm(Some(timer.now() + Duration::from_millis(10))).unwrap();

        timer.arm(None).unwrap();
        let tick = tokio::time::timeout(Duration::from_millis(200), timer.tick()).await;

        assert!(tick.is_err(), "it said {tick:?}");
    }
}
