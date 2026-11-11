//! PROTOTYPE. The mock HAL: implements every hook in memory and records what it converged to.
//! Core unit tests use it in-process; the `hal-mock` binary serves the same mock on a socket.

use std::sync::Mutex;

use async_trait::async_trait;
use futures::{StreamExt, stream::BoxStream};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use wrenway_hal::*;

/// What the mock has converged to, area by area, plus every hook call in order.
#[derive(Debug, Default, Clone)]
pub struct Converged {
    pub firewall: Option<FirewallState>,
    pub networks: Option<NetworksState>,
    pub internet_off: Option<InternetOffState>,
    pub counters: Option<CountersState>,
    pub dns: Option<DnsState>,
    pub dhcp: Option<DhcpState>,
    pub schedules: Option<SchedulesState>,
    pub calls: Vec<String>,
}

pub struct Mock {
    state: Mutex<Converged>,
    verbose: bool,
    takes_schedules: bool,
    offers: Option<Vec<String>>,
    fail_next: Mutex<Option<String>>,
    obs: broadcast::Sender<Observation>,
}

impl Default for Mock {
    fn default() -> Self {
        Self::new()
    }
}

impl Mock {
    pub fn new() -> Self {
        Mock {
            state: Mutex::default(),
            verbose: false,
            takes_schedules: false,
            offers: None,
            fail_next: Mutex::default(),
            obs: broadcast::channel(64).0,
        }
    }
    /// Print each convergence (for the `hal-mock` binary and `--hal mock`).
    pub fn verbose(mut self) -> Self {
        self.verbose = true;
        self
    }
    /// Take the schedules feature over.
    pub fn taking_over_schedules(mut self) -> Self {
        self.takes_schedules = true;
        self
    }
    /// Pretend to be a HAL that only knows these interfaces (an older release, say).
    pub fn offering(mut self, interfaces: &[&str]) -> Self {
        self.offers = Some(interfaces.iter().map(|s| s.to_string()).collect());
        self
    }
    pub fn converged(&self) -> Converged {
        self.state.lock().unwrap().clone()
    }
    pub fn forget_calls(&self) {
        self.state.lock().unwrap().calls.clear();
    }
    /// Make the next converging hook fail with this message.
    pub fn fail_next(&self, message: &str) {
        *self.fail_next.lock().unwrap() = Some(message.into());
    }
    /// Report something on the observation stream.
    pub fn emit(&self, o: Observation) {
        let _ = self.obs.send(o);
    }

    fn record<T: serde::Serialize + Clone>(
        &self,
        name: &str,
        desired: T,
        slot: impl FnOnce(&mut Converged) -> &mut Option<T>,
    ) -> HookResult<Applied> {
        if let Some(m) = self.fail_next.lock().unwrap().take() {
            return Err(HookError::Failed(m));
        }
        if self.verbose {
            println!("[mock HAL] {name}.Apply converged to {}", serde_json::to_string(&desired).unwrap());
        }
        let mut s = self.state.lock().unwrap();
        s.calls.push(format!("{name}.Apply"));
        *slot(&mut s) = Some(desired);
        Ok(Applied { summary: format!("mock converged {name}") })
    }
}

#[async_trait]
impl Hal for Mock {
    async fn handshake(&self) -> HookResult<HalInfo> {
        Ok(HalInfo {
            product: "hal-mock".into(),
            version: "0.0.0".into(),
            interfaces: self.offers.clone().unwrap_or_else(|| interfaces_of(self)),
        })
    }
    fn firewall(&self) -> &dyn Firewall {
        self
    }
    fn networks(&self) -> &dyn Networks {
        self
    }
    fn internet_off(&self) -> &dyn InternetOffHook {
        self
    }
    fn counters(&self) -> &dyn Counters {
        self
    }
    fn dns(&self) -> &dyn Dns {
        self
    }
    fn dhcp(&self) -> &dyn Dhcp {
        self
    }
    fn wan(&self) -> &dyn Wan {
        self
    }
    fn observe(&self) -> &dyn Observe {
        self
    }
    fn schedules(&self) -> Option<&dyn Schedules> {
        if self.takes_schedules { Some(self) } else { None }
    }
}

#[async_trait]
impl Firewall for Mock {
    async fn apply(&self, d: FirewallState) -> HookResult<Applied> {
        self.record("Firewall1", d, |s| &mut s.firewall)
    }
}
#[async_trait]
impl Networks for Mock {
    async fn apply(&self, d: NetworksState) -> HookResult<Applied> {
        self.record("Networks1", d, |s| &mut s.networks)
    }
}
#[async_trait]
impl InternetOffHook for Mock {
    async fn apply(&self, d: InternetOffState) -> HookResult<Applied> {
        self.record("InternetOff1", d, |s| &mut s.internet_off)
    }
}
#[async_trait]
impl Counters for Mock {
    async fn apply(&self, d: CountersState) -> HookResult<Applied> {
        self.record("Counters1", d, |s| &mut s.counters)
    }
    async fn read(&self) -> HookResult<CounterReadings> {
        let groups = self.state.lock().unwrap().counters.clone().unwrap_or_default().groups;
        Ok(CounterReadings {
            groups: groups
                .into_iter()
                .enumerate()
                .map(|(i, group)| GroupCounter { group, rx_bytes: 1_000_000 * (i as u64 + 1), tx_bytes: 250_000 })
                .collect(),
        })
    }
}
#[async_trait]
impl Dns for Mock {
    async fn apply(&self, d: DnsState) -> HookResult<Applied> {
        self.record("Dns1", d, |s| &mut s.dns)
    }
}
#[async_trait]
impl Dhcp for Mock {
    async fn apply(&self, d: DhcpState) -> HookResult<Applied> {
        self.record("Dhcp1", d, |s| &mut s.dhcp)
    }
}
#[async_trait]
impl Schedules for Mock {
    async fn apply(&self, d: SchedulesState) -> HookResult<Applied> {
        self.record("Schedules1", d, |s| &mut s.schedules)
    }
}
impl Wan for Mock {
    fn speed_test(&self) -> BoxStream<'static, HookResult<SpeedTestProgress>> {
        futures::stream::iter([25u8, 50, 75, 100].map(|p| {
            Ok(SpeedTestProgress {
                percent: p,
                down_mbps: (p >= 50).then_some(480.0),
                up_mbps: (p == 100).then_some(95.0),
                done: p == 100,
            })
        }))
        .boxed()
    }
}
impl Observe for Mock {
    fn observe(&self) -> BoxStream<'static, Observation> {
        BroadcastStream::new(self.obs.subscribe()).filter_map(|r| async move { r.ok() }).boxed()
    }
}
