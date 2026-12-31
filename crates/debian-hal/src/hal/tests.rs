use super::*;

fn hal() -> DebianHal {
    // No interface is there: the ports wait for their NICs.
    DebianHal::new(PortTable::parse("name wp1\nname wp2\n").unwrap(), "/nonexistent")
}

#[tokio::test]
async fn the_handshake_names_this_contract_and_every_port_plugged_in_or_not() {
    let handshake = hal().handshake().await.unwrap();

    assert_eq!(
        handshake,
        Handshake {
            radio: false,
            radio_unusable: false,
            setup_radio: false,
            fast_handover: false,
            channel_survey: false,
            contract_version: CONTRACT_VERSION,
            product: PRODUCT.into(),
            ports: vec![1, 2],
            box_id: String::new(),
            model: String::new(),
            live: false,
            card: None,
            plugins: true,
        }
    );
}

#[tokio::test]
async fn the_handshake_says_the_box_runs_live_when_it_does() {
    let handshake = hal().running_live(true).handshake().await.unwrap();

    assert!(handshake.live);
}

#[tokio::test]
async fn the_handshake_says_why_the_card_couldnt_take_its_layout() {
    let handshake = hal().with_card(Some(wrenway_hal::CardProblem::TooSmall)).handshake().await.unwrap();

    assert!(!handshake.live);
    assert_eq!(handshake.card, Some(wrenway_hal::CardProblem::TooSmall));
}

#[tokio::test]
async fn a_networks_area_the_hal_cant_carry_is_refused_and_the_last_one_stands() {
    let hal = hal();
    let bad = Networks {
        wan: None,
        lan_address: "192.168.37.1".into(),
        lan_prefix: 31,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    };

    assert_eq!(
        hal.apply_networks(bad).await,
        Err(HalError::Failed("the LAN prefix length 31 isn't from 1 to 30".into()))
    );
    // Nothing is stored: the other areas still wait for a networks area, rather than fail on the one
    // refused.
    assert_eq!(hal.apply_reachability(crate::render::nftables::tests::reachability()).await, Ok(()));
}

#[tokio::test]
async fn the_dhcp_areas_ports_wait_for_the_networks_area_and_change_nothing_before_it() {
    assert_eq!(hal().apply_dhcp(Dhcp { ports: vec![1, 2], ..Dhcp::default() }).await, Ok(()));
}

#[tokio::test]
async fn the_rate_limits_wait_for_the_networks_area_and_change_nothing_before_it() {
    assert_eq!(hal().apply_rate_limits(crate::render::rate_limits::tests::rate_limits()).await, Ok(()));
}

#[tokio::test]
async fn rate_limits_the_hal_cant_carry_are_refused() {
    let mut zero = crate::render::rate_limits::tests::rate_limits();
    zero.groups[0].upload_kbps = Some(0);

    assert_eq!(
        hal().apply_rate_limits(zero).await,
        Err(HalError::Failed("the group \"untrusted\" has a limit of 0 kbit/s".into()))
    );
}

#[tokio::test]
async fn the_reachability_area_waits_for_the_networks_area_and_changes_nothing_before_it() {
    assert_eq!(hal().apply_reachability(crate::render::nftables::tests::reachability()).await, Ok(()));
}

#[tokio::test]
async fn an_address_that_isnt_one_is_refused_paused_or_black_holed() {
    let hal = hal();
    let mut paused = crate::render::nftables::tests::reachability();
    paused.paused = vec!["tablet".into()];
    let mut black_holed = crate::render::nftables::tests::reachability();
    black_holed.black_hole = vec!["phone".into()];

    assert_eq!(
        hal.apply_reachability(paused).await,
        Err(HalError::Failed("\"tablet\" isn't a hardware address".into()))
    );
    assert_eq!(
        hal.apply_reachability(black_holed).await,
        Err(HalError::Failed("\"phone\" isn't a hardware address".into()))
    );
}

#[tokio::test]
async fn a_black_holed_device_is_taken() {
    let mut black_holed = crate::render::nftables::tests::reachability();
    black_holed.black_hole = vec!["02:00:00:00:00:09".into()];

    assert_eq!(hal().apply_reachability(black_holed).await, Ok(()));
}

fn internet_off(groups: &[(&str, Option<&str>)]) -> InternetOff {
    InternetOff {
        groups: groups
            .iter()
            .map(|(id, until)| wrenway_hal::InternetOffGroup {
                id: id.to_string(),
                until: until.map(|t| wrenway_hal::Time(t.parse().unwrap())),
            })
            .collect(),
    }
}

