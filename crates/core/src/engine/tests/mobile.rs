//! The engine's tests: mobile internet over a phone's USB (#507).

use wrenway_hal::{HeardAddress, MobileConnection, MobileConnections};

use super::*;
use crate::state::EndMobileAfter;

const PIXEL: u32 = 101;
/// The phone's hardware address on the home's own Wi-Fi.
const AT_HOME: &str = "02:00:00:00:00:07";

/// A Pixel is plugged into the box, and shares its internet or not.
fn plugged_in(sharing: bool, home_address: Option<&str>) -> Observation {
    Observation::mobile(MobileConnections {
        connections: vec![MobileConnection {
            number: PIXEL,
            serial: "EXAMPLE0001".into(),
            name: "Pixel 7a".into(),
            sharing,
            home_address: home_address.map(Into::into),
        }],
    })
}

/// An activated home whose internet cable is on port 1, with internet, at 10:00.
async fn home() -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock, _) = activated_with_a_tablet().await;
    mock.set_time(at(0).0);
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
    (engine, mock)
}

/// The same with a Pixel that shares its internet.
async fn home_with_a_phone() -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = home().await;
    engine.observed(plugged_in(true, None)).await.unwrap();
    engine.observed(upstream(PIXEL, 0, None, false)).await.unwrap();
    (engine, mock)
}

/// The HAL's clock reads `minute` past ten, as when its alarm goes off.
async fn it_is(engine: &Engine, mock: &MockHal, minute: u32) {
    mock.set_time(at(minute).0);
    let reading = mock.now().await.unwrap();
    engine.observed(Observation::clock(reading)).await.unwrap();
}

/// The line in use, the one it is leaving, and the phones to check, as the HAL was last handed them.
fn lines(mock: &MockHal) -> (Option<u32>, Option<u32>, Vec<u32>) {
    let networks = mock.networks().unwrap();
    (networks.wan, networks.leaving, networks.checked)
}

#[tokio::test]
async fn during_an_outage_a_phone_gives_the_home_its_internet_until_the_cable_has_worked_for_a_minute() {
    let (engine, mock) = home_with_a_phone().await;
    assert_eq!(lines(&mock), (Some(1), None, vec![]), "it waits, and isn't checked");
    let mut live = engine.subscribe();

    engine.observed(upstream(1, 0, Some(0), false)).await.unwrap();
    assert_eq!(lines(&mock), (Some(PIXEL), None, vec![]));
    engine.observed(upstream(PIXEL, 0, Some(1), true)).await.unwrap();
    let wan = engine.wans().unwrap().remove(0);
    let phone = &wan.status.mobile[0];
    assert_eq!((phone.name.as_str(), phone.in_use, phone.internet), ("Pixel 7a", true, true));
    assert_eq!((wan.spec.port, wan.status.internet), (Some(1), false), "the internet port stays");
    let told = std::iter::from_fn(|| live.try_recv().ok()).filter_map(|c| match c {
        Changed::Wan(wan) => Some(wan),
        _ => None,
    });
    assert_eq!(told.last(), Some(wan), "clients hear it as it is");

    mock.set_time(at(5).0);
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
    assert_eq!(lines(&mock), (Some(1), Some(PIXEL), vec![]), "what is open on the phone goes on there");
    assert_eq!(mock.alarm().unwrap().wake_at, Some(at(6)), "the HAL wakes the core for the end of it");
    it_is(&engine, &mock, 6).await;
    assert_eq!(lines(&mock), (Some(1), None, vec![]));
    assert_eq!(engine.revisions().unwrap().len(), 1, "it is nothing anyone changed");
}

#[tokio::test]
async fn the_cable_failing_within_the_minute_goes_back_to_the_phone() {
    let (engine, mock) = home_with_a_phone().await;
    engine.observed(unplugged(1)).await.unwrap();
    engine.observed(upstream(1, 1, Some(1), true)).await.unwrap();
    assert_eq!(lines(&mock), (Some(1), Some(PIXEL), vec![]));

    engine.observed(unplugged(1)).await.unwrap();

    assert_eq!(lines(&mock), (Some(PIXEL), None, vec![]));
}

