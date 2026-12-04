use crate::{
    observations::{Checks, Online, Ports, Readings, SeenDevice, SeenInfrastructure},
    plan::{self, Plan, Reported},
    resources::{
        Anomaly, AnomalySpec, AnomalyStatus, Check, Infrastructure, InfrastructureStatus, ItemSpec, Link, LinkSpec,
        LinkStatus, Port,
    },
    state::{GroupId, InfrastructureId, InfrastructureIntent, InfrastructureKind, InfrastructureSpec, State},
    wiring::{self, Facts, InferredSwitch, WiredPort, Wiring},
};

/// A switch or an access point a scan found, as clients see it: what the scan found, what people set
/// for it (see [`spec`]), how the appliance's latest check of it went (`checks`), whether it is
/// reachable: the HAL sees its hardware address on the network (`online`), as it sees a device's;
/// its ports as `wiring` has them, from its latest reading over SNMP (none until it is reported
/// and read), each with its role in the plan, and what the plan has it set to by hand (every step
/// but its ports by role while those aren't known, none in the Black hole). Nothing is adoptable
/// in this build.
pub fn infrastructure_item(
    state: &State,
    seen: &SeenInfrastructure,
    checks: &Checks,
    online: &Online,
    wiring: &Wiring,
) -> Infrastructure {
    let all = std::slice::from_ref(seen);
    item(state, seen, checks, online, wiring, &plan(state, all, wiring))
}

fn item(
    state: &State,
    seen: &SeenInfrastructure,
    checks: &Checks,
    online: &Online,
    wiring: &Wiring,
    plan: &Plan,
) -> Infrastructure {
    let planned = plan.items.get(&seen.id);
    let role = |port: u32| planned.and_then(|p| p.roles.get(&port)).copied();
    Infrastructure {
        id: seen.id.clone(),
        spec: spec(state, seen).into(),
        status: InfrastructureStatus {
            model: seen.model.clone(),
            hardware_address: Some(seen.hardware_address.clone()),
            ip_address: Some(seen.ip_address.clone()),
            online: online.contains(&seen.hardware_address),
            adoptable: false,
            check: Some(match checks.get(&seen.id) {
                None => Check::Unchecked,
                Some(true) => Check::Passed,
                Some(false) => Check::Failed,
            }),
            first_seen: Some(seen.first_seen),
            last_seen: Some(seen.last_seen),
            ports: wiring
                .items
                .get(&seen.id)
                .map(|ports| ports.iter().map(|p| Port { role: role(p.port), ..port(p) }).collect())
                .unwrap_or_default(),
            // One whose ports by role aren't known gets every other step, but none in the Black hole.
            hand_setup: match planned {
                Some(planned) => Some(planned.hand_setup.clone()),
                None => (spec(state, seen).group != GroupId::black_hole()).then(|| plan.unwired.clone()),
            },
        },
    }
}

/// A port as clients see it, with no role in the plan.
fn port(p: &WiredPort) -> Port {
    Port {
        port: p.port,
        wan: p.wan,
        wifi: p.wifi,
        speed_mbps: p.speed_mbps,
        both_can_mbps: p.both_can_mbps,
        link: p.link.clone(),
        device: p.device.clone(),
        role: None,
    }
}

/// Every item of infrastructure: every switch and access point, in the order a scan first found them;
/// then the appliance, with its ports as `wiring` has them (`hal` says whether a HAL is connected,
/// which it reaches its hardware through); then every inferred switch, in the order of the links to
/// them.
pub fn infrastructure(
    state: &State,
    seen: &[SeenInfrastructure],
    checks: &Checks,
    online: &Online,
    wiring: &Wiring,
    hal: bool,
) -> Vec<Infrastructure> {
    let plan = plan(state, seen, wiring);
    seen.iter()
        .map(|s| item(state, s, checks, online, wiring, &plan))
        .chain(std::iter::once(appliance(state, wiring, hal)))
        .chain(wiring.inferred.iter().map(|i| inferred(i, online, |id| name_of(state, seen, id))))
        .collect()
}

