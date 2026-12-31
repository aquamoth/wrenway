use wrenway_hal::{AccessGroup, Reachability};

use super::{devices, infrastructure};
use crate::{
    observations::{SeenDevice, SeenInfrastructure},
    state::{GroupId, State},
    wiring::Wiring,
};

/// The reachability area: every access group that routes (all but the Black hole), the groups owners
/// created included, with what its spec says its devices may reach (its own too, [`GroupId::reaches_itself`]),
/// and who is in it; and until Activate the setup group too.
///
/// **Until Activate** the box is closed but usable: every device the appliance has seen, and every
/// switch and access point, is in the setup group ([`GroupId::setup`]), whatever its own group
/// says. The setup group is captive (every name the device looks up answers with the appliance, and
/// its plain HTTP lands on the doorway), has management access so that any device can open setup,
/// has no internet, and reaches no group, itself included. The one exception is the device driving
/// setup, once the admin password is saved: it is in Home, with the internet. Nothing is
/// black-holed and nothing is paused, and a hardware address the core hasn't heard of yet gets the
/// setup group's rules (`default_group`).
///
/// **From Activate on** there is no setup group, and each device is in its access group: the one
/// someone placed it in, or Untrusted, which an address the core hasn't heard of yet gets too. One in
/// the Black hole, or in a group that doesn't exist, is black-holed. One in a group that routes is
/// paused while it is paused on its own or its group is: it stays in its group and is listed in
/// `paused` too. A black-holed one is only black-holed, since it reaches nothing anyway.
///
/// **A switch or an access point** is in no access group (#179, see `infrastructure::placed_in`):
/// one nobody trusted yet has Untrusted's rules for its own traffic from Activate on (and is paused
/// with it), one in the Black hole is black-holed, and one trusted is in the **Infrastructure
/// network** ([`GroupId::infrastructure`]), before Activate too, where it reaches the appliance
/// (DHCP, DNS, RADIUS, and the appliance reads it over SNMP) and the internet, before Activate too
/// (#214: an adopted OpenWrt gets its packages from OpenWrt's feed), but no device, nor the
/// management. Every access group with management access reaches it, so the owner can open its own
/// settings page; the setup and recovery groups, which reach nothing, don't.
/// It is listed even with nobody in it, and is never paused.
///
/// **What a switch or an access point in the Black hole cuts off** (`wiring`'s [`crate::wiring::CutOff`],
/// #180) is black-holed too, from Activate on: every hardware address behind it, in no group and not
/// paused, though each device keeps its own group, which it is back in once the switch is out of the
/// Black hole, or it turns up on another port; and the box's ports such a one is on carry nothing
/// (`black_hole_ports`).
pub fn reachability(
    state: &State,
    seen: &[SeenDevice],
    infrastructure: &[SeenInfrastructure],
    wiring: &Wiring,
) -> Reachability {
    let (seen, infrastructure) =
        (super::known_devices(state, seen), super::known_infrastructure(state, infrastructure));
    let (seen, infrastructure) = (seen.as_ref(), infrastructure.as_ref());
    let access_groups = super::groups(state, None);
    let mut groups: Vec<AccessGroup> = access_groups
        .iter()
        .filter_map(|group| {
            // The Black hole's devices are in no group: all they send is dropped.
            if group.id == GroupId::black_hole() {
                return None;
            }
            let itself = group.id.reaches_itself().then_some(&group.id);
            Some(AccessGroup {
                devices: vec![],
                reaches: itself.into_iter().chain(&group.spec.reaches).map(|g| g.0.clone()).collect(),
                internet: group.spec.internet,
                management: group.spec.management,
                captive: false,
                // Nothing is counted of a household that is still setting up.
                sites: state.activated && group.spec.count_sites,
                id: group.id.0.clone(),
            })
        })
        .collect();
    for group in groups.iter_mut().filter(|g| g.management) {
        group.reaches.push(GroupId::infrastructure().0);
    }
    groups.push(infrastructure_network());
    if !state.activated {
        groups.push(setup_group());
    }
    let paused_groups: Vec<GroupId> = access_groups.into_iter().filter(|g| g.spec.paused).map(|g| g.id).collect();
    let (mut black_hole, mut paused) = (Vec::new(), Vec::new());
    let placed = seen
        .iter()
        .map(|seen| {
            let spec = devices::spec(state, seen);
            let paused = spec.paused || paused_groups.contains(&spec.group);
            (devices::placed_in(state, seen), seen.hardware_addresses.clone(), paused)
        })
        .chain(infrastructure.iter().map(|item| {
            let group = infrastructure::placed_in(state, item);
            let paused = paused_groups.contains(&group);
            (group, vec![item.hardware_address.clone()], paused)
        }));
    for (group, addresses, is_paused) in placed {
        let Some(routed) = groups.iter_mut().find(|routed| routed.id == group.0) else {
            black_hole.extend(addresses);
            continue;
        };
        routed.devices.extend(addresses.iter().cloned());
        if state.activated && is_paused {
            paused.extend(addresses);
        }
    }
    for members in groups.iter_mut().map(|g| &mut g.devices).chain([&mut black_hole, &mut paused]) {
        members.sort();
        members.dedup();
    }
    let mut black_hole_ports = Vec::new();
    if state.activated {
        let cut = |address: &String| wiring.cut_off.addresses.contains(&address.to_ascii_lowercase());
        for members in groups.iter_mut().map(|g| &mut g.devices).chain([&mut paused]) {
            black_hole.extend(members.iter().filter(|a| cut(a)).cloned());
            members.retain(|a| !cut(a));
        }
        let listed: std::collections::BTreeSet<String> = black_hole.iter().map(|a| a.to_ascii_lowercase()).collect();
        black_hole.extend(wiring.cut_off.addresses.iter().filter(|a| !listed.contains(*a)).cloned());
        black_hole.sort();
        black_hole.dedup();
        black_hole_ports = wiring.cut_off.ports.clone();
    }
    let default_group = if state.activated { GroupId::untrusted() } else { GroupId::setup() };
    Reachability {
        groups,
        default_group: default_group.0,
        black_hole,
        black_hole_ports,
        paused,
        ..Reachability::default()
    }
}