#[tokio::test]
async fn the_owner_chooses_when_connections_leave_the_phone() {
    let (engine, mock) = home_with_a_phone().await;
    engine.observed(unplugged(1)).await.unwrap();
    engine.observed(upstream(1, 1, Some(1), true)).await.unwrap();

    let set = async |after| {
        let ends = WanSpecPatch { end_mobile_after: Some(after), ..WanSpecPatch::default() };
        engine.update_wan(&WanId::first(), &ends, root_on_the_web(), None).await
    };
    assert_eq!(set(EndMobileAfter::Never).await.unwrap().spec.end_mobile_after, EndMobileAfter::Never);
    assert_eq!((lines(&mock).1, mock.alarm().unwrap().wake_at), (Some(PIXEL), None));
    set(EndMobileAfter::AtOnce).await.unwrap();
    assert_eq!(lines(&mock).1, None);
    assert_eq!(engine.confirm_window().unwrap(), None, "it cuts nobody off");
}

#[tokio::test]
async fn a_phone_that_stops_sharing_during_an_outage_leaves_no_internet_and_the_port_as_it_was() {
    let (engine, mock) = home_with_a_phone().await;
    engine.observed(unplugged(1)).await.unwrap();

    engine.observed(plugged_in(false, None)).await.unwrap();
    engine.observed(unplugged(PIXEL)).await.unwrap();

    assert_eq!(lines(&mock), (Some(1), None, vec![]));
    let phone = &engine.wans().unwrap()[0].status.mobile[0];
    assert_eq!((phone.sharing, phone.in_use), (false, false));
}

#[tokio::test]
async fn a_phone_in_use_on_the_homes_own_wifi_gets_no_internet_there_and_is_taken_off_it_once() {
    let (engine, mock) = home_with_a_phone().await;
    engine.observed(lease(AT_HOME, "pixel")).await.unwrap();
    let sharing = || mock.reachability().unwrap().sharing;
    let taken_off = || mock.calls().iter().filter(|c| **c == Call::DropFromWifi(AT_HOME.into())).count();
    engine.observed(plugged_in(true, Some(AT_HOME))).await.unwrap();
    assert_eq!((sharing(), taken_off()), (vec![], 0), "it only waits");

    engine.observed(unplugged(1)).await.unwrap();
    engine.observed(upstream(PIXEL, 0, Some(1), true)).await.unwrap();
    assert_eq!((sharing(), taken_off()), (vec![AT_HOME.to_string()], 0), "nobody heard yet where it is");
    let on_the_wifi = wrenway_hal::Heard { addresses: vec![HeardAddress::on_wifi(AT_HOME)], ..Default::default() };
    engine.observed(Observation::heard(on_the_wifi)).await.unwrap();
    assert_eq!(taken_off(), 1);

    engine.observed(upstream(1, 1, Some(1), true)).await.unwrap();
    assert_eq!(sharing(), Vec::<String>::new(), "it has the home's internet again");
    engine.observed(unplugged(1)).await.unwrap();
    assert_eq!(taken_off(), 2, "once each time");
}

#[tokio::test]
async fn a_phone_tried_during_an_outage_is_taken_off_the_homes_wifi_too() {
    let (engine, mock) = home_with_a_phone().await;
    engine.observed(upstream(1, 0, Some(0), false)).await.unwrap();
    engine.observed(upstream(PIXEL, 0, None, false)).await.unwrap();
    assert_eq!(lines(&mock), (Some(PIXEL), None, vec![]));
    let mut phones = plugged_in(true, None);
    let other = MobileConnection {
        number: PIXEL + 1,
        serial: "EXAMPLE0002".into(),
        home_address: Some(AT_HOME.into()),
        ..phones.mobile.as_ref().unwrap().connections[0].clone()
    };
    phones.mobile.as_mut().unwrap().connections.push(other);
    engine.observed(phones).await.unwrap();
    assert_eq!(mock.reachability().unwrap().sharing, Vec::<String>::new(), "it has no address to be tried at");

    engine.observed(upstream(PIXEL + 1, 0, None, false)).await.unwrap();
    assert_eq!(lines(&mock), (Some(PIXEL), None, vec![PIXEL + 1]));
    assert_eq!(mock.reachability().unwrap().sharing, [AT_HOME]);

    engine.observed(upstream(PIXEL, 0, Some(1), true)).await.unwrap();
    assert_eq!(mock.reachability().unwrap().sharing, Vec::<String>::new(), "it only waits again");
}