/// The plan for the wiring ([`plan::plan`]): for each switch and access point the owner trusted
/// (reported), but those in the Black hole, whether it has asked the appliance's RADIUS server; every
/// access group's group VLAN, in order; the appliance's LAN address, where its RADIUS server answers,
/// and the secret; and the anomalies the owner accepted.
pub fn plan(state: &State, infrastructure: &[SeenInfrastructure], wiring: &Wiring) -> Plan {
    let asked = super::doing_radius(state, infrastructure);
    let reported: Vec<Reported> = infrastructure
        .iter()
        .filter(|seen| {
            let spec = spec(state, seen);
            spec.trusted && spec.group != GroupId::black_hole()
        })
        .map(|seen| Reported { id: seen.id.clone(), kind: seen.kind, asked_radius: asked.contains_key(&seen.id) })
        .collect();
    let mut vlans: Vec<u16> = super::groups(state, None).into_iter().filter_map(|group| group.spec.vlan).collect();
    vlans.sort_unstable();
    vlans.dedup();
    let radius_server = state.lan.map(|lan| lan.address().to_string());
    plan::plan(plan::Facts {
        wiring,
        reported: &reported,
        vlans: &vlans,
        radius_server: radius_server.as_deref(),
        radius_secret: state.radius_secret.as_deref(),
        accepted: &state.accepted_anomalies,
    })
}

/// Every anomaly, as clients see it, accepted or not.
pub fn anomalies(plan: &Plan) -> Vec<Anomaly> {
    plan.anomalies
        .iter()
        .map(|anomaly| Anomaly {
            id: anomaly.key.id(),
            spec: AnomalySpec { accepted: anomaly.accepted },
            status: AnomalyStatus {
                kind: anomaly.key.kind,
                on: anomaly.key.on.clone(),
                why: anomaly.why.clone(),
                fix: anomaly.fix.clone(),
            },
        })
        .collect()
}

/// The appliance itself, as an item of infrastructure: the Router, on its LAN address, with its
/// ports.
pub fn appliance(state: &State, wiring: &Wiring, hal: bool) -> Infrastructure {
    let ports = wiring.ports.iter().map(port).collect();
    Infrastructure {
        id: wiring::appliance(),
        spec: ItemSpec { kind: InfrastructureKind::Appliance, name: "Router".into(), group: None, trusted: None },
        status: InfrastructureStatus {
            model: None,
            hardware_address: None,
            ip_address: state.lan.map(|lan| lan.address().to_string()),
            online: hal,
            adoptable: false,
            check: None,
            first_seen: None,
            last_seen: None,
            ports,
            hand_setup: None,
        },
    }
}

/// The name people know the switch or access point `id` a scan found by.
fn name_of(state: &State, seen: &[SeenInfrastructure], id: &InfrastructureId) -> Option<String> {
    seen.iter().find(|s| s.id == *id).map(|s| spec(state, s).name)
}

/// An inferred switch, as clients see it: named after the port it is behind, and the switch whose
/// port that is (by `name`) when it isn't the appliance's, and reachable while anyone heard behind it
/// is.
fn inferred(
    inferred: &InferredSwitch,
    online: &Online,
    name: impl Fn(&InfrastructureId) -> Option<String>,
) -> Infrastructure {
    let name = match (inferred.on.port, inferred.on.item == wiring::appliance()) {
        (Some(port), false) => match name(&inferred.on.item) {
            Some(switch) => format!("Inferred switch on port {port} of {switch}"),
            None => format!("Inferred switch on port {port}"),
        },
        (Some(port), true) => format!("Inferred switch on port {port}"),
        (None, _) => "Inferred switch".into(),
    };
    Infrastructure {
        id: inferred.id.clone(),
        spec: ItemSpec { kind: InfrastructureKind::InferredSwitch, name, group: None, trusted: None },
        status: InfrastructureStatus {
            model: None,
            hardware_address: None,
            ip_address: None,
            online: inferred.heard.iter().any(|a| online.contains(a)),
            adoptable: false,
            check: None,
            first_seen: None,
            last_seen: None,
            ports: Vec::new(),
            hand_setup: None,
        },
    }
}

