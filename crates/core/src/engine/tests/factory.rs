//! The engine's tests: finding switches at a factory address (#213). The devices that answered are
//! recognised a few at a time, and the whole of it takes [`FIND_WITHIN`] at most, however long a
//! device takes to answer. The driver is a fake at the trait.

use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

use wrenway_hal::{FactoryAnswer, varlink::Endpoint};

use super::*;
use crate::{
    adoption::{
        self, Credentials, DeviceKind, Driver, DriverCheckFailure, DriverCheckReason, DriverManifest, DriverRead,
        FactoryProbe, ModelPattern, ModelSpec, Recognised, Registry, Session,
    },
    engine::factory::{FIND_WITHIN, RECOGNISED_AT_ONCE},
};

/// Devices at a factory address that each take `takes` to tell what they are, or never tell.
#[derive(Default)]
struct Slow {
    takes: Option<Duration>,
    asking: AtomicUsize,
    most: AtomicUsize,
    asked: AtomicUsize,
}

fn slow_drivers(slow: Arc<Slow>) -> Arc<Registry> {
    Arc::new(Registry::new().with_driver(Arc::new(SlowDriver(slow))))
}

struct SlowDriver(Arc<Slow>);

#[async_trait::async_trait]
impl Driver for SlowDriver {
    fn manifest(&self) -> DriverManifest {
        let mut manifest = DriverManifest::new(
            "slow-test",
            vec![ModelSpec::confirmed(ModelPattern::prefix("OpenWrt"), DeviceKind::Switch, &["25.12.6"])],
        );
        manifest.factory_probes = vec![FactoryProbe { address: std::net::Ipv4Addr::new(192, 168, 1, 1), port: 443 }];
        manifest
    }

    async fn read(&self, _reach: &adoption::Reach, _creds: &Credentials) -> DriverRead {
        DriverRead::no_answer("not read")
    }

    async fn check(&self, _reach: &adoption::Reach, _creds: &Credentials) -> Result<(), DriverCheckFailure> {
        Err(DriverCheckFailure { reason: DriverCheckReason::NoAnswer, why: "not checked".into() })
    }

    async fn session(&self, _reach: &adoption::Reach) -> Box<dyn Session> {
        unreachable!("nothing is adopted")
    }

    async fn recognise(&self, _reach: &adoption::Reach) -> Result<Recognised, String> {
        let now = self.0.asking.fetch_add(1, Ordering::SeqCst) + 1;
        self.0.most.fetch_max(now, Ordering::SeqCst);
        match self.0.takes {
            Some(takes) => tokio::time::sleep(takes).await,
            None => std::future::pending().await,
        }
        self.0.asking.fetch_sub(1, Ordering::SeqCst);
        self.0.asked.fetch_add(1, Ordering::SeqCst);
        Err("it isn't one".into())
    }
}

/// An engine that adopts with `slow`'s driver, its HAL finding `how_many` devices at 192.168.1.1.
async fn with_devices_at_the_factory_address(slow: &Arc<Slow>, how_many: u8) -> Arc<Engine> {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    engine.adopts_with(slow_drivers(slow.clone()));
    engine.reaches_hal_at(Endpoint::Unix("/run/wrenway/hal.sock".into()));
    let hal = MockHal::new();
    let answers =
        (1..=how_many).map(|n| FactoryAnswer { hardware_address: format!("02:00:00:00:01:{n:02x}"), port: Some(2) });
    hal.set_factory("192.168.1.1", answers.collect());
    engine.connected(hal, BOX.to_vec()).await.unwrap();
    engine
}

#[tokio::test(start_paused = true)]
async fn the_devices_that_answered_are_recognised_a_few_at_a_time() {
    let slow = Arc::new(Slow { takes: Some(Duration::from_secs(1)), ..Slow::default() });
    let engine = with_devices_at_the_factory_address(&slow, 8).await;
    let started = tokio::time::Instant::now();

    engine.find_at_factory().await;

    assert_eq!(slow.asked.load(Ordering::SeqCst), 8);
    assert_eq!(slow.most.load(Ordering::SeqCst), RECOGNISED_AT_ONCE);
    assert!(started.elapsed() < Duration::from_secs(8), "not one by one: {:?}", started.elapsed());
}

