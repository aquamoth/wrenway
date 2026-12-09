//! What the clock logs when it jumps. A test binary of its own: tracing remembers for the whole
//! process whether anyone listens to a log line, so another test logging the jump at the same time,
//! with nobody listening, could hide it from this one.

use std::{
    io,
    sync::{Arc, Mutex},
};

use jiff::Timestamp;
use tokio::sync::mpsc;
use wrenway_debian_hal::clock::{Clock, Tick, Timer};

/// A timer whose clock stands still until the test moves it, and which ticks when the test says.
/// Each time the clock arms it is reported, so the test knows the clock has acted.
struct Fake {
    now: Arc<Mutex<Timestamp>>,
    ticks: mpsc::UnboundedReceiver<Tick>,
    armed: mpsc::UnboundedSender<()>,
}

impl Timer for Fake {
    fn now(&self) -> Timestamp {
        *self.now.lock().unwrap()
    }

    fn arm(&mut self, _at: Option<Timestamp>) -> io::Result<()> {
        let _ = self.armed.send(());
        Ok(())
    }

    async fn tick(&mut self) -> io::Result<Tick> {
        Ok(self.ticks.recv().await.expect("the test is still running"))
    }
}

/// Everything logged, as text.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_jump_is_logged_at_info_with_the_new_time_and_about_the_old() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber =
        tracing_subscriber::fmt().with_writer(move || writer.clone()).with_ansi(false).without_time().finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let now = Arc::new(Mutex::new("2030-01-01T00:00:00Z".parse().unwrap()));
    let (ticks, tick_source) = mpsc::unbounded_channel();
    let (armed_sink, mut armed) = mpsc::unbounded_channel();
    let clock = Arc::new(Clock::default());
    tokio::spawn({
        let clock = clock.clone();
        let timer = Fake { now: now.clone(), ticks: tick_source, armed: armed_sink };
        async move { clock.run(timer).await }
    });
    armed.recv().await.unwrap();

    *now.lock().unwrap() = "2030-01-01T12:00:00Z".parse().unwrap();
    ticks.send(Tick::Jumped).unwrap();
    armed.recv().await.unwrap();

    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let line = text.lines().find(|l| l.contains("jumped")).expect("the jump is logged");
    assert!(line.trim_start().starts_with("INFO"), "{line}");
    assert!(line.contains("the clock jumped to 2030-01-01T12:00:00Z (was about 2030-01-01T00:00:00Z)"), "{line}");
}
