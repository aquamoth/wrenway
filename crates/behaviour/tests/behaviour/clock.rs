//! The clock: readings in UTC (a reading is a moment only, with no zone), and the alarm the core
//! sets.
//!
//! A container can't set the clock, so clock jumps are left out here: the Debian HAL's handling of
//! them is unit-tested with a timer of its own (`crates/debian-hal/src/clock.rs`), and the real
//! jump is checked by hand in the lab.

use std::time::{Duration, SystemTime};

use futures_util::StreamExt;
use wrenway_behaviour::Testbed;
use wrenway_hal::{Alarm, Hal, Time};

/// The host's clock, which the container shares.
fn host_now() -> jiff::Timestamp {
    jiff::Timestamp::try_from(SystemTime::now()).unwrap()
}

#[tokio::test]
async fn the_clock_reads_the_hosts_time_in_utc() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.expect("the HAL answers");

    let before = host_now();
    let reading = core.now().await.expect("the HAL tells the time");
    let after = host_now();

    let slack = jiff::SignedDuration::from_secs(1);
    assert!(before - slack <= reading.now.0 && reading.now.0 <= after + slack, "{} is not {before}", reading.now.0);
}

#[tokio::test]
async fn an_alarm_2_seconds_ahead_brings_one_clock_reading_no_earlier_than_it_and_within_a_second() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.handshake().await.expect("the HAL answers");
    let observations = core.observe().await.expect("the HAL opens its observation stream");
    let mut readings = observations.filter_map(|o| async move { o.clock }).boxed();

    let wake_at = core.now().await.unwrap().now.0 + Duration::from_secs(2);
    core.apply_alarm(Alarm { wake_at: Some(Time(wake_at)) }).await.expect("the HAL takes the alarm");
    let reading = tokio::time::timeout(Duration::from_secs(10), readings.next())
        .await
        .expect("the alarm went off")
        .expect("the stream is still open");
    let heard_at = host_now();
    let another = tokio::time::timeout(Duration::from_millis(1500), readings.next()).await;

    assert!(reading.now.0 >= wake_at, "it went off at {}, before {wake_at}", reading.now.0);
    assert!(heard_at < wake_at + Duration::from_secs(1), "it was heard at {heard_at}, a second after {wake_at}");
    assert!(another.is_err(), "it went off again: {another:?}");
}