/// The reachability area with `admitted`, the hardware address the recovery admits now
/// ([`crate::recovery::alone`]), let through to the appliance's management, and to nothing more.
///
/// Before Activate it changes nothing: the setup group has management access already, and nothing
/// is black-holed or paused. From Activate on, a device whose own group reaches the management, and
/// isn't paused, stays where it is; any other (in a group without it, paused, or in the Black hole)
/// leaves its place for the recovery group ([`GroupId::recovery`]): management access, no internet,
/// reaching no group, itself included. It is there only while the rule holds: the next area handed
/// once it no longer does puts the device back where its group says.
pub fn admitting(mut reach: Reachability, state: &State, admitted: Option<&str>) -> Reachability {
    let Some(address) = admitted.filter(|_| state.activated) else {
        return reach;
    };
    let managed = reach.groups.iter().any(|g| g.management && g.devices.iter().any(|d| d == address));
    if managed && !reach.paused.iter().any(|d| d == address) {
        return reach;
    }
    for members in reach.groups.iter_mut().map(|g| &mut g.devices).chain([&mut reach.black_hole, &mut reach.paused]) {
        members.retain(|d| d != address);
    }
    reach.groups.push(AccessGroup {
        id: GroupId::recovery().0,
        devices: vec![address.to_string()],
        reaches: vec![],
        internet: false,
        management: true,
        captive: false,
        sites: false,
    });
    reach
}

/// The reachability area while Activate's confirm window is open (`activating`, #300): Untrusted
/// reaches the appliance's management too, as Home does. A phone that drove setup on the setup
/// Wi-Fi and joins the household's under another hardware address is a new device there, in
/// Untrusted: so its page reaches the router, where its session proves it is the device that drove
/// setup ([`crate::engine::Engine::join_setup_device`]). The API still needs a session, so this
/// opens nothing without the admin password. Once the window closes, confirmed or reverted, the next
/// area handed has Untrusted back to its own rules.
pub fn activating(mut reach: Reachability, activating: bool) -> Reachability {
    if activating {
        for group in reach.groups.iter_mut().filter(|g| g.id == GroupId::untrusted().0) {
            group.management = true;
        }
    }
    reach
}

