//! An access group the owner created (#222), with the areas the core works out for it: its devices
//! get addresses in its subnet and its rules (they reach each other and the internet, not Home, whose reach them, and
//! not the management), and once it is deleted they follow the group the owner moved them to. The
//! areas come from the core's own changeset and derivation, so this is what the core hands a HAL.

use std::time::Duration;

use wrenway_behaviour::{Client, Core, INTERNET, Probe, Testbed};
use wrenway_core::{
    changeset::{Context, Operation},
    derive,
    observations::{Ports, SeenDevice},
    state::{DeviceId, DeviceSpecPatch, GroupId, GroupSpec, GroupSpecPatch, LanSubnet, State},
    wiring::Wiring,
};
use wrenway_hal::Hal;

use crate::{group_subnets::in_subnet_of, networks::LAN};

/// In the new group, alone on port 2.
const TABLET: &str = "02:00:00:00:00:01";
/// Behind an unmanaged switch on port 3: the phone in Home, the laptop in the new group. So whatever
/// the tablet sends either passes the box.
const PHONE: &str = "02:00:00:00:00:02";
const LAPTOP: &str = "02:00:00:00:00:03";

/// The box's address in the new group's subnet, which the owner gave it, and in Visitors'.
const KIDS: &str = "192.168.45.1";
const VISITORS: &str = "192.168.43.1";

pub fn seen(id: &str, mac: &str) -> SeenDevice {
    let at = "2030-01-01T10:00:00Z".parse().unwrap();
    SeenDevice {
        id: DeviceId(id.into()),
        hardware_addresses: vec![mac.into()],
        ip_address: None,
        hostname: None,
        first_seen: at,
        first_leased: None,
        last_seen: at,
        generation: 0,
        told: Default::default(),
    }
}

/// An activated appliance with the WAN on port 1, Home on the LAN subnet and Visitors and Untrusted
/// on subnets of their own, as the core picks them.
pub fn activated() -> State {
    let mut state =
        State { activated: true, wan_port: Some(1), lan: Some(LanSubnet::slash_24(192, 168, 37)), ..State::default() };
    for (id, third, vlan) in [(GroupId::home(), 37, 10), (GroupId::visitors(), 43, 20), (GroupId::untrusted(), 44, 30)]
    {
        let spec = GroupSpec {
            subnet: Some(LanSubnet::slash_24(192, 168, third)),
            vlan: Some(vlan),
            ..id.default_spec().unwrap()
        };
        state.groups.insert(id, spec);
    }
    state
}

/// `state` with `operation` made, as the core makes it.
pub fn made(state: &State, seen: &[SeenDevice], operation: Operation) -> State {
    let context = Context { seen, ..Default::default() };
    operation.apply(state, &context).expect("it can be made").expect("it changes something").state
}

/// Hands the HAL every area the core works out from `state` that this needs, in the order the core
/// hands them: who may reach what first, then the networks, then who is served from where.
async fn hand(core: &Core, state: &State, seen: &[SeenDevice]) {
    let ports = Ports { all: vec![1, 2, 3], ..Ports::default() };
    let wiring = Wiring::default();
    core.apply_reachability(derive::reachability(state, seen, &[], &wiring)).await.expect("reachability converges");
    core.apply_networks(derive::networks(state, &ports.leases, &wiring)).await.expect("the networks converge");
    core.apply_dhcp(derive::dhcp(state, &ports, seen, &[], None)).await.expect("the DHCP area converges");
}

pub async fn address_of(bed: &Testbed, client: &Client) -> String {
    bed.ask_for_address(client).await.expect("an address")
}

fn tcp(to: impl std::fmt::Display) -> Probe {
    Probe::Tcp(to.to_string())
}

