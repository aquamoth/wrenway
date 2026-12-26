//! The open door (#451, ADR 0023), with the areas the core works out for it: a device nobody has seen
//! before gets its very first address from the subnet of the group the door is open to, behind
//! Untrusted's rules until the core has let it in; it keeps that address once the door is closed, and
//! the next new device is Untrusted's again.

use wrenway_behaviour::{Probe, Testbed};
use wrenway_core::{
    changeset::Operation,
    derive,
    observations::{Ports, Readings, SeenDevice},
    open_door::{Door, OPEN_FOR},
    resources::{Author, Via},
    state::{AccountId, DeviceId, DeviceSpecPatch, GroupId, GroupSpecPatch, State},
};
use wrenway_hal::Hal;

use crate::{
    group_subnets::in_subnet_of,
    own_groups::{activated, address_of, made, seen},
};

/// Kids', alone on port 2.
const TABLET: &str = "02:00:00:00:00:01";
/// The new phone, which comes while the door is open, and the one that comes after.
const PHONE: &str = "02:00:00:00:00:02";
const LATE_PHONE: &str = "02:00:00:00:00:03";

/// The box's address in the new group's subnet, and in Untrusted's.
const KIDS: &str = "192.168.45.1";
const UNTRUSTED: &str = "192.168.44.1";

/// Hands the HAL what the core works out from `state` with `door` open, in the order the core does.
async fn hand(core: &impl Hal, state: &State, seen: &[SeenDevice], door: Option<&Door>) {
    let ports = Ports { all: vec![1, 2, 3], ..Ports::default() };
    let handed = derive::HandedOver::new();
    let desired = derive::desired(state, seen, &[], &ports, &Readings::new(), None, None, None, &handed, door);
    core.apply_reachability(desired.reachability).await.expect("reachability converges");
    core.apply_networks(desired.networks).await.expect("the networks converge");
    core.apply_dhcp(desired.dhcp).await.expect("the DHCP area converges");
}

#[tokio::test]
async fn a_new_devices_first_address_is_the_groups_while_the_door_is_open_and_it_keeps_it_after() {
    let (tablet_seen, phone_seen) = (seen("1", TABLET), seen("2", PHONE));
    let create =
        GroupSpecPatch { name: Some("Kids".into()), subnet: Some("192.168.45.0/24".into()), ..Default::default() };
    let kids = GroupId::own(1);
    let into_kids = |state: &State, seen: &[SeenDevice], id: &str| {
        let spec = DeviceSpecPatch { group: Some(kids.clone()), ..Default::default() };
        made(state, seen, Operation::UpdateDevice { id: DeviceId(id.into()), spec })
    };
    let before = [tablet_seen.clone()];
    let state = made(&activated(), &before, Operation::CreateGroup { spec: create });
    let state = into_kids(&state, &before, "1");
    let door = Door {
        id: 1,
        group: kids.clone(),
        opened_by: Author { account: AccountId::root(), via: Via::Web },
        opened_at: phone_seen.first_seen,
        closes_at: phone_seen.first_seen + OPEN_FOR,
        let_in: Vec::new(),
    };
    let bed = Testbed::start().await;
    let tablet = bed.plug_dhcp_client(2, "tablet", TABLET).await;
    let switch = bed.plug_switch(3).await;
    let core = bed.core();
    core.connect().await.unwrap();
    hand(&core, &state, &before, Some(&door)).await;
    let tablets = address_of(&bed, &tablet).await;

    let phone = bed.plug_dhcp_client_into(&switch, "phone", PHONE).await;
    let first = address_of(&bed, &phone).await;

    assert!(in_subnet_of(&first, KIDS), "its very first address is Kids': {first}");
    let to_the_tablet = [(&phone, Probe::Tcp(format!("{tablets}:22")))];
    assert_eq!(bed.answered(&to_the_tablet).await, [false], "Untrusted's rules until the core let it in");

    // The core hears its lease and lets it in, and then the door is closed.
    let after = [tablet_seen, phone_seen];
    let state = into_kids(&state, &after, "2");
    hand(&core, &state, &after, Some(&door)).await;
    assert_eq!(bed.answered(&to_the_tablet).await, [true], "one of Kids', with no new address");
    hand(&core, &state, &after, None).await;
    let again = address_of(&bed, &phone).await;
    let late_phone = bed.plug_dhcp_client_into(&switch, "late-phone", LATE_PHONE).await;
    let lates = address_of(&bed, &late_phone).await;

    assert_eq!(again, first, "it keeps its address");
    assert!(in_subnet_of(&lates, UNTRUSTED), "the door is closed, so the next one is Untrusted's: {lates}");
}