/// The Infrastructure network's rules: the internet, before Activate too, no management, reaching no
/// group, itself included.
fn infrastructure_network() -> AccessGroup {
    AccessGroup {
        id: GroupId::infrastructure().0,
        devices: vec![],
        reaches: vec![],
        internet: true,
        management: false,
        captive: false,
        sites: false,
    }
}

/// The setup group's rules: captive, with management access, no internet, reaching no group.
fn setup_group() -> AccessGroup {
    AccessGroup {
        id: GroupId::setup().0,
        devices: vec![],
        reaches: vec![],
        internet: false,
        management: true,
        captive: true,
        sites: false,
    }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::AccessGroup;

    use super::*;
    use crate::state::{Account, AccountId, DeviceId, DeviceSpec, GroupId, GroupSpec, Role};

    fn seen(id: &str, addresses: &[&str]) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: addresses.iter().map(|a| a.to_string()).collect(),
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            first_leased: None,
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    fn group(id: &str, devices: &[&str], reaches: &[&str], management: bool) -> AccessGroup {
        AccessGroup {
            id: id.into(),
            devices: devices.iter().map(|d| d.to_string()).collect(),
            reaches: reaches.iter().map(|r| r.to_string()).collect(),
            internet: true,
            management,
            captive: false,
            sites: false,
        }
    }

    /// The built-in groups that route, with these devices in each: Home, with management access,
    /// reaches the Infrastructure network too.
    fn routed(home: &[&str], visitors: &[&str], untrusted: &[&str]) -> Vec<AccessGroup> {
        vec![
            group("home", home, &["home", "untrusted", "visitors", "infrastructure"], true),
            group("visitors", visitors, &[], false),
            group("untrusted", untrusted, &[], false),
        ]
    }

    /// The Infrastructure network with these switches and access points, with the internet or not.
    fn infrastructure_network(items: &[&str], internet: bool) -> AccessGroup {
        AccessGroup { internet, ..group("infrastructure", items, &[], false) }
    }

    /// Every group from Activate on: the built-in groups that route, with these devices in each,
    /// and the Infrastructure network, empty.
    fn groups(home: &[&str], visitors: &[&str], untrusted: &[&str]) -> Vec<AccessGroup> {
        let mut all = routed(home, visitors, untrusted);
        all.push(infrastructure_network(&[], true));
        all
    }

    /// Every group before Activate: the built-in groups that route, with only Home holding anyone
    /// (the device driving setup), the Infrastructure network, empty and with the internet, and then
    /// the setup group with these devices.
    fn before_activate(home: &[&str], setup: &[&str]) -> Vec<AccessGroup> {
        let mut all = routed(home, &[], &[]);
        all.push(infrastructure_network(&[], true));
        all.push(AccessGroup {
            id: "setup".into(),
            devices: setup.iter().map(|d| d.to_string()).collect(),
            reaches: vec![],
            internet: false,
            management: true,
            captive: true,
            sites: false,
        });
        all
    }

    fn strings(addresses: &[&str]) -> Vec<String> {
        addresses.iter().map(|a| a.to_string()).collect()
    }

    /// Setup driven by device `id`, with the admin password saved.
    fn driven_by(id: &str) -> State {
        let root = Account { role: Role::Owner, password_hash: "$argon2id$v=19$not-a-real-hash".into() };
        State {
            driving_setup: Some(DeviceId(id.into())),
            accounts: [(AccountId::root(), root)].into(),
            ..State::default()
        }
    }

    fn placed(state: &mut State, id: &str, group: GroupId) {
        state
            .devices
            .insert(DeviceId(id.into()), DeviceSpec { name: format!("device {id}"), group, paused: false, icon: None });
    }

    // ---- before Activate: the setup group ----

    #[test]
    fn before_activate_the_setup_group_is_captive_with_management_and_no_internet_and_reaches_no_group() {
        assert_eq!(
            reachability(&State::default(), &[], &[], &Wiring::default()),
            Reachability {
                groups: before_activate(&[], &[]),
                default_group: "setup".into(),
                black_hole: vec![],
                black_hole_ports: vec![],
                paused: vec![],
                ..Reachability::default()
            }
        );
    }

    #[test]
    fn before_activate_an_address_in_no_list_gets_the_setup_groups_rules() {
        assert_eq!(
            reachability(&driven_by("1"), &[seen("1", &["02:00:00:00:00:01"])], &[], &Wiring::default()).default_group,
            "setup"
        );
    }

    #[test]
    fn before_the_admin_password_is_saved_the_device_driving_setup_is_in_the_setup_group_like_every_other() {
        let state = State { driving_setup: Some(DeviceId("1".into())), ..State::default() };

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[], &Wiring::default());

        assert_eq!(reach.groups, before_activate(&[], &["02:00:00:00:00:01"]));
    }

    #[test]
    fn before_activate_every_address_of_every_device_is_in_the_setup_group_whatever_its_group_and_none_is_black_holed()
    {
        let mut state = State::default();
        placed(&mut state, "1", GroupId::home());
        placed(&mut state, "3", GroupId::black_hole());
        placed(&mut state, "4", GroupId("gone".into()));
        let devices = [
            seen("1", &["02:00:00:00:00:02"]),
            seen("2", &["02:00:00:00:00:01", "02:00:00:00:00:03"]),
            seen("3", &["02:00:00:00:00:04"]),
            seen("4", &["02:00:00:00:00:05"]),
        ];

        assert_eq!(
            reachability(&state, &devices, &[], &Wiring::default()),
            Reachability {
                groups: before_activate(
                    &[],
                    &[
                        "02:00:00:00:00:01",
                        "02:00:00:00:00:02",
                        "02:00:00:00:00:03",
                        "02:00:00:00:00:04",
                        "02:00:00:00:00:05"
                    ]
                ),
                default_group: "setup".into(),
                black_hole: vec![],
                black_hole_ports: vec![],
                paused: vec![],
                ..Reachability::default()
            }
        );
    }

    #[test]
    fn before_activate_the_device_driving_setup_alone_is_in_home_with_the_internet_whatever_its_group() {
        let mut state = driven_by("2");
        placed(&mut state, "1", GroupId::home());
        placed(&mut state, "2", GroupId::visitors());
        let devices = [seen("1", &["02:00:00:00:00:01"]), seen("2", &["02:00:00:00:00:03", "02:00:00:00:00:02"])];

        assert_eq!(
            reachability(&state, &devices, &[], &Wiring::default()),
            Reachability {
                groups: before_activate(&["02:00:00:00:00:02", "02:00:00:00:00:03"], &["02:00:00:00:00:01"]),
                default_group: "setup".into(),
                black_hole: vec![],
                black_hole_ports: vec![],
                paused: vec![],
                ..Reachability::default()
            }
        );
    }

    #[test]
    fn before_activate_the_device_driving_setup_is_not_paused_whatever_is_paused() {
        let mut state = driven_by("1");
        placed(&mut state, "1", GroupId::home());
        pause_device(&mut state, "1", true);
        pause_group(&mut state, GroupId::home(), true);

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[], &Wiring::default());

        assert_eq!(reach.groups[0].devices, ["02:00:00:00:00:01"]);
        assert_eq!(reach.paused, Vec::<String>::new());
    }

    #[test]
    fn before_activate_a_device_in_the_setup_group_is_not_paused_whatever_is_paused() {
        let mut state = State::default();
        placed(&mut state, "1", GroupId::home());
        pause_device(&mut state, "1", true);
        pause_group(&mut state, GroupId::home(), true);

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[], &Wiring::default());

        assert_eq!((reach.groups, reach.paused), (before_activate(&[], &["02:00:00:00:00:01"]), vec![]));
    }

    // ---- from Activate on ----

    #[test]
    fn after_activate_there_is_no_setup_group_and_an_address_in_no_list_gets_untrusteds_rules() {
        let state = State { activated: true, ..State::default() };

        assert_eq!(
            reachability(&state, &[], &[], &Wiring::default()),
            Reachability {
                groups: groups(&[], &[], &[]),
                default_group: "untrusted".into(),
                black_hole: vec![],
                black_hole_ports: vec![],
                paused: vec![],
                ..Reachability::default()
            }
        );
    }

    #[test]
    fn while_activates_window_is_open_untrusted_alone_gains_the_management_and_reaches_nothing_more() {
        let state = State { activated: true, ..State::default() };
        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[], &Wiring::default());

        let activating = activating(reach.clone(), true);

        let mut expected = groups(&[], &[], &["02:00:00:00:00:01"]);
        expected[2].management = true;
        assert_eq!(activating, Reachability { groups: expected, ..reach.clone() });
        assert_eq!(super::activating(reach.clone(), false), reach, "any other time");
    }

    #[test]
    fn after_activate_each_device_is_in_its_access_group_and_the_black_hole_stays_black_holed() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::home());
        placed(&mut state, "2", GroupId::visitors());
        placed(&mut state, "3", GroupId::black_hole());
        // Device 4 is one nobody touched: it is in Untrusted, where every new device lands.
        let devices = [
            seen("1", &["02:00:00:00:00:12", "02:00:00:00:00:11"]),
            seen("2", &["02:00:00:00:00:21"]),
            seen("3", &["02:00:00:00:00:31"]),
            seen("4", &["02:00:00:00:00:41"]),
        ];

        assert_eq!(
            reachability(&state, &devices, &[], &Wiring::default()),
            Reachability {
                groups: groups(
                    &["02:00:00:00:00:11", "02:00:00:00:00:12"],
                    &["02:00:00:00:00:21"],
                    &["02:00:00:00:00:41"]
                ),
                default_group: "untrusted".into(),
                black_hole: strings(&["02:00:00:00:00:31"]),
                black_hole_ports: vec![],
                paused: vec![],
                ..Reachability::default()
            }
        );
    }

    #[test]
    fn after_activate_a_device_in_a_group_that_does_not_exist_is_black_holed() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId("gone".into()));

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[], &Wiring::default());

        assert_eq!(reach.black_hole, strings(&["02:00:00:00:00:01"]));
        assert_eq!(reach.groups, groups(&[], &[], &[]));
    }

    #[test]
    fn home_with_its_management_access_turned_off_reaches_everything_else_it_did_but_the_infrastructure_network() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::home());
        state
            .groups
            .insert(GroupId::home(), GroupSpec { management: false, ..GroupId::home().default_spec().unwrap() });

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[], &Wiring::default());

        let mut expected = groups(&["02:00:00:00:00:01"], &[], &[]);
        expected[0].management = false;
        expected[0].reaches = strings(&["home", "untrusted", "visitors"]);
        assert_eq!(reach.groups, expected);
    }

    #[test]
    fn each_group_reaches_the_groups_and_the_internet_its_spec_says_and_nobody_the_black_hole() {
        let mut state = State { activated: true, ..State::default() };
        let spec = |reaches: &[&str], internet| GroupSpec {
            reaches: reaches.iter().map(|id| GroupId(id.to_string())).collect(),
            internet,
            ..GroupId::visitors().default_spec().unwrap()
        };
        state.groups.insert(GroupId::own(1), spec(&["home"], false));
        state.groups.insert(GroupId::visitors(), spec(&["1"], true));

        let groups = reachability(&state, &[], &[], &Wiring::default()).groups;

        let rules: Vec<_> = groups.iter().map(|g| (g.id.as_str(), g.reaches.join(" "), g.internet)).collect();
        assert_eq!(
            rules,
            [
                ("home", "home untrusted visitors infrastructure".into(), true),
                ("1", "1 home".into(), false),
                ("visitors", "1".into(), true),
                ("untrusted", String::new(), true),
                ("infrastructure", String::new(), true),
            ]
        );
    }

    // ---- pauses ----

    fn pause_group(state: &mut State, id: GroupId, paused: bool) {
        let spec = GroupSpec { paused, ..id.default_spec().unwrap() };
        state.groups.insert(id, spec);
    }

    fn pause_device(state: &mut State, id: &str, paused: bool) {
        state.devices.get_mut(&DeviceId(id.into())).unwrap().paused = paused;
    }

    /// An activated appliance with two devices in Home (the first with two addresses) and one in
    /// Visitors.
    fn activated_with_home_and_visitors() -> (State, [SeenDevice; 3]) {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::home());
        placed(&mut state, "2", GroupId::home());
        placed(&mut state, "3", GroupId::visitors());
        let devices = [
            seen("1", &["02:00:00:00:00:12", "02:00:00:00:00:11"]),
            seen("2", &["02:00:00:00:00:21"]),
            seen("3", &["02:00:00:00:00:31"]),
        ];
        (state, devices)
    }

    #[test]
    fn pausing_a_group_puts_every_device_in_it_on_pause_and_they_stay_in_it() {
        let (mut state, devices) = activated_with_home_and_visitors();

        pause_group(&mut state, GroupId::home(), true);

        let reach = reachability(&state, &devices, &[], &Wiring::default());
        assert_eq!(
            reach.groups,
            groups(&["02:00:00:00:00:11", "02:00:00:00:00:12", "02:00:00:00:00:21"], &["02:00:00:00:00:31"], &[])
        );
        assert_eq!(reach.paused, strings(&["02:00:00:00:00:11", "02:00:00:00:00:12", "02:00:00:00:00:21"]));
    }

    #[test]
    fn pausing_a_device_pauses_only_that_device() {
        let (mut state, devices) = activated_with_home_and_visitors();

        pause_device(&mut state, "1", true);

        let reach = reachability(&state, &devices, &[], &Wiring::default());
        assert_eq!(reach.paused, strings(&["02:00:00:00:00:11", "02:00:00:00:00:12"]));
        assert_eq!(
            reach.groups,
            reachability(&activated_with_home_and_visitors().0, &devices, &[], &Wiring::default()).groups,
            "its group is untouched"
        );
    }

    #[test]
    fn resuming_restores_the_earlier_reachability() {
        let (mut state, devices) = activated_with_home_and_visitors();
        let before = reachability(&state, &devices, &[], &Wiring::default());
        pause_group(&mut state, GroupId::visitors(), true);
        pause_device(&mut state, "2", true);
        assert_ne!(reachability(&state, &devices, &[], &Wiring::default()), before);

        pause_group(&mut state, GroupId::visitors(), false);
        pause_device(&mut state, "2", false);

        assert_eq!(reachability(&state, &devices, &[], &Wiring::default()), before);
    }

    #[test]
    fn a_device_paused_on_its_own_stays_paused_when_its_group_is_paused_and_resumed() {
        let (mut state, devices) = activated_with_home_and_visitors();
        pause_device(&mut state, "2", true);

        pause_group(&mut state, GroupId::home(), true);
        pause_group(&mut state, GroupId::home(), false);

        assert_eq!(reachability(&state, &devices, &[], &Wiring::default()).paused, strings(&["02:00:00:00:00:21"]));
    }

    #[test]
    fn a_new_device_that_lands_in_a_paused_untrusted_is_paused_too() {
        let mut state = State { activated: true, ..State::default() };
        pause_group(&mut state, GroupId::untrusted(), true);

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[], &Wiring::default());

        assert_eq!(reach.groups, groups(&[], &[], &["02:00:00:00:00:01"]));
        assert_eq!(reach.paused, strings(&["02:00:00:00:00:01"]));
    }

    #[test]
    fn a_black_holed_device_is_only_black_holed_whatever_is_paused() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::black_hole());
        pause_device(&mut state, "1", true);
        pause_group(&mut state, GroupId::black_hole(), true);

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &[], &Wiring::default());

        assert_eq!((reach.black_hole, reach.paused), (strings(&["02:00:00:00:00:01"]), vec![]));
    }

    // ---- switches and access points ----

    fn switch(id: &str, address: &str) -> SeenInfrastructure {
        SeenInfrastructure {
            id: crate::state::InfrastructureId(id.into()),
            kind: crate::state::InfrastructureKind::Switch,
            hardware_address: address.into(),
            ip_address: Some("192.0.2.21".into()),
            name: Some(format!("switch {id}")),
            model: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            radius_asked: None,
            connected_unasked: None,
            // Reached over Wi-Fi, so trusted only as the owner says (#203).
            over_wifi: true,
            found_after_activate: false,
            generation: 0,
        }
    }

    /// Sets switch `id` as trusted or not, in the Black hole or not.
    fn switch_set(state: &mut State, id: &str, trusted: bool, black_hole: bool) {
        let intent = crate::state::InfrastructureIntent {
            name: format!("switch {id}"),
            black_hole,
            trusted,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(crate::state::InfrastructureId(id.into()), intent);
    }

    /// Switch 1, nobody touched; 2, trusted; 3, in the Black hole; 4, trusted, in the Black hole.
    fn four_switches(state: &mut State) -> [SeenInfrastructure; 4] {
        switch_set(state, "2", true, false);
        switch_set(state, "3", false, true);
        switch_set(state, "4", true, true);
        ["1", "2", "3", "4"].map(|n| switch(n, &format!("02:00:00:00:00:2{n}")))
    }

    #[test]
    fn before_activate_a_trusted_switch_is_in_the_infrastructure_network_with_the_internet_and_every_other_in_setup() {
        let mut state = State::default();
        let switches = four_switches(&mut state);

        let reach = reachability(&state, &[seen("1", &["02:00:00:00:00:01"])], &switches, &Wiring::default());

        let mut expected = routed(&[], &[], &[]);
        expected.push(infrastructure_network(&["02:00:00:00:00:22"], true));
        expected.push(before_activate(&[], &[]).pop().unwrap());
        expected.last_mut().unwrap().devices =
            strings(&["02:00:00:00:00:01", "02:00:00:00:00:21", "02:00:00:00:00:23", "02:00:00:00:00:24"]);
        assert_eq!(reach.groups, expected);
        assert_eq!(reach.black_hole, Vec::<String>::new());
    }

    #[test]
    fn after_activate_a_trusted_switch_is_in_the_infrastructure_network_one_not_trusted_yet_in_untrusted() {
        let mut state = State { activated: true, ..State::default() };
        let switches = four_switches(&mut state);

        let reach = reachability(&state, &[], &switches, &Wiring::default());

        let mut expected = routed(&[], &[], &["02:00:00:00:00:21"]);
        expected.push(infrastructure_network(&["02:00:00:00:00:22"], true));
        assert_eq!(reach.groups, expected);
        assert_eq!(reach.black_hole, strings(&["02:00:00:00:00:23", "02:00:00:00:00:24"]), "trusted or not");
    }

    #[test]
    fn the_infrastructure_network_reaches_the_internet_and_no_device_and_only_groups_with_management_reach_it() {
        let state = State { activated: true, ..State::default() };

        let reach = reachability(&state, &[], &[], &Wiring::default());

        let infrastructure = reach.groups.iter().find(|g| g.id == "infrastructure").unwrap();
        assert_eq!((infrastructure.internet, infrastructure.management, infrastructure.captive), (true, false, false));
        assert_eq!(infrastructure.reaches, Vec::<String>::new());
        let reaching: Vec<&str> = reach
            .groups
            .iter()
            .filter(|g| g.reaches.iter().any(|r| r == "infrastructure"))
            .map(|g| g.id.as_str())
            .collect();
        assert_eq!(reaching, ["home"]);
    }

    #[test]
    fn from_activate_a_switch_nobody_trusted_yet_is_paused_while_untrusted_is_and_a_trusted_one_never() {
        let mut state = State::default();
        pause_group(&mut state, GroupId::untrusted(), true);
        switch_set(&mut state, "2", true, false);
        let switches = [switch("1", "02:00:00:00:00:21"), switch("2", "02:00:00:00:00:22")];
        assert_eq!(
            reachability(&state, &[], &switches, &Wiring::default()).paused,
            Vec::<String>::new(),
            "before Activate"
        );

        state.activated = true;

        let reach = reachability(&state, &[], &switches, &Wiring::default());
        assert_eq!(reach.groups[2].devices, strings(&["02:00:00:00:00:21"]));
        assert_eq!(reach.paused, strings(&["02:00:00:00:00:21"]));
    }

    // ---- the recovery ----

    fn recovery(devices: &[&str]) -> AccessGroup {
        AccessGroup {
            id: "recovery".into(),
            devices: strings(devices),
            reaches: vec![],
            internet: false,
            management: true,
            captive: false,
            sites: false,
        }
    }

    #[test]
    fn from_activate_the_device_the_recovery_admits_leaves_its_place_for_the_recovery_group_black_hole_and_pause_included()
     {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::black_hole());
        placed(&mut state, "2", GroupId::visitors());
        state.devices.get_mut(&DeviceId("2".into())).unwrap().paused = true;
        let devices = [seen("1", &["02:00:00:00:00:01"]), seen("2", &["02:00:00:00:00:02"])];
        let reach = || reachability(&state, &devices, &[], &Wiring::default());

        let black_holed = admitting(reach(), &state, Some("02:00:00:00:00:01"));
        let paused = admitting(reach(), &state, Some("02:00:00:00:00:02"));
        let unheard_of = admitting(reach(), &state, Some("02:00:00:00:00:09"));

        assert_eq!(black_holed.black_hole, Vec::<String>::new());
        assert_eq!(black_holed.groups.last(), Some(&recovery(&["02:00:00:00:00:01"])));
        assert_eq!(paused.paused, Vec::<String>::new());
        assert_eq!(paused.groups.iter().find(|g| g.id == "visitors").unwrap().devices, Vec::<String>::new());
        assert_eq!(paused.groups.last(), Some(&recovery(&["02:00:00:00:00:02"])));
        assert_eq!(
            unheard_of.groups.last(),
            Some(&recovery(&["02:00:00:00:00:09"])),
            "one the core has no lease of yet"
        );
        assert_eq!(admitting(reach(), &state, None), reach(), "nobody admitted: nothing changes");
    }

    #[test]
    fn a_device_whose_group_reaches_the_management_unpaused_stays_and_before_activate_nothing_changes() {
        let mut state = State { activated: true, ..State::default() };
        placed(&mut state, "1", GroupId::home());
        let devices = [seen("1", &["02:00:00:00:00:01"])];
        let reach = reachability(&state, &devices, &[], &Wiring::default());
        assert_eq!(admitting(reach.clone(), &state, Some("02:00:00:00:00:01")), reach);

        let before = driven_by("2");
        let reach = reachability(&before, &devices, &[], &Wiring::default());
        assert_eq!(admitting(reach.clone(), &before, Some("02:00:00:00:00:01")), reach, "the setup group has it");
    }

    // ---- what a switch or an access point in the Black hole cuts off (#180) ----

    /// A wiring whose Black hole cuts off `addresses`, and the box's `ports`.
    fn cutting(addresses: &[&str], ports: &[u32]) -> Wiring {
        let cut_off = crate::wiring::CutOff {
            ports: ports.to_vec(),
            addresses: addresses.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        };
        Wiring { cut_off, ..Wiring::default() }
    }

    #[test]
    fn what_the_black_hole_cuts_off_is_black_holed_in_no_group_and_its_box_ports_carry_nothing() {
        let (mut state, devices) = activated_with_home_and_visitors();
        pause_group(&mut state, GroupId::visitors(), true);
        // The laptop's older address, the visitor's, and one the core never heard of.
        let wiring = cutting(&["02:00:00:00:00:12", "02:00:00:00:00:31", "02:00:00:00:00:77"], &[3]);

        let reach = reachability(&state, &devices, &[], &wiring);

        assert_eq!(reach.groups, groups(&["02:00:00:00:00:11", "02:00:00:00:00:21"], &[], &[]));
        assert_eq!(reach.black_hole, strings(&["02:00:00:00:00:12", "02:00:00:00:00:31", "02:00:00:00:00:77"]));
        assert_eq!(reach.paused, Vec::<String>::new(), "a black-holed one is only black-holed");
        assert_eq!(reach.black_hole_ports, [3]);
        assert_eq!(devices::spec(&state, &devices[2]).group, GroupId::visitors(), "it keeps its own group");
    }

    #[test]
    fn once_nothing_cuts_them_off_they_are_back_in_their_groups() {
        let (state, devices) = activated_with_home_and_visitors();
        let before = reachability(&state, &devices, &[], &Wiring::default());

        let cut = reachability(&state, &devices, &[], &cutting(&["02:00:00:00:00:31"], &[3]));
        let back = reachability(&state, &devices, &[], &Wiring::default());

        assert_ne!(cut, before);
        assert_eq!(back, before);
    }

    #[test]
    fn before_activate_the_black_hole_cuts_nothing_off() {
        let state = driven_by("1");
        let devices = [seen("1", &["02:00:00:00:00:01"]), seen("2", &["02:00:00:00:00:02"])];

        let reach = reachability(&state, &devices, &[], &cutting(&["02:00:00:00:00:02"], &[3]));

        assert_eq!(reach, reachability(&state, &devices, &[], &Wiring::default()));
    }
}
