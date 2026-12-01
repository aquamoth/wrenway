//! The observation stream: what the HAL knows now, for a core that starts observing, and each new
//! thing it sees, for every core observing. So far: what each port sees upstream.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use futures_util::{StreamExt, stream::BoxStream};
use tokio::sync::{broadcast, watch};
use tokio_stream::wrappers::BroadcastStream;
use wrenway_hal::{Observation, Upstream};

/// How long a core that starts observing waits for the HAL's first look at its ports, so that it
/// never hears "nothing upstream" from a HAL that just hasn't looked yet.
const FIRST_LOOK_WITHIN: Duration = Duration::from_secs(3);

/// What the HAL knows, and the live feed to every observing core.
pub struct Observations {
    /// What each port sees upstream now, as last reported.
    upstream: Mutex<BTreeMap<u32, Upstream>>,
    live: broadcast::Sender<Observation>,
    /// Whether the HAL has looked at its ports once.
    looked: watch::Sender<bool>,
}

impl Default for Observations {
    fn default() -> Self {
        Observations { upstream: Mutex::default(), live: broadcast::channel(256).0, looked: watch::channel(false).0 }
    }
}

impl Observations {
    /// What each port sees upstream now. Each port whose report changed is sent to every observing
    /// core.
    pub fn upstreams(&self, now: Vec<Upstream>) {
        let mut known = self.lock();
        for upstream in now {
            if known.get(&upstream.port) != Some(&upstream) {
                tracing::info!(
                    "port {}: {}",
                    upstream.port,
                    upstream.lease.as_ref().map_or("no lease".into(), |l| format!("a lease of {}", l.address))
                );
                let _ = self.live.send(Observation::upstream(upstream.clone()));
                known.insert(upstream.port, upstream);
            }
        }
        self.looked.send_replace(true);
    }

    /// The stream for a core that starts observing now: first what the HAL knows (each port with a
    /// lease), then each new thing it sees.
    pub async fn observe(&self) -> BoxStream<'static, Observation> {
        let mut looked = self.looked.subscribe();
        let _ = tokio::time::timeout(FIRST_LOOK_WITHIN, looked.wait_for(|looked| *looked)).await;
        // Under the lock, so that a report sent meanwhile is heard exactly once.
        let known = self.lock();
        let first: Vec<Observation> =
            known.values().filter(|u| u.lease.is_some()).cloned().map(Observation::upstream).collect();
        let live = BroadcastStream::new(self.live.subscribe()).filter_map(|o| async { o.ok() });
        futures_util::stream::iter(first).chain(live).boxed()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<u32, Upstream>> {
        self.upstream.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;

    fn leased(port: u32) -> Upstream {
        let lease = UpstreamLease {
            address: "198.51.100.150".into(),
            gateway: Some("198.51.100.1".into()),
            obtained: Time("2030-01-01T10:00:00Z".parse().unwrap()),
            internet: false,
            reached_internet: None,
        };
        Upstream { port, lease: Some(lease) }
    }

    #[tokio::test]
    async fn a_core_that_starts_observing_hears_each_lease_first_then_only_what_changes() {
        let observations = Observations::default();
        observations.upstreams(vec![leased(1), Upstream { port: 2, lease: None }]);

        let mut stream = observations.observe().await;
        observations.upstreams(vec![leased(1), Upstream { port: 2, lease: None }]);
        observations.upstreams(vec![Upstream { port: 1, lease: None }, Upstream { port: 2, lease: None }]);

        assert_eq!(stream.next().await, Some(Observation::upstream(leased(1))));
        assert_eq!(stream.next().await, Some(Observation::upstream(Upstream { port: 1, lease: None })));
    }

    #[tokio::test(start_paused = true)]
    async fn a_core_waits_for_the_first_look_but_not_for_ever() {
        let observations = Observations::default();

        let mut stream = observations.observe().await;
        observations.upstreams(vec![leased(3)]);

        assert_eq!(stream.next().await, Some(Observation::upstream(leased(3))));
    }
}
