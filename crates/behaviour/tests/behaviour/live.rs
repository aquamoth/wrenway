//! Live or installed: a box whose `/var` is in memory, as one that runs from the install stick has
//! it, says so in its handshake, and works on that empty `/var` as an installed one does. A box
//! whose `/var` is on its disk (here, the container's own) isn't live.

use std::time::Duration;

use futures_util::{StreamExt, stream::BoxStream};
use wrenway_behaviour::{Os, Testbed};
use wrenway_hal::{Dhcp, Hal, HalError, InstallPhase, Networks};

#[tokio::test]
async fn a_box_whose_var_is_on_its_disk_doesnt_run_live() {
    let bed = Testbed::start().await;

    let handshake = bed.core().connect().await.expect("the HAL answers");

    assert!(!handshake.live);
}

#[tokio::test]
async fn a_box_whose_var_is_in_memory_runs_live_and_serves_dhcp_from_an_empty_var() {
    if Os::of_this_run() == Os::OpenWrt {
        return; // An OpenWrt box has no install stick: its image is flashed.
    }
    let bed = Testbed::start_live().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", "02:00:00:00:00:01").await;
    let core = bed.core();

    let handshake = core.connect().await.expect("the HAL answers");
    core.apply_networks(Networks {
        wan: Some(1),
        lan_address: "192.0.2.1".into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    })
    .await
    .unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2], ..Dhcp::default() }).await.unwrap();
    let address = bed.ask_for_address(&tablet).await;
    let heard = core
        .heard(0, Duration::from_secs(10), |o| {
            o.lease.as_ref().is_some_and(|l| l.hardware_address == "02:00:00:00:00:01")
        })
        .await;

    assert!(handshake.live);
    assert!(address.is_some_and(|a| a.starts_with("192.0.2.")), "the tablet gets an address");
    assert!(heard.is_ok(), "the core hears its lease, which dnsmasq keeps in /var/lib/misc: {heard:?}");
}

#[tokio::test]
async fn a_live_box_whose_usr_is_on_no_disk_lists_no_disk_and_installs_nowhere() {
    if Os::of_this_run() == Os::OpenWrt {
        return; // An OpenWrt box has no install stick: its image is flashed.
    }
    let bed = Testbed::start_live().await;
    let core = bed.core();
    core.connect().await.expect("the HAL answers");

    let disks = core.disks().await;
    let refused = refusal(core.install("sda", "/var/lib/wrenway/snapshot").await).await;

    assert_eq!(disks, Ok(vec![]), "the container's /usr is on no disk: the HAL never guesses");
    assert!(refused.is_some_and(|e| e.to_string().contains("no_such_disk")), "no disk can take an install");
}

#[tokio::test]
async fn an_installed_box_lists_no_disk_and_refuses_to_install() {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.expect("the HAL answers");

    let disks = core.disks().await;
    let refused = refusal(core.install("sda", "/var/lib/wrenway/snapshot").await).await;

    assert_eq!(disks, Ok(vec![]));
    assert!(refused.is_some_and(|e| e.to_string().contains("not_live")));
}

/// Why an install was refused: as it was asked, or as the first thing its stream says.
async fn refusal(install: Result<BoxStream<'static, Result<InstallPhase, HalError>>, HalError>) -> Option<HalError> {
    match install {
        Err(e) => Some(e),
        Ok(mut stream) => stream.next().await.and_then(Result::err),
    }
}
