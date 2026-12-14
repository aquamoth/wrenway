//! A core that goes away while the HAL writes to it, as it does each time it restarts: the HAL
//! says so at info, and zlink's warning of the failed write is dropped ([`QuietDisconnects`]). The
//! subscriber is the process's, since the HAL is served on a thread of its own, so this file has
//! one test alone.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use tracing_subscriber::layer::SubscriberExt;
use wrenway_hal::{
    Hal, Lease, Observation,
    mock::MockHal,
    varlink::{Endpoint, QuietDisconnects, VarlinkHal},
};

/// What the subscriber let through: level, target and message.
#[derive(Clone, Default)]
struct Logged(Arc<Mutex<Vec<(tracing::Level, String, String)>>>);

struct Message(String);

impl tracing::field::Visit for Message {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Logged {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let mut message = Message(String::new());
        event.record(&mut message);
        let metadata = event.metadata();
        self.0.lock().unwrap().push((*metadata.level(), metadata.target().to_owned(), message.0));
    }
}

fn lease(n: u8) -> Observation {
    Observation::lease(Lease {
        hardware_address: format!("02:00:00:00:00:{n:02x}"),
        ip_address: "192.0.2.10".into(),
        hostname: None,
        granted: None,
        asked_again: false,
        client: None,
    })
}

#[tokio::test]
async fn a_core_that_goes_away_is_logged_at_info_and_zlink_warns_of_nothing() {
    let logged = Logged::default();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(QuietDisconnects).with(logged.clone()))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut endpoints = vec![Endpoint::loopback(0)];
    if cfg!(unix) {
        endpoints.push(Endpoint::Unix(dir.path().join("hal.sock")));
    }

    for endpoint in endpoints {
        logged.0.lock().unwrap().clear();
        let mock = MockHal::new();
        let served = mock.serve(endpoint).unwrap();
        let stream = VarlinkHal::new(served.endpoint().clone()).observe().await.unwrap();
        wait_for(|| mock.observers() == 1).await;

        // The core goes away: its end of the observation stream closes.
        drop(stream);
        // The HAL hears of it only as it next writes an observation; over TCP the first write after
        // can still go through.
        for n in 0.. {
            mock.report(lease(n));
            if mock.observers() == 0 {
                break;
            }
            assert!(n < 200, "the HAL never let go of the stream of a core that went away");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let logged = logged.0.lock().unwrap().clone();
        let warnings: Vec<_> = logged.iter().filter(|(level, _, _)| *level <= tracing::Level::WARN).collect();
        assert_eq!(warnings, Vec::<&(tracing::Level, String, String)>::new(), "on {}", served.endpoint());
        let went_away: Vec<_> = logged
            .iter()
            .filter(|(level, _, message)| *level == tracing::Level::INFO && message.contains("went away"))
            .map(|(_, _, message)| message)
            .collect();
        assert_eq!(went_away.len(), 1, "on {}: {logged:?}", served.endpoint());
        assert!(went_away[0].starts_with(&format!("the core on {} went away: ", served.endpoint())), "{went_away:?}");
    }
}

async fn wait_for(f: impl Fn() -> bool) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for the stream to be observed");
}
