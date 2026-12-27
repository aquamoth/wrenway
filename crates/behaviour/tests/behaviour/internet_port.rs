//! An activated appliance whose internet port nobody set (#488), with the areas the core works out for
//! it: a device on the internet side, found during setup and so in Home, gets no address from the box and
//! reaches nothing on it, before the provider answers and after, while the owner's own device on another
//! port keeps both. Once the owner sets the port, the internet works.

use std::time::Duration;

use wrenway_behaviour::{Core, INTERNET, Probe, Testbed};
use wrenway_core::{
    derive,
    observations::{Ports, SeenDevice},
    state::{DeviceId, DeviceSpec, GroupId, State},
    wiring::Wiring,
};
use wrenway_hal::{Hal, HeardAddress};

use crate::{
    group_subnets::in_subnet_of,
    networks::LAN,
    own_groups::{activated, address_of, seen},
};

const LAPTOP: &str = "02:00:00:00:00:01";
const NEIGHBOUR: &str = "02:00:00:00:00:21";
const AT_A_FIXED_ADDRESS: &str = "02:00:00:00:00:22";

/// Hands the HAL every area the core works out from `state`, with each device heard where it is.
async fn hand(core: &Core, state: &State, seen: &[SeenDevice]) {
    let heard = [(LAPTOP, 2), (NEIGHBOUR, 1), (AT_A_FIXED_ADDRESS, 1)];
    let heard_before = heard.map(|(address, port)| HeardAddress::on_port(address, port)).to_vec();
    let ports = Ports { all: vec![1, 2, 3], heard_before, ..Ports::default() };
    let wiring = Wiring::default();
    core.apply_reachability(derive::reachability(state, seen, &[], &wiring)).await.expect("reachability converges");
    core.apply_networks(derive::networks(state, &ports.leases, &wiring)).await.expect("the networks converge");
    core.apply_dhcp(derive::dhcp(state, &ports, seen, &[], None)).await.expect("the DHCP area converges");
}

#[tokio::test]
async fn activated_with_no_wan_the_internet_side_gets_no_address_and_no_page_before_and_after_the_provider_answers() {
    let mut seen = [seen("1", LAPTOP), seen("2", NEIGHBOUR), seen("3", AT_A_FIXED_ADDRESS)];
    seen[0].told.user_agent = Some("A browser someone signed in from".into());
    let mut state = State { wan_port: None, ..activated() };
    for id in ["1", "2", "3"] {
        let spec = DeviceSpec { name: id.into(), group: GroupId::home(), paused: false, icon: None };
        state.devices.insert(DeviceId(id.into()), spec);
    }
    let bed = Testbed::start().await;
    bed.serve_as_core().await;
    let outside = bed.plug_switch(1).await;
    bed.record_dhcp_answers_from(1).await;
    let neighbour = bed.plug_dhcp_client_into(&outside, "neighbour", NEIGHBOUR).await;
    let fixed = bed.plug_client_into(&outside, "fixed", AT_A_FIXED_ADDRESS, "192.168.37.77/24", LAN).await;
    let laptop = bed.plug_dhcp_client(2, "laptop", LAPTOP).await;
    let core = bed.core();
    core.connect().await.unwrap();
    hand(&core, &state, &seen).await;
    let page = |address: &str| Probe::Tcp(format!("{address}:443"));

    let got = address_of(&bed, &laptop).await;
    assert!(in_subnet_of(&got, LAN), "{got}");
    assert_eq!(bed.ask_for_address(&neighbour).await, None, "before the provider answers");
    assert_eq!(bed.answered(&[(&laptop, page(LAN)), (&fixed, page(LAN))]).await, [true, false]);

    bed.plug_isp_into(&outside).await;
    let answered = |o: &wrenway_hal::Observation| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some());
    // The box has asked there without an answer since it started, so it asks about once a minute by now.
    let answer = core.heard(0, Duration::from_secs(120), answered).await.expect("the provider's lease");
    let lease = answer.upstream.and_then(|u| u.lease).unwrap();
    hand(&core, &state, &seen).await;

    let theirs = address_of(&bed, &neighbour).await;
    assert!(theirs.starts_with("198.51.100."), "{theirs}, not the provider's");
    assert_eq!(
        bed.answered(&[(&laptop, page(LAN)), (&fixed, page(LAN)), (&neighbour, page(&lease.address))]).await,
        [true, false, false]
    );
    assert_eq!(bed.dhcp_answers_from(1).await, "", "the box answered DHCP on the internet side");

    // The owner chooses the port the internet cable is in.
    hand(&core, &State { wan_port: Some(1), ..state }, &seen).await;

    let mut online = false;
    for _ in 0..20 {
        online = bed.answered(&[(&laptop, Probe::Tcp(format!("{INTERNET}:7")))]).await == [true];
        if online {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(online, "the laptop reaches the internet");
}