/// The wiring: how the network is cabled, from what the HAL heard on the box's ports and what they
/// run at (`ports`; nothing while no HAL is connected), the devices, the switches and access points
/// the owner trusted (reported), but those in the Black hole, which are off the network, what each
/// of those told of its wiring over SNMP lately (`readings`), and which of them have asked the
/// appliance's RADIUS server, so put devices on their group's VLAN.
pub fn wiring(
    state: &State,
    devices: &[SeenDevice],
    infrastructure: &[SeenInfrastructure],
    ports: Option<&Ports>,
    readings: &Readings,
) -> Wiring {
    let Some(ports) = ports else { return Wiring::default() };
    let known: Vec<(InfrastructureId, String)> = infrastructure
        .iter()
        .filter(|seen| {
            let spec = spec(state, seen);
            spec.trusted && spec.group != GroupId::black_hole()
        })
        .map(|seen| (seen.id.clone(), seen.hardware_address.clone()))
        .collect();
    let heard = ports.hearing.as_ref().map(|h| h.addresses.as_slice()).unwrap_or_default();
    let asked_radius = super::doing_radius(state, infrastructure).into_keys().collect();
    wiring::wire(Facts {
        ports: &ports.all,
        wan: super::wan_port(state, Some(&ports.leases)),
        heard,
        speeds: &ports.speeds,
        devices,
        known: &known,
        readings,
        links: &state.links,
        asked_radius: &asked_radius,
    })
}

/// Every link, as clients see it.
pub fn links(wiring: &Wiring) -> Vec<Link> {
    wiring
        .links
        .iter()
        .map(|link| Link {
            id: link.id(),
            spec: LinkSpec { confirmed: link.confirmed },
            status: LinkStatus {
                ends: link.ends.to_vec(),
                source: link.source,
                speed_mbps: link.speed_mbps,
                both_can_mbps: link.both_can_mbps,
            },
        })
        .collect()
}

/// A switch's or an access point's spec: its kind, as the scan told it, and what someone set for it,
/// or else the default: the name it gave for itself (or one after its kind and the end of its
/// hardware address when it gave none), in Untrusted, not trusted.
pub fn spec(state: &State, seen: &SeenInfrastructure) -> InfrastructureSpec {
    let intent = state.infrastructure.get(&seen.id).cloned().unwrap_or_else(|| default_intent(seen));
    InfrastructureSpec::of(seen.kind, intent)
}

/// The access group the HAL is to treat a switch or an access point as in, as a device is placed
/// (see `devices::placed_in`): its own from Activate on, and the setup group until then, whatever
/// its own group says. The appliance still reads it over SNMP before Activate, since the replies to
/// the appliance's own traffic always pass.
pub(super) fn placed_in(state: &State, seen: &SeenInfrastructure) -> GroupId {
    if state.activated { spec(state, seen).group } else { GroupId::setup() }
}