#[tokio::test]
async fn setup_picks_mobile_internet_where_no_port_has_any_and_activate_keeps_it() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(plugged_in(true, None)).await.unwrap();
    engine.observed(upstream(PIXEL, 0, Some(0), true)).await.unwrap();
    listened_on_every_port(&engine).await;
    let spec = || engine.wans().unwrap().remove(0).spec;
    assert_eq!((spec().port, spec().mobile), (None, Some(true)));

    // A modem that is still starting: checked on, outside the home, and in nobody's way.
    engine.observed(upstream(3, 1, None, false)).await.unwrap();
    assert_eq!((spec().port, spec().mobile), (None, Some(true)));
    assert!(!mock.dhcp().unwrap().ports.contains(&3) && !mock.dhcp().unwrap().quiet_untagged);
    engine.observed(upstream(3, 1, Some(1), true)).await.unwrap();
    assert_eq!((spec().port, spec().mobile), (Some(3), Some(true)), "a port with internet goes first");
    engine.observed(quiet(3)).await.unwrap();

    engine.activate(root_on_the_web()).await.unwrap();
    assert_eq!((spec().port, spec().mobile), (None, Some(true)));
    assert_eq!(mock.dhcp().unwrap().ports, BOX, "every port belongs to the home");
    engine.observed(upstream(3, 1, Some(1), true)).await.unwrap();
    assert_eq!(lines(&mock).0, Some(PIXEL), "nothing on a port moves it from then on");
}

#[tokio::test]
async fn a_modem_still_starting_at_activate_keeps_its_port_unless_the_owner_chose_mobile_internet_alone() {
    for alone in [false, true] {
        let (engine, mock) = engine_with_password().await;
        engine.observed(plugged_in(true, None)).await.unwrap();
        engine.observed(upstream(PIXEL, 0, Some(0), true)).await.unwrap();
        listened_on_every_port(&engine).await;
        if alone {
            let spec = WanSpecPatch { port: Some(None), mobile: Some(true), ..WanSpecPatch::default() };
            engine.update_wan(&WanId::first(), &spec, None, None).await.unwrap();
        } else {
            engine.observed(upstream(3, 1, None, false)).await.unwrap();
        }
        engine.activate(root_on_the_web()).await.unwrap();

        let spec = engine.wans().unwrap().remove(0).spec;
        assert_eq!((spec.port, spec.mobile), ((!alone).then_some(3), Some(true)));
        assert_eq!(mock.dhcp().unwrap().ports.contains(&3), alone, "the modem never joins the home");
        assert_eq!(lines(&mock).0, Some(PIXEL));
        if !alone {
            engine.observed(upstream(3, 1, Some(2), true)).await.unwrap();
            assert_eq!(lines(&mock).0, Some(3), "the home goes over to it once its internet comes");
        }
    }
}

#[tokio::test]
async fn a_core_that_starts_while_the_home_is_on_a_phone_hands_the_hal_that_line_from_the_first() {
    let (engine, mock) = home_with_a_phone().await;
    for seen in [plugged_in(true, None), upstream(1, 0, Some(0), false), upstream(PIXEL, 0, Some(1), true)] {
        mock.report(seen.clone());
        engine.observed(seen).await.unwrap();
    }
    let before = mock.calls().len();
    engine.disconnected().await;

    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

    let handed = mock.calls().into_iter().skip(before).find_map(|call| match call {
        Call::ApplyNetworks(networks) => Some(networks.wan),
        _ => None,
    });
    assert_eq!(handed, Some(Some(PIXEL)));
}