#[tokio::test]
async fn a_new_groups_devices_get_its_subnet_reach_each_other_and_the_internet_not_home_and_follow_its_deletion() {
    let seen = [seen("1", TABLET), seen("2", PHONE), seen("3", LAPTOP)];
    // The owner creates "Kids", with a subnet of their choosing, and moves the tablet and the laptop
    // into it; the phone goes to Home.
    let create =
        GroupSpecPatch { name: Some("Kids".into()), subnet: Some("192.168.45.0/24".into()), ..Default::default() };
    let mut state = made(&activated(), &seen, Operation::CreateGroup { spec: create });
    let kids = GroupId::own(1);
    for (id, group) in [("1", kids.clone()), ("3", kids.clone()), ("2", GroupId::home())] {
        let spec = DeviceSpecPatch { group: Some(group), ..Default::default() };
        state = made(&state, &seen, Operation::UpdateDevice { id: DeviceId(id.into()), spec });
    }
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let switch = bed.plug_switch(3).await;
    let phone = bed.plug_dhcp_client_into(&switch, "phone", PHONE).await;
    let laptop = bed.plug_dhcp_client_into(&switch, "laptop", LAPTOP).await;
    let core = bed.core();
    core.connect().await.unwrap();
    hand(&core, &state, &seen).await;
    core.heard(0, Duration::from_secs(10), |o| o.upstream.as_ref().is_some_and(|u| u.port == 1 && u.lease.is_some()))
        .await
        .expect("the WAN's lease");

    let (tablets, laptops, phones) =
        (address_of(&bed, &tablet).await, address_of(&bed, &laptop).await, address_of(&bed, &phone).await);

    assert!(in_subnet_of(&tablets, KIDS) && in_subnet_of(&laptops, KIDS), "{tablets} and {laptops}");
    assert!(in_subnet_of(&phones, LAN), "{phones}");
    let answered = bed
        .answered(&[
            (&tablet, tcp(format!("{INTERNET}:7"))),
            (&tablet, tcp(format!("{laptops}:22"))),
            (&tablet, tcp(format!("{phones}:22"))),
            (&tablet, tcp(format!("{KIDS}:443"))),
            (&phone, tcp(format!("{tablets}:22"))),
        ])
        .await;
    assert_eq!(
        answered,
        [true, true, false, false, true],
        "the internet and its group-mate, not Home, not the management; and Home reaches it"
    );

    // The owner turns it round: the new group may connect to Home, and Home to nobody.
    let connects =
        |to: &[GroupId]| GroupSpecPatch { reaches: Some(to.iter().cloned().collect()), ..Default::default() };
    let turned = made(&state, &seen, Operation::UpdateGroup { id: GroupId::home(), spec: connects(&[]) });
    let turned = made(&turned, &seen, Operation::UpdateGroup { id: kids.clone(), spec: connects(&[GroupId::home()]) });
    hand(&core, &turned, &seen).await;
    let answered =
        bed.answered(&[(&tablet, tcp(format!("{phones}:22"))), (&phone, tcp(format!("{tablets}:22")))]).await;
    assert_eq!(answered, [true, false], "as the owner said");

    // Deleted, with its devices moved to Visitors: they follow when they ask again, behind Visitors' rules.
    let deleted = made(&state, &seen, Operation::DeleteGroup { id: kids, devices_to: GroupId::visitors() });
    hand(&core, &deleted, &seen).await;
    let (tablets, laptops) = (address_of(&bed, &tablet).await, address_of(&bed, &laptop).await);

    assert!(in_subnet_of(&tablets, VISITORS) && in_subnet_of(&laptops, VISITORS), "{tablets} and {laptops}");
    let answered =
        bed.answered(&[(&tablet, tcp(format!("{INTERNET}:7"))), (&tablet, tcp(format!("{laptops}:22")))]).await;
    assert_eq!(answered, [true, false], "Visitors reach the internet, and nobody else");
}

#[tokio::test]
async fn moving_to_untrusted_cuts_management_before_renewal_behind_a_plain_switch() {
    let seen = [seen("1", PHONE), seen("2", TABLET)];
    let place = |state: &State, id: &str, group| {
        let spec = DeviceSpecPatch { group: Some(group), ..Default::default() };
        made(state, &seen, Operation::UpdateDevice { id: DeviceId(id.into()), spec })
    };
    let home = place(&activated(), "1", GroupId::home());
    let home = place(&home, "2", GroupId::home());
    let bed = Testbed::start().await;
    bed.plug_isp(1).await;
    let switch = bed.plug_switch(3).await;
    let phone = bed.plug_dhcp_client_into(&switch, "phone", PHONE).await;
    let core = bed.core();
    core.connect().await.unwrap();
    hand(&core, &home, &seen).await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let peer = address_of(&bed, &tablet).await;
    let address = address_of(&bed, &phone).await;
    assert!(in_subnet_of(&address, LAN));
    bed.serve_as_core().await;
    let mut session = bed.connect(&phone, &format!("{LAN}:443")).await;
    assert_eq!(session.exchange("before").await, Ok("before".into()));
    let probes = [
        (&phone, tcp(format!("{LAN}:443"))),
        (&phone, Probe::Dns(LAN.into())),
        (&phone, tcp(format!("{peer}:22"))),
        (&tablet, tcp(format!("{address}:22"))),
    ];
    assert_eq!(bed.answered(&probes).await, [true, true, true, true]);

    hand(&core, &place(&home, "1", GroupId::untrusted()), &seen).await;
    assert_eq!(bed.address(&phone).await, Some(address));
    assert_eq!(
        bed.answered(&probes).await,
        [false, true, false, true],
        "only DNS remains reachable, and Home reaches it"
    );
    assert!(session.exchange("after").await.is_err(), "the open management session is cut");
}