#[tokio::test]
async fn the_internet_off_area_waits_for_the_networks_area_and_refuses_a_group_named_twice() {
    let hal = hal();

    assert_eq!(hal.apply_internet_off(internet_off(&[("kids", None)])).await, Ok(()));
    assert_eq!(
        hal.apply_internet_off(internet_off(&[("kids", None), ("kids", None)])).await,
        Err(HalError::Failed("the group \"kids\" is named twice".into()))
    );
    let kept: Vec<String> = hal.areas.lock().await.internet_off.as_ref().unwrap().groups().map(String::from).collect();
    assert_eq!(kept, ["kids"], "the last state stands");
}

/// Times far enough ahead to be still to come by the computer's clock, which the HAL reads when
/// the area is handed. The keeper reads the tests' own.
#[tokio::test]
async fn the_internet_comes_back_on_by_the_hals_own_timer_at_its_time_or_on_a_jump_past_it() {
    use crate::clock::{Tick, tests::Fake};
    use std::sync::Mutex;
    use tokio::sync::mpsc;

    let at = |time: &str| -> jiff::Timestamp { time.parse().unwrap() };
    let hal = Arc::new(hal());
    let now = Arc::new(Mutex::new(at("2090-01-01T00:00:00Z")));
    let (ticks, tick_source) = mpsc::unbounded_channel();
    let (armed_sink, mut armed) = mpsc::unbounded_channel();
    tokio::spawn({
        let (hal, now) = (hal.clone(), now.clone());
        async move { hal.keep_internet_off(Fake { now, ticks: tick_source, armed: armed_sink }).await }
    });
    let off = |hal: &Arc<DebianHal>| {
        let hal = hal.clone();
        async move {
            let areas = hal.areas.lock().await;
            areas.internet_off.as_ref().map(|o| o.groups().map(String::from).collect::<Vec<_>>()).unwrap_or_default()
        }
    };
    assert_eq!(armed.recv().await, Some(None), "nothing to keep yet");

    hal.apply_internet_off(internet_off(&[
        ("kids", Some("2090-01-01T07:00:00Z")),
        ("tv", Some("2090-01-01T06:00:00Z")),
        ("iot", None),
    ]))
    .await
    .unwrap();
    let first = armed.recv().await;
    *now.lock().unwrap() = at("2090-01-01T06:00:00.000001Z");
    ticks.send(Tick::Fired).unwrap();
    let second = armed.recv().await;
    let after_its_time = off(&hal).await;
    *now.lock().unwrap() = at("2090-01-02T00:00:00Z");
    ticks.send(Tick::Jumped).unwrap();
    let after_the_jump = armed.recv().await;

    assert_eq!(first, Some(Some(at("2090-01-01T06:00:00Z"))));
    assert_eq!(second, Some(Some(at("2090-01-01T07:00:00Z"))));
    assert_eq!(after_its_time, ["iot", "kids"]);
    assert_eq!(after_the_jump, Some(None));
    assert_eq!(off(&hal).await, ["iot"], "until the core says");
}

#[test]
fn at_its_start_the_hal_says_it_leaves_networkds_files_and_the_trunks_vlans_as_they_are() {
    let vlans = crate::readback::ip::bridge_vlans(include_str!("../../testdata/bridge-vlan.json")).unwrap();
    let files: std::collections::BTreeMap<String, String> =
        ["10-wrenway-lan.netdev", "20-wrenway-port-2.network"].map(|f| (f.to_string(), String::new())).into();

    assert_eq!(
        left_alone(&files, &vlans),
        "until the core hands the networks area, networkd's 2 files and the VLANs on the bridge's ports stay as they \
         are: wp2 carries 10, 20"
    );
    assert_eq!(
        left_alone(&files, &Default::default()),
        "until the core hands the networks area, networkd's 2 files and the VLANs on the bridge's ports stay as they \
         are: no port carries a group VLAN"
    );
    assert_eq!(
        left_alone(&Default::default(), &Default::default()),
        "nothing of networkd's is in place yet: the core's networks area sets it up",
        "the first start since boot"
    );
}

#[test]
fn only_a_device_new_in_the_black_hole_is_taken_off_the_boxs_wifi() {
    let before = ["02:00:00:00:00:66".to_string()];
    let now = ["02:00:00:00:00:66".to_string(), "02:00:00:00:00:AB".to_string()];

    assert_eq!(super::newly_black_holed(&before, &now), ["02:00:00:00:00:ab".to_string()].into());
    assert!(super::newly_black_holed(&now, &before).is_empty());
}