#[tokio::test(start_paused = true)]
async fn finding_them_takes_its_time_limit_at_most_however_long_a_device_takes_to_answer() {
    let slow = Arc::new(Slow::default());
    let engine = with_devices_at_the_factory_address(&slow, 2).await;
    let started = tokio::time::Instant::now();

    engine.find_at_factory().await;

    assert_eq!(slow.most.load(Ordering::SeqCst), 2, "both asked");
    assert!(started.elapsed() <= FIND_WITHIN + Duration::from_secs(1), "{:?}", started.elapsed());
    assert!(engine.infrastructure().unwrap().iter().all(|i| i.status.model.is_none()), "nothing recorded");
}

/// An OpenWrt switch as its driver reads it: recognised at the factory address, and every sign-in
/// and reading it was asked for, by the password sent.
#[derive(Default)]
struct Signing {
    asked: std::sync::Mutex<Vec<String>>,
}

fn signing_drivers(signing: Arc<Signing>) -> Arc<Registry> {
    Arc::new(Registry::new().with_driver(Arc::new(SigningDriver(signing))))
}

struct SigningDriver(Arc<Signing>);

#[async_trait::async_trait]
impl Driver for SigningDriver {
    fn manifest(&self) -> DriverManifest {
        let mut manifest = DriverManifest::new(
            "signing-test",
            vec![ModelSpec::confirmed(ModelPattern::prefix("OpenWrt"), DeviceKind::Switch, &["25.12.6"])],
        );
        manifest.factory_probes = vec![FactoryProbe { address: std::net::Ipv4Addr::new(192, 168, 1, 1), port: 443 }];
        manifest.requires_pin = true;
        manifest
    }

    async fn read(&self, _reach: &adoption::Reach, creds: &Credentials) -> DriverRead {
        self.0.asked.lock().unwrap().push(format!("read with {:?}", creds.admin_password));
        DriverRead::no_answer("not here")
    }

    async fn check(&self, _reach: &adoption::Reach, creds: &Credentials) -> Result<(), DriverCheckFailure> {
        self.0.asked.lock().unwrap().push(format!("check with {:?}", creds.admin_password));
        Ok(())
    }

    async fn session(&self, _reach: &adoption::Reach) -> Box<dyn Session> {
        unreachable!("nothing is adopted")
    }

    async fn recognise(&self, _reach: &adoption::Reach) -> Result<Recognised, String> {
        Ok(Recognised {
            model: "OpenWrt".into(),
            kind: DeviceKind::Switch,
            pin: Some("pinned".into()),
            name_prefix: None,
        })
    }
}

#[tokio::test]
async fn an_adopted_switch_with_no_certificate_kept_is_sent_no_password_and_fails_its_check() {
    const OPENWRT: &str = "02:00:00:00:00:42";
    let signing = Arc::new(Signing::default());
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    engine.adopts_with(signing_drivers(signing.clone()));
    engine.reaches_hal_at(Endpoint::Unix("/run/wrenway/hal.sock".into()));
    let hal = MockHal::new();
    hal.set_factory("192.168.1.1", vec![FactoryAnswer { hardware_address: OPENWRT.into(), port: Some(2) }]);
    engine.connected(hal.clone(), BOX.to_vec()).await.unwrap();
    engine.observed(heard(&[(OPENWRT, 2)])).await.unwrap();
    engine.find_at_factory().await;
    // Adopted before the router kept certificates: at its lease now, its password kept, no certificate.
    hal.set_factory("192.168.1.1", vec![]);
    engine.find_at_factory().await;
    engine.observed(online_at(OPENWRT, "192.0.2.42")).await.unwrap();
    {
        let mut store = engine.store();
        let mut state = store.state().unwrap();
        adoption::adopt(&mut state, OPENWRT, "kept-password", None);
        store.save_state(&state).unwrap();
    }
    let id = found_items(&engine)[0].id.clone();

    engine.read_infrastructure().await.unwrap();
    let checked = engine.check(&id).await.unwrap();

    assert_eq!(checked.status.check, Some(crate::resources::Check::Failed));
    let failure = checked.status.check_failure.expect("why");
    assert_eq!(failure.reason, crate::resources::CheckReason::Pin);
    assert_eq!(failure.why, "No identity key is kept for it: factory reset it, and adopt it again.");
    assert!(signing.asked.lock().unwrap().iter().all(|a| !a.contains("kept-password")), "{:?}", signing.asked);
}