fn default_intent(seen: &SeenInfrastructure) -> InfrastructureIntent {
    let name = seen.name.clone().unwrap_or_else(|| {
        let kind = match seen.kind {
            InfrastructureKind::AccessPoint => "Access point",
            _ => "Switch",
        };
        let address = &seen.hardware_address;
        format!("{kind} {}", address.get(address.len().saturating_sub(5)..).unwrap_or(address))
    });
    InfrastructureIntent { name, group: GroupId::untrusted(), trusted: false }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;
    use wrenway_hal::{HeardAddress, PortSpeed};

    use super::*;
    use crate::{recovery::Hearing, resources::LinkSource, state::DeviceId};

    fn seen(kind: InfrastructureKind, name: Option<&str>) -> SeenInfrastructure {
        SeenInfrastructure {
            id: InfrastructureId("1".into()),
            kind,
            hardware_address: "02:00:00:00:00:21".into(),
            ip_address: "192.0.2.21".into(),
            name: name.map(Into::into),
            model: Some("Example GS-8".into()),
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-02T00:00:00Z".parse().unwrap(),
            radius_asked: None,
        }
    }

    #[test]
    fn a_switch_nobody_touched_is_named_as_it_named_itself_in_untrusted_not_trusted_nor_adoptable() {
        let item = infrastructure_item(
            &State::default(),
            &seen(InfrastructureKind::Switch, Some("hall-switch")),
            &Checks::new(),
            &Online::new(),
            &Wiring::default(),
        );

        assert_eq!(item.id, InfrastructureId("1".into()));
        assert_eq!(
            item.spec,
            ItemSpec {
                kind: InfrastructureKind::Switch,
                name: "hall-switch".into(),
                group: Some(GroupId::untrusted()),
                trusted: Some(false),
            }
        );
        assert_eq!(item.status.model.as_deref(), Some("Example GS-8"));
        assert_eq!(item.status.ip_address.as_deref(), Some("192.0.2.21"));
        assert!(!item.status.adoptable);
        assert!(!item.status.online, "nothing sees it");
        assert_eq!(item.status.check, Some(Check::Unchecked));
    }

    #[test]
    fn one_that_gave_no_name_is_named_after_its_kind_and_the_end_of_its_hardware_address() {
        let name = |kind| spec(&State::default(), &seen(kind, None)).name;
        assert_eq!(name(InfrastructureKind::Switch), "Switch 00:21");
        assert_eq!(name(InfrastructureKind::AccessPoint), "Access point 00:21");
    }

    #[test]
    fn one_someone_set_something_for_has_that_with_the_kind_the_scan_tells() {
        let mut state = State::default();
        let intent = InfrastructureIntent { name: "Hall switch".into(), group: GroupId::black_hole(), trusted: true };
        state.infrastructure.insert(InfrastructureId("1".into()), intent.clone());

        let spec = spec(&state, &seen(InfrastructureKind::AccessPoint, Some("hall-switch")));

        assert_eq!(spec, InfrastructureSpec::of(InfrastructureKind::AccessPoint, intent));
    }

    #[test]
    fn one_not_trusted_yet_has_every_hand_setup_step_but_its_ports_by_role_and_one_in_the_black_hole_none() {
        let mut state = State { radius_secret: Some("an-example-secret".into()), ..State::default() };
        let switch = seen(InfrastructureKind::Switch, Some("hall-switch"));
        let item =
            |state: &State| infrastructure_item(state, &switch, &Checks::new(), &Online::new(), &Wiring::default());

        let steps = item(&state).status.hand_setup.expect("the steps to take before it is trusted");
        assert_eq!((steps.trunks, steps.mab, steps.untagged), (vec![], vec![], vec![]), "its ports aren't known");
        assert_eq!(steps.radius_secret.as_deref(), Some("an-example-secret"));
        assert_eq!((steps.radius_port, steps.disconnect_port), (1812, 3799));

        let intent = InfrastructureIntent { name: "hall-switch".into(), group: GroupId::black_hole(), trusted: false };
        state.infrastructure.insert(InfrastructureId("1".into()), intent);
        assert_eq!(item(&state).status.hand_setup, None);
    }

    #[test]
    fn its_status_says_how_the_latest_check_went() {
        let item = |check: Option<bool>| {
            let checks: Checks = check.map(|c| (InfrastructureId("1".into()), c)).into_iter().collect();
            infrastructure_item(
                &State::default(),
                &seen(InfrastructureKind::Switch, None),
                &checks,
                &Online::new(),
                &Wiring::default(),
            )
            .status
            .check
        };
        assert_eq!(
            (item(None), item(Some(true)), item(Some(false))),
            (Some(Check::Unchecked), Some(Check::Passed), Some(Check::Failed))
        );
    }

    #[test]
    fn it_is_reachable_while_the_hal_sees_its_hardware_address_on_the_network() {
        let reachable = |online: &[&str]| {
            let online: Online = online.iter().map(|a| a.to_string()).collect();
            infrastructure_item(
                &State::default(),
                &seen(InfrastructureKind::Switch, None),
                &Checks::new(),
                &online,
                &Wiring::default(),
            )
            .status
            .online
        };
        assert!(reachable(&["02:00:00:00:00:21"]));
        assert!(!reachable(&["02:00:00:00:00:01"]), "another address is someone else");
        assert!(!reachable(&[]));
    }

    fn ports(heard: &[(&str, u32)]) -> Ports {
        let addresses =
            heard.iter().map(|(a, port)| HeardAddress { hardware_address: a.to_string(), port: *port }).collect();
        Ports {
            all: vec![1, 2, 3],
            hearing: Some(Hearing { since: SignedDuration::ZERO, addresses }),
            speeds: [(
                2,
                PortSpeed { port: 2, speed_mbps: Some(1000), advertised_mbps: vec![1000], partner_mbps: vec![1000] },
            )]
            .into(),
            ..Ports::default()
        }
    }

    fn device(id: &str, address: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: vec![address.into()],
            ip_address: None,
            hostname: None,
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    fn trusted(state: &mut State) {
        let intent = InfrastructureIntent { name: "Hall switch".into(), group: GroupId::untrusted(), trusted: true };
        state.infrastructure.insert(InfrastructureId("1".into()), intent);
    }

    #[test]
    fn the_appliance_is_an_item_of_its_own_with_its_ports_and_what_is_on_each() {
        let mut state = State::default();
        trusted(&mut state);
        let devices = [device("1", "02:00:00:00:00:01")];
        let switch = seen(InfrastructureKind::Switch, Some("hall-switch"));
        let wiring = wiring(
            &state,
            &devices,
            std::slice::from_ref(&switch),
            Some(&ports(&[("02:00:00:00:00:01", 2), ("02:00:00:00:00:21", 3)])),
            &Readings::new(),
        );

        let items = infrastructure(&state, &[switch], &Checks::new(), &Online::new(), &wiring, true);

        let appliance = items.iter().find(|i| i.id.0 == "appliance").unwrap();
        assert_eq!(
            appliance.spec,
            ItemSpec { kind: InfrastructureKind::Appliance, name: "Router".into(), group: None, trusted: None }
        );
        assert!(appliance.status.online, "it reaches its hardware");
        assert_eq!(
            appliance.status.ports,
            vec![
                Port {
                    port: 1,
                    wan: false,
                    wifi: false,
                    speed_mbps: None,
                    both_can_mbps: None,
                    link: None,
                    device: None,
                    role: None
                },
                Port {
                    port: 2,
                    wan: false,
                    wifi: false,
                    speed_mbps: Some(1000),
                    both_can_mbps: Some(1000),
                    link: None,
                    device: Some(DeviceId("1".into())),
                    role: None,
                },
                Port {
                    port: 3,
                    wan: false,
                    wifi: false,
                    speed_mbps: None,
                    both_can_mbps: None,
                    link: Some(InfrastructureId("1".into())),
                    device: None,
                    role: None,
                },
            ]
        );
        assert_eq!(links(&wiring).iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["appliance:3"]);
    }

    #[test]
    fn with_no_hal_the_appliance_has_no_ports_and_isnt_reachable() {
        let items = infrastructure(&State::default(), &[], &Checks::new(), &Online::new(), &Wiring::default(), false);

        assert_eq!(items.len(), 1);
        assert!(items[0].status.ports.is_empty());
        assert!(!items[0].status.online);
    }

    #[test]
    fn an_inferred_switch_is_an_item_named_after_its_port_reachable_while_anyone_behind_it_is() {
        let state = State::default();
        let heard = ports(&[("02:00:00:00:00:01", 3), ("02:00:00:00:00:02", 3)]);
        let wiring = wiring(&state, &[device("1", "02:00:00:00:00:01")], &[], Some(&heard), &Readings::new());

        let online: Online = ["02:00:00:00:00:02".to_string()].into();
        let items = infrastructure(&state, &[], &Checks::new(), &online, &wiring, true);

        let inferred = items.iter().find(|i| i.spec.kind == InfrastructureKind::InferredSwitch).unwrap();
        assert_eq!(inferred.id, InfrastructureId("inferred-appliance-3".into()));
        assert_eq!(inferred.spec.name, "Inferred switch on port 3");
        assert_eq!((inferred.spec.group.clone(), inferred.spec.trusted), (None, None));
        assert!(inferred.status.online);
        let link = &links(&wiring)[0];
        assert_eq!(link.status.source, LinkSource::SeveralAddresses);
        assert!(!link.spec.confirmed, "nobody confirmed it");
    }

    #[test]
    fn a_switch_in_the_black_hole_is_no_switch_the_wiring_knows() {
        let mut state = State::default();
        let intent = InfrastructureIntent { name: "Hall switch".into(), group: GroupId::black_hole(), trusted: true };
        state.infrastructure.insert(InfrastructureId("1".into()), intent);
        let switch = seen(InfrastructureKind::Switch, Some("hall-switch"));

        let wiring = wiring(&state, &[], &[switch], Some(&ports(&[("02:00:00:00:00:21", 3)])), &Readings::new());

        assert!(wiring.links.is_empty());
    }
}
