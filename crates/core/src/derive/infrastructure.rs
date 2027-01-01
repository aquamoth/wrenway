use std::collections::BTreeSet;

use crate::{
    adoption::{Catalog, ManagedOn, from_mac_auth},
    observations::{Checks, Online, Ports, Readings, SeenDevice, SeenInfrastructure},
    plan::{self, Plan, Reported},
    resources::{
        Anomaly, AnomalySpec, AnomalyStatus, Check, HandSetup, Infrastructure, InfrastructureStatus, ItemSpec, Link,
        LinkStatus, Port,
    },
    state::{GroupId, InfrastructureId, InfrastructureIntent, InfrastructureKind, InfrastructureSpec, State},
    wiring::{self, Facts, InferredSwitch, WiredPort, Wiring},
};

/// A switch or an access point found, as clients see it: what it answered, what people set
/// for it (see [`spec`]), how the appliance's latest check of it went (`checks`), whether it is
/// reachable: the HAL sees its hardware address on the network (`online`), as it sees a device's;
/// its ports as `wiring` has them, from its latest reading over SNMP (none until it is reported
/// and read), each with its role in the plan, and what the plan has it set to by hand (once
/// trusted: every step but its ports by role while those aren't known; none in the Black hole). Adoption is
/// added afterwards, from what the engine read ([`crate::adoption::annotate`]).
pub fn infrastructure_item(
    state: &State,
    seen: &SeenInfrastructure,
    checks: &Checks,
    online: &Online,
    wiring: &Wiring,
    catalog: &Catalog,
) -> Infrastructure {
    let all = std::slice::from_ref(seen);
    item(state, seen, checks, online, wiring, &plan(state, all, wiring, catalog, &BTreeSet::new(), None), catalog)
}

fn item(
    state: &State,
    seen: &SeenInfrastructure,
    checks: &Checks,
    online: &Online,
    wiring: &Wiring,
    plan: &Plan,
    catalog: &Catalog,
) -> Infrastructure {
    let planned = plan.items.get(&seen.id);
    let spec = spec(state, seen);
    let online = online.contains(&seen.hardware_address);
    let role = |port: u32| planned.and_then(|p| p.roles.get(&port)).copied();
    Infrastructure {
        id: seen.id.clone(),
        spec: spec.clone().into(),
        status: InfrastructureStatus {
            shown: online || spec.trusted || spec.black_hole,
            waits_for: None,
            needs_trust: online && needs_trust(state, seen),
            model: seen.model.clone(),
            hardware_address: Some(seen.hardware_address.clone()),
            ip_address: seen.ip_address.clone(),
            online,
            over_wifi: seen.over_wifi,
            adoptable: false,
            adoption: None,
            check: Some(match checks.get(&seen.id) {
                None => Check::Unchecked,
                Some(Ok(())) => Check::Passed,
                Some(Err(_)) => Check::Failed,
            }),
            check_failure: checks.get(&seen.id).and_then(|c| c.clone().err()),
            first_seen: Some(seen.first_seen),
            last_seen: Some(seen.last_seen),
            ports: wiring
                .items
                .get(&seen.id)
                .map(|ports| ports.iter().map(|p| Port { role: role(p.port), ..port(p) }).collect())
                .unwrap_or_default(),
            // A trusted one whose ports by role aren't known gets every other step; one nobody trusted
            // yet gets none, since its steps would move its management onto a VLAN its way up carries
            // only once it is trusted (#191), and one in the Black hole none either.
            hand_setup: match planned {
                Some(planned) => Some(planned.hand_setup.clone()),
                None => (spec.trusted && !spec.black_hole).then(|| HandSetup {
                    extender: wiring.over_wifi(&seen.id),
                    mac_authentication: from_mac_auth(catalog.mac_authentication(seen.model.as_deref())),
                    ..plan.unwired.clone()
                }),
            }
            .map(|setup| managed(setup, catalog.managed_on(seen.model.as_deref()))),
            dhcp_server: false,
        },
    }
}

/// `setup` as its model is managed: one managed on the LAN (#291) leaves its management there,
/// untagged, so its steps carry no management VLAN or subnet (#292).
fn managed(setup: HandSetup, on: ManagedOn) -> HandSetup {
    match on {
        ManagedOn::InfrastructureVlan => setup,
        ManagedOn::Lan => HandSetup { infrastructure_vlan: None, infrastructure_subnet: None, ..setup },
    }
}

/// A port as clients see it, with no role in the plan.
fn port(p: &WiredPort) -> Port {
    Port {
        port: p.port,
        wan: p.wan,
        wifi: p.wifi,
        connected: p.connected,
        speed_mbps: p.speed_mbps,
        both_can_mbps: p.both_can_mbps,
        link: p.link.clone(),
        device: p.device.clone(),
        role: None,
        poe: p.poe.map(Into::into),
        traffic: p.traffic.map(Into::into),
    }
}

/// Every item of infrastructure: every switch and access point, in the order they were first found;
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
    catalog: &Catalog,
) -> Vec<Infrastructure> {
    let seen = super::known_infrastructure(state, seen);
    let seen = seen.as_ref();
    // Its roles and steps, which no failure to set them changes.
    let plan = plan(state, seen, wiring, catalog, &BTreeSet::new(), None);
    seen.iter()
        .map(|s| {
            let mut found = item(state, s, checks, online, wiring, &plan, catalog);
            if found.spec.trusted == Some(false) {
                found.status.waits_for = waits_behind(state, seen, wiring, &s.id).map(|up| up.id.clone());
            }
            found
        })
        .chain(std::iter::once(appliance(state, wiring, hal)))
        .chain(wiring.inferred.iter().map(|i| inferred(i, online, |id| name_of(state, seen, id))))
        .collect()
}

/// Whether the appliance adopted this access point and sets its Wi-Fi to put each device on its group's
/// VLAN, as every unit of its model can (#434).
fn wifi_by_group(state: &State, seen: &SeenInfrastructure, catalog: &Catalog) -> bool {
    crate::adoption::adopted(state, &seen.id, &seen.hardware_address).is_some()
        && catalog
            .wifi_capabilities(seen.model.as_deref())
            .is_some_and(|(_, wifi)| wifi.group_vlans == crate::adoption::FeatureSupport::Supported)
}

/// The plan for the wiring ([`plan::plan`]): for each switch and access point the owner trusted
/// (reported), but those in the Black hole, whether it has asked the appliance's RADIUS server (or its
/// Wi-Fi is set by group without, [`wifi_by_group`]), and whether a device connected on it while it
/// never had; every access group's group VLAN and the
/// Infrastructure network's, in order; the Infrastructure network; the appliance's address there
/// (on the LAN until it is picked), where its RADIUS server answers, and the secret; and the anomalies
/// the owner accepted.
///
/// `failed`: the adopted switches the router failed to set to the plan though they answered (#259),
/// whose ports are anomalies again where they differ; every other adopted switch whose ports the
/// router sets itself has none while it does ([`plan::Facts::following`]). `wifi_refused`: what the
/// box's own radio refused, while it doesn't take the household's Wi-Fi (#273).
pub fn plan(
    state: &State,
    infrastructure: &[SeenInfrastructure],
    wiring: &Wiring,
    catalog: &Catalog,
    failed: &BTreeSet<InfrastructureId>,
    wifi_refused: Option<&str>,
) -> Plan {
    let infrastructure = super::known_infrastructure(state, infrastructure);
    let infrastructure = infrastructure.as_ref();
    let asked = super::doing_radius(state, infrastructure);
    let reported: Vec<Reported> = infrastructure
        .iter()
        .filter(|seen| {
            let spec = spec(state, seen);
            spec.trusted && !black_holed(state, seen)
        })
        .map(|seen| Reported {
            id: seen.id.clone(),
            kind: seen.kind,
            places_devices: asked.contains_key(&seen.id) || wifi_by_group(state, seen, catalog),
            connected_unasked: seen.connected_unasked.is_some(),
            mac_authentication: from_mac_auth(catalog.mac_authentication(seen.model.as_deref())),
        })
        .collect();
    let network = state.infrastructure_network;
    let groups = super::groups(state, None).into_iter().filter_map(|group| group.spec.vlan);
    let mut vlans: Vec<u16> = groups.chain(network.map(|i| i.vlan)).collect();
    vlans.sort_unstable();
    vlans.dedup();
    let server = network.map(|i| i.subnet).or(state.lan);
    let radius_server = server.map(|subnet| subnet.address().to_string());
    let black_holed: Vec<(InfrastructureId, InfrastructureKind)> = infrastructure
        .iter()
        .filter(|seen| black_holed(state, seen))
        .map(|seen| (seen.id.clone(), seen.kind))
        .collect();
    let following: Vec<InfrastructureId> = infrastructure
        .iter()
        .filter(|seen| reported.iter().any(|r| r.id == seen.id) && follows(state, seen, catalog))
        .filter(|seen| !failed.contains(&seen.id))
        .map(|seen| seen.id.clone())
        .collect();
    plan::plan(plan::Facts {
        following: &following,
        wifi_refused,
        wiring,
        reported: &reported,
        vlans: &vlans,
        infrastructure: network,
        radius_server: radius_server.as_deref(),
        radius_secret: state.radius_secret.as_deref(),
        snmp_community: state.snmp_community.as_deref(),
        accepted: &state.accepted_anomalies,
        black_holed: &black_holed,
    })
}

/// Whether `seen` is an adopted unit whose model's driver sets its ports to the plan (#259).
pub fn follows(state: &State, seen: &SeenInfrastructure, catalog: &Catalog) -> bool {
    crate::adoption::adopted(state, &seen.id, &seen.hardware_address).is_some()
        && crate::adoption::to_device_kind(seen.kind)
            .and_then(|kind| catalog.lookup_for_kind(kind, seen.model.as_deref()))
            .is_some_and(|(_, spec)| spec.ports == crate::adoption::PortsSupport::Follows)
}

/// Whether the router sets switch `seen`'s PoE per port (#237): it follows the plan, and its driver
/// sets PoE.
pub fn sets_poe(state: &State, seen: &SeenInfrastructure, catalog: &Catalog) -> bool {
    follows(state, seen, catalog) && catalog.sets_poe(seen.model.as_deref())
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
                keep: anomaly.key.kind.keep().map(Into::into),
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
        spec: ItemSpec {
            kind: InfrastructureKind::Appliance,
            name: "Router".into(),
            black_hole: None,
            trusted: None,
            poe_off: Vec::new(),
        },
        status: InfrastructureStatus {
            shown: true,
            waits_for: None,
            needs_trust: false,
            model: None,
            hardware_address: None,
            ip_address: state.lan.map(|lan| lan.address().to_string()),
            online: hal,
            over_wifi: false,
            adoptable: false,
            adoption: None,
            check: None,
            check_failure: None,
            first_seen: None,
            last_seen: None,
            ports,
            hand_setup: None,
            dhcp_server: false,
        },
    }
}

/// The name people know the found switch or access point `id` by.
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
        spec: ItemSpec {
            kind: InfrastructureKind::InferredSwitch,
            name,
            black_hole: None,
            trusted: None,
            poe_off: Vec::new(),
        },
        status: InfrastructureStatus {
            shown: true,
            waits_for: None,
            needs_trust: false,
            model: None,
            hardware_address: None,
            ip_address: None,
            online: inferred.heard.iter().any(|a| online.contains(a)),
            over_wifi: false,
            adoptable: false,
            adoption: None,
            check: None,
            check_failure: None,
            first_seen: None,
            last_seen: None,
            ports: Vec::new(),
            hand_setup: None,
            dhcp_server: false,
        },
    }
}

/// The wiring: how the network is cabled, from what the HAL heard on the box's ports and what they
/// run at (`ports`; nothing while no HAL is connected), the devices, the switches and access points
/// found: those the owner trusted (reported), those nobody trusted yet, which are placed and relied on
/// for nothing (#175), and those in the Black hole, placed as they were and cutting off what is behind
/// them (#180); what each told of its wiring over SNMP lately, and the link the wiring last had to each
/// in the Black hole (`readings`); and which reported ones have asked the appliance's RADIUS server, so
/// put devices on their group's VLAN; with the VLANs the box drops on its ports placed (#192).
pub fn wiring(
    state: &State,
    devices: &[SeenDevice],
    infrastructure: &[SeenInfrastructure],
    ports: Option<&Ports>,
    readings: &Readings,
    catalog: &Catalog,
) -> Wiring {
    wiring_by(wiring::wire, state, devices, infrastructure, ports, readings, catalog)
}

/// The wiring as clients see it ([`wiring::drawn`]): [`wiring`]'s, with each switch gone silent where it
/// was. Nothing the appliance sets goes by it.
pub fn drawn_wiring(
    state: &State,
    devices: &[SeenDevice],
    infrastructure: &[SeenInfrastructure],
    ports: Option<&Ports>,
    readings: &Readings,
    catalog: &Catalog,
) -> Wiring {
    wiring_by(wiring::drawn, state, devices, infrastructure, ports, readings, catalog)
}

fn wiring_by(
    wire: fn(Facts) -> Wiring,
    state: &State,
    devices: &[SeenDevice],
    infrastructure: &[SeenInfrastructure],
    ports: Option<&Ports>,
    readings: &Readings,
    catalog: &Catalog,
) -> Wiring {
    let (devices, infrastructure) =
        (super::known_devices(state, devices), super::known_infrastructure(state, infrastructure));
    let (devices, infrastructure) = (devices.as_ref(), infrastructure.as_ref());
    let Some(ports) = ports else { return Wiring::default() };
    // Those in the Black hole are placed apart: relied on for nothing, and cutting off what is behind
    // them (#180).
    let (holed, rest): (Vec<&SeenInfrastructure>, Vec<&SeenInfrastructure>) =
        infrastructure.iter().partition(|seen| black_holed(state, seen));
    let item = |seen: &&SeenInfrastructure| (seen.id.clone(), seen.hardware_address.clone());
    let (known, untrusted): (Vec<_>, Vec<_>) = rest.iter().partition(|seen| spec(state, seen).trusted);
    let mut known: Vec<(InfrastructureId, String)> = known.iter().map(&item).collect();
    let untrusted: Vec<(InfrastructureId, String)> = untrusted.iter().map(&item).collect();
    let black_holed: Vec<(InfrastructureId, String)> = holed.iter().map(item).collect();
    // Across a HAL's restart too, until it hears them again (#204).
    let heard = ports.heard();
    // Break ties in favour of a current LLDP neighbour. A downstream
    // switch can answer the factory probe before the first LLDP frame.
    let mut direct = std::collections::BTreeMap::new();
    for neighbour in &ports.lldp {
        let address = crate::lldp::identity(neighbour);
        if heard.iter().any(|h| h.port == Some(neighbour.port) && h.hardware_address == address) {
            direct.entry(address).and_modify(|n| *n = None).or_insert(Some(neighbour));
        }
    }
    known.sort_by_key(|(_, address)| !matches!(direct.get(address), Some(Some(_))));
    let asked = super::doing_radius(state, infrastructure);
    let asked_radius = infrastructure
        .iter()
        .filter(|seen| asked.contains_key(&seen.id))
        .map(|seen| (seen.id.clone(), from_mac_auth(catalog.mac_authentication(seen.model.as_deref()))))
        .collect();
    let facts = Facts {
        ports: &ports.all,
        wan: super::wan_port(state, Some(ports)),
        heard: &heard,
        box_address: ports.box_address.as_deref(),
        speeds: &ports.speeds,
        online: &ports.answers_on.keys().cloned().collect(),
        devices,
        known: &known,
        untrusted: &untrusted,
        black_holed: &black_holed,
        readings,
        asked_radius: &asked_radius,
    };
    let mut wiring = wire(facts);
    let access_point =
        |id: &InfrastructureId| infrastructure.iter().any(|i| i.id == *id && i.kind == InfrastructureKind::AccessPoint);
    wiring.on_the_only_access_point(&facts, access_point);
    if !untrusted.is_empty() {
        wiring.without_untrusted = Some(Box::new(wiring::wire(Facts { untrusted: &[], ..facts })));
    }
    // A direct neighbour may tell us this end even before we can read its
    // ports. Never supply port roles or override the switch's own table.
    for link in &mut wiring.links {
        let [near, far] = &mut link.ends;
        if near.item != wiring::appliance() || far.port.is_some() || wiring.items.contains_key(&far.item) {
            continue;
        }
        if let Some(seen) = infrastructure.iter().find(|i| i.id == far.item)
            && let Some(Some(neighbour)) = direct.get(&seen.hardware_address)
            && Some(neighbour.port) == near.port
        {
            far.port = crate::lldp::printed_port(neighbour, catalog.lldp_numeric_ports(seen.model.as_deref()));
        }
    }
    wiring.place_dropped(&ports.dropped, &known, &untrusted, &black_holed);
    // Heard on the LAN untagged, its management isn't on its VLAN (#199), unless its model is managed
    // on the LAN (#291).
    let on_the_lan = |id: &InfrastructureId| {
        let model = rest.iter().find(|seen| seen.id == *id).and_then(|seen| seen.model.as_deref());
        catalog.managed_on(model) == crate::adoption::ManagedOn::Lan
    };
    wiring.untagged = known
        .iter()
        .filter(|(id, hardware_address)| ports.answers_on.get(hardware_address) == Some(&None) && !on_the_lan(id))
        .map(|(id, _)| id.clone())
        .collect();
    wiring
}

/// The switch or access point nobody trusted yet that the found `id` waits behind (#175): the one
/// nearest the box on its way up, as `wiring`'s links lead there from the box, which the owner trusts
/// first, since trust goes outward one hop at a time; `None` when there is none, or the wiring doesn't
/// know its way up. An inferred switch on the way is passed over: nobody trusts one.
pub fn waits_behind<'a>(
    state: &State,
    infrastructure: &'a [SeenInfrastructure],
    wiring: &Wiring,
    id: &InfrastructureId,
) -> Option<&'a SeenInfrastructure> {
    let mut blocker = None;
    let mut passed = vec![id.clone()];
    let mut at = id.clone();
    while let Some(up) = wiring.links.iter().find(|l| l.ends[1].item == at).map(|l| l.ends[0].item.clone()) {
        if passed.contains(&up) {
            break;
        }
        if let Some(seen) = infrastructure.iter().find(|seen| seen.id == up)
            && !spec(state, seen).trusted
        {
            blocker = Some(seen);
        }
        passed.push(up.clone());
        at = up;
    }
    blocker
}

/// Has `items` show what is on each port, and the inferred switches, as `drawn` has them, where the plan
/// and the adoption went by the wiring without the switches gone silent ([`drawn_wiring`]).
pub fn redraw(
    items: &mut Vec<Infrastructure>,
    state: &State,
    seen: &[SeenInfrastructure],
    online: &Online,
    drawn: &Wiring,
) {
    for item in items.iter_mut() {
        let ports = match item.id == wiring::appliance() {
            true => Some(&drawn.ports),
            false => drawn.items.get(&item.id),
        };
        for port in &mut item.status.ports {
            if let Some(wired) = ports.and_then(|ports| ports.iter().find(|p| p.port == port.port)) {
                (port.link, port.device) = (wired.link.clone(), wired.device.clone());
            }
        }
    }
    items.retain(|item| item.spec.kind != InfrastructureKind::InferredSwitch);
    items.extend(drawn.inferred.iter().map(|i| inferred(i, online, |id| name_of(state, seen, id))));
}

/// Every link, as clients see it.
pub fn links(wiring: &Wiring) -> Vec<Link> {
    wiring
        .links
        .iter()
        .map(|link| Link {
            id: link.id(),
            status: LinkStatus {
                ends: link.ends.to_vec(),
                source: link.source,
                speed_mbps: link.speed_mbps,
                both_can_mbps: link.both_can_mbps,
                signal_dbm: link.signal_dbm,
            },
        })
        .collect()
}

/// A switch's or an access point's spec: its kind, as it answered over SNMP, and what someone set
/// for it, or else the default: the name it gave for itself (or one after its kind and the end of
/// its hardware address when it gave none), out of the Black hole, and trusted as below.
///
/// **From Activate on, a new one waits for the owner's trust** (#487, ADR 0026,
/// [`SeenInfrastructure::found_after_activate`]): anything can say it is a switch. One the router
/// adopted, or began to (#258), is trusted whenever it was found, as after a restore, which keeps the
/// adoption but not a trust from after the file was made: the owner chose to adopt it.
///
/// **One found during setup and reached by cable is trusted unless the owner untrusted it** (#203), so
/// first boot has no step for each. A stored `trusted: false` was
/// never a choice the owner made (an intent is stored when the owner renames an item or moves it to
/// the Black hole), so it counts for nothing there; the owner's Untrust is
/// `untrusted` (#208), which stays until the owner trusts it again. Whether one is reached by cable
/// isn't known as it is found: an extender's traffic reaches the box's port as a cabled one's does,
/// and only an access point's reading of its Wi-Fi clients tells it apart. So each counts as reached
/// by cable until the wiring has its way up pass over an access point's Wi-Fi
/// ([`SeenInfrastructure::over_wifi`]): such a one, an extender or one behind it, is trusted only once
/// the owner trusts it, as before.
pub fn spec(state: &State, seen: &SeenInfrastructure) -> InfrastructureSpec {
    let intent = state.infrastructure.get(&seen.id).cloned().unwrap_or_else(|| default_intent(seen));
    let address = seen.hardware_address.to_ascii_lowercase();
    let ours =
        !seen.found_after_activate || state.adopted.contains_key(&address) || state.retries.contains_key(&address);
    let trusted = intent.trusted || (ours && !seen.over_wifi && !intent.untrusted);
    InfrastructureSpec::of(seen.kind, InfrastructureIntent { trusted, ..intent })
}

/// Whether `seen` waits for the owner to decide whether to trust it (#487): nobody trusted it, nor
/// untrusted it, nor put it in the Black hole.
fn needs_trust(state: &State, seen: &SeenInfrastructure) -> bool {
    let spec = spec(state, seen);
    !spec.trusted && !spec.black_hole && !state.infrastructure.get(&seen.id).is_some_and(|intent| intent.untrusted)
}

/// Whether someone put switch or access point `seen` in the Black hole: it is read no more, the
/// router relies on nothing it told, and from Activate on it cuts off what is behind it (#180).
pub fn black_holed(state: &State, seen: &SeenInfrastructure) -> bool {
    spec(state, seen).black_hole
}

/// The group the HAL is to treat a switch or an access point as in, as a device is placed (see
/// `devices::placed_in`). It is in no access group (#179):
///
/// - one trusted is in the Infrastructure network ([`GroupId::infrastructure`]), before Activate as
///   after, so that its hand setup, which moves its management onto the Infrastructure VLAN, keeps
///   it reachable during first boot; one found then and reached by cable is trusted from the moment it
///   is found ([`spec`]), so it takes its address there at once and never changes it (#201, #203);
/// - one nobody trusted yet has Untrusted's rules for its own traffic from Activate on;
/// - one in the Black hole is black-holed from Activate on, trusted or not;
///
/// and until Activate every one but a trusted one is in the setup group, the Black hole's
/// included. The appliance reads each over SNMP all the same, since the replies to its own traffic
/// always pass.
pub(super) fn placed_in(state: &State, seen: &SeenInfrastructure) -> GroupId {
    let spec = spec(state, seen);
    match (state.activated, spec.black_hole, spec.trusted) {
        (true, true, _) => GroupId::black_hole(),
        (_, false, true) => GroupId::infrastructure(),
        (true, false, false) => GroupId::untrusted(),
        (false, _, _) => GroupId::setup(),
    }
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
    InfrastructureIntent {
        name,
        black_hole: false,
        trusted: false,
        untrusted: false,
        poe_off: Default::default(),
        unadopted: false,
    }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;
    use wrenway_hal::{HeardAddress, PortSpeed};

    use super::*;
    use crate::{
        readings::{ItemReading, Learned, Neighbour, ReadPort, Station},
        recovery::Hearing,
        resources::{ItemPort, LinkSource},
        state::DeviceId,
    };

    fn seen(kind: InfrastructureKind, name: Option<&str>) -> SeenInfrastructure {
        SeenInfrastructure {
            id: InfrastructureId("1".into()),
            kind,
            hardware_address: "02:00:00:00:00:21".into(),
            ip_address: Some("192.0.2.21".into()),
            name: name.map(Into::into),
            model: Some("Example GS-8".into()),
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            last_seen: "2030-01-02T00:00:00Z".parse().unwrap(),
            radius_asked: None,
            connected_unasked: None,
            over_wifi: false,
            found_after_activate: false,
            generation: 0,
        }
    }

    #[test]
    fn a_switch_nobody_touched_is_named_as_it_named_itself_out_of_the_black_hole_trusted_by_cable_not_adoptable() {
        let item = infrastructure_item(
            &State::default(),
            &seen(InfrastructureKind::Switch, Some("hall-switch")),
            &Checks::new(),
            &Online::new(),
            &Wiring::default(),
            &Catalog::empty(),
        );

        assert_eq!(item.id, InfrastructureId("1".into()));
        assert_eq!(
            item.spec,
            ItemSpec {
                kind: InfrastructureKind::Switch,
                name: "hall-switch".into(),
                black_hole: Some(false),
                trusted: Some(true),
                poe_off: Vec::new(),
            }
        );
        assert!(!item.status.over_wifi, "nothing tells it is reached over Wi-Fi");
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
    fn one_someone_set_something_for_has_that_with_the_kind_it_tells() {
        let mut state = State::default();
        let intent = InfrastructureIntent {
            name: "Hall switch".into(),
            black_hole: true,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), intent.clone());

        let spec = spec(&state, &seen(InfrastructureKind::AccessPoint, Some("hall-switch")));

        assert_eq!(spec, InfrastructureSpec::of(InfrastructureKind::AccessPoint, intent));
    }

    #[test]
    fn one_not_trusted_yet_has_no_hand_setup_steps_one_trusted_every_one_but_its_ports_by_role_and_one_in_the_black_hole_none()
     {
        let mut state = State { radius_secret: Some("an-example-secret".into()), ..State::default() };
        // Reached over Wi-Fi, so it waits for the owner's trust (#203).
        let switch = SeenInfrastructure { over_wifi: true, ..seen(InfrastructureKind::Switch, Some("hall-switch")) };
        let item = |state: &State| {
            infrastructure_item(state, &switch, &Checks::new(), &Online::new(), &Wiring::default(), &Catalog::empty())
        };
        assert_eq!(
            item(&state).status.hand_setup,
            None,
            "its way up carries the Infrastructure VLAN only once trusted"
        );

        let intent = InfrastructureIntent {
            name: "hall-switch".into(),
            black_hole: false,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), intent);
        let steps = item(&state).status.hand_setup.expect("the steps to take once it is trusted");
        assert_eq!((steps.trunks, steps.mab, steps.untagged), (vec![], vec![], vec![]), "its ports aren't known");
        assert_eq!(steps.radius_secret.as_deref(), Some("an-example-secret"));
        assert_eq!((steps.radius_port, steps.disconnect_port), (1812, 3799));

        let intent = InfrastructureIntent {
            name: "hall-switch".into(),
            black_hole: true,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), intent);
        assert_eq!(item(&state).status.hand_setup, None);
    }

    #[test]
    fn a_model_known_to_lack_mac_authentication_says_so_in_its_steps_once_it_is_trusted() {
        use crate::{
            adoption::{DeviceKind, DriverManifest, MacAuthSupport, ModelPattern, ModelSpec},
            resources::MacAuthentication,
        };
        let mut no_mab = ModelSpec::untested_sibling(ModelPattern::prefix("ExampleNoMab"), DeviceKind::Switch);
        no_mab.mac_authentication = MacAuthSupport::Unsupported;
        let catalog = Catalog::from_manifests(vec![DriverManifest::new("example", vec![no_mab])]);
        // Reached over Wi-Fi, so each waits for the owner's trust (#203).
        let other = SeenInfrastructure { over_wifi: true, ..seen(InfrastructureKind::Switch, None) };
        let known_no_mab = SeenInfrastructure { model: Some("ExampleNoMab-10".into()), ..other.clone() };
        let hand_setup = |state: &State, seen: &SeenInfrastructure| {
            infrastructure_item(state, seen, &Checks::new(), &Online::new(), &Wiring::default(), &catalog)
                .status
                .hand_setup
        };
        let steps = |state: &State, seen: &SeenInfrastructure| hand_setup(state, seen).unwrap().mac_authentication;
        let mut trusted = State::default();
        let intent = InfrastructureIntent {
            name: "hall-switch".into(),
            black_hole: false,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        trusted.infrastructure.insert(InfrastructureId("1".into()), intent);

        assert_eq!(hand_setup(&State::default(), &known_no_mab), None, "no steps before it is trusted (#191)");
        assert_eq!(steps(&trusted, &known_no_mab), MacAuthentication::Unsupported, "its ports aren't read yet");
        assert_eq!(steps(&trusted, &other), MacAuthentication::Unknown);
        let reported =
            plan(&trusted, std::slice::from_ref(&known_no_mab), &Wiring::default(), &catalog, &BTreeSet::new(), None)
                .anomalies;
        assert_eq!(reported, vec![], "nothing to show before a device connects on it");
    }

    #[test]
    fn one_reached_by_cable_is_trusted_with_its_steps_at_once_whatever_is_stored_but_the_black_hole_wins() {
        let mut state = State { radius_secret: Some("an-example-secret".into()), ..State::default() };
        let switch = seen(InfrastructureKind::Switch, Some("hall-switch"));
        let item = |state: &State| {
            infrastructure_item(state, &switch, &Checks::new(), &Online::new(), &Wiring::default(), &Catalog::empty())
        };
        assert_eq!(item(&state).spec.trusted, Some(true), "trusted from the moment it is found");
        assert!(item(&state).status.hand_setup.is_some(), "its steps at once");
        assert_eq!(
            placed_in(&state, &switch),
            GroupId::infrastructure(),
            "in the Infrastructure network before Activate"
        );

        // Renamed before #203, it has `trusted: false` stored, which the owner never chose.
        let renamed = InfrastructureIntent {
            name: "Hall switch".into(),
            black_hole: false,
            trusted: false,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), renamed);
        assert_eq!(item(&state).spec.trusted, Some(true), "a stored false counts for nothing by cable");
        assert_eq!(item(&state).spec.name, "Hall switch");

        let holed = InfrastructureIntent {
            name: "Hall switch".into(),
            black_hole: true,
            trusted: false,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), holed);
        assert_eq!(item(&state).status.hand_setup, None, "the Black hole wins");
        state.activated = true;
        assert_eq!(placed_in(&state, &switch), GroupId::black_hole());
    }

    #[test]
    fn one_reached_by_cable_the_owner_untrusted_stays_untrusted_until_trusted_again() {
        let mut state = State { activated: true, ..State::default() };
        let switch = seen(InfrastructureKind::Switch, Some("hall-switch"));
        let untrusted = InfrastructureIntent {
            name: "hall-switch".into(),
            black_hole: false,
            trusted: false,
            untrusted: true,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), untrusted);
        assert!(!spec(&state, &switch).trusted, "the owner's Untrust wins over the cable (#208)");
        assert_eq!(placed_in(&state, &switch), GroupId::untrusted());

        let trusted = InfrastructureIntent {
            name: "hall-switch".into(),
            black_hole: false,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), trusted);
        assert!(spec(&state, &switch).trusted);
        assert_eq!(placed_in(&state, &switch), GroupId::infrastructure());
    }

    #[test]
    fn one_reached_over_wifi_waits_for_the_owners_trust() {
        let mut state = State::default();
        let extender =
            SeenInfrastructure { over_wifi: true, ..seen(InfrastructureKind::AccessPoint, Some("landing-ap")) };
        assert!(!spec(&state, &extender).trusted, "nobody trusted it");
        assert_eq!(placed_in(&state, &extender), GroupId::setup(), "in the setup group before Activate");

        let trusted = InfrastructureIntent {
            name: "landing-ap".into(),
            black_hole: false,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), trusted);
        assert!(spec(&state, &extender).trusted, "once the owner trusts it");
        assert_eq!(placed_in(&state, &extender), GroupId::infrastructure());
    }

    #[test]
    fn its_status_says_how_the_latest_check_went() {
        let failed = crate::resources::CheckFailure::new(
            crate::resources::CheckReason::Public,
            "It still answers the SNMP community public. Turn public off.".into(),
        );
        let item = |check: Option<Result<(), crate::resources::CheckFailure>>| {
            let checks: Checks = check.map(|c| (InfrastructureId("1".into()), c)).into_iter().collect();
            infrastructure_item(
                &State::default(),
                &seen(InfrastructureKind::Switch, None),
                &checks,
                &Online::new(),
                &Wiring::default(),
                &Catalog::empty(),
            )
            .status
        };
        let (unchecked, passed, failing) = (item(None), item(Some(Ok(()))), item(Some(Err(failed.clone()))));
        assert_eq!(
            (unchecked.check, passed.check, failing.check),
            (Some(Check::Unchecked), Some(Check::Passed), Some(Check::Failed))
        );
        assert_eq!((unchecked.check_failure, passed.check_failure), (None, None));
        assert_eq!(failing.check_failure, Some(failed), "why it failed");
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
                &Catalog::empty(),
            )
            .status
            .online
        };
        assert!(reachable(&["02:00:00:00:00:21"]));
        assert!(!reachable(&["02:00:00:00:00:01"]), "another address is someone else");
        assert!(!reachable(&[]));
    }

    fn ports(heard: &[(&str, u32)]) -> Ports {
        let addresses = heard.iter().map(|(a, port)| HeardAddress::on_port(*a, *port)).collect();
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
            first_leased: None,
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    fn trusted(state: &mut State) {
        let intent = InfrastructureIntent {
            name: "Hall switch".into(),
            black_hole: false,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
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
            &Catalog::empty(),
        );

        let items = infrastructure(&state, &[switch], &Checks::new(), &Online::new(), &wiring, true, &Catalog::empty());

        let appliance = items.iter().find(|i| i.id.0 == "appliance").unwrap();
        assert_eq!(
            appliance.spec,
            ItemSpec {
                kind: InfrastructureKind::Appliance,
                name: "Router".into(),
                black_hole: None,
                trusted: None,
                poe_off: Vec::new()
            }
        );
        assert!(appliance.status.online, "it reaches its hardware");
        assert_eq!(
            appliance.status.ports,
            vec![
                Port {
                    port: 1,
                    wan: false,
                    wifi: false,
                    connected: None,
                    speed_mbps: None,
                    both_can_mbps: None,
                    link: None,
                    device: None,
                    role: None,
                    poe: None,
                    traffic: None,
                },
                Port {
                    port: 2,
                    wan: false,
                    wifi: false,
                    connected: Some(true),
                    speed_mbps: Some(1000),
                    both_can_mbps: Some(1000),
                    link: None,
                    device: Some(DeviceId("1".into())),
                    role: None,
                    poe: None,
                    traffic: None,
                },
                Port {
                    port: 3,
                    wan: false,
                    wifi: false,
                    connected: None,
                    speed_mbps: None,
                    both_can_mbps: None,
                    link: Some(InfrastructureId("1".into())),
                    device: None,
                    role: None,
                    poe: None,
                    traffic: None,
                },
            ]
        );
        assert_eq!(links(&wiring).iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["appliance:3"]);
    }

    #[test]
    fn with_no_hal_the_appliance_has_no_ports_and_isnt_reachable() {
        let items = infrastructure(
            &State::default(),
            &[],
            &Checks::new(),
            &Online::new(),
            &Wiring::default(),
            false,
            &Catalog::empty(),
        );

        assert_eq!(items.len(), 1);
        assert!(items[0].status.ports.is_empty());
        assert!(!items[0].status.online);
    }

    #[test]
    fn an_inferred_switch_is_an_item_named_after_its_port_reachable_while_anyone_behind_it_is() {
        let state = State::default();
        let heard = ports(&[("02:00:00:00:00:01", 3), ("02:00:00:00:00:02", 3)]);
        let wiring =
            wiring(&state, &[device("1", "02:00:00:00:00:01")], &[], Some(&heard), &Readings::new(), &Catalog::empty());

        let online: Online = ["02:00:00:00:00:02".to_string()].into();
        let items = infrastructure(&state, &[], &Checks::new(), &online, &wiring, true, &Catalog::empty());

        let inferred = items.iter().find(|i| i.spec.kind == InfrastructureKind::InferredSwitch).unwrap();
        assert_eq!(inferred.id, InfrastructureId("inferred-appliance-3".into()));
        assert_eq!(inferred.spec.name, "Inferred switch on port 3");
        assert_eq!((inferred.spec.black_hole, inferred.spec.trusted), (None, None));
        assert!(inferred.status.online);
        let link = &links(&wiring)[0];
        assert_eq!(link.status.source, LinkSource::SeveralAddresses);
    }

    #[test]
    fn a_switch_in_the_black_hole_stays_where_it_is_heard_and_cuts_off_its_box_port() {
        let mut state = State::default();
        let intent = InfrastructureIntent {
            name: "Hall switch".into(),
            black_hole: true,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), intent);
        let switch = seen(InfrastructureKind::Switch, Some("hall-switch"));

        let wiring = wiring(
            &state,
            &[],
            &[switch],
            Some(&ports(&[("02:00:00:00:00:21", 3)])),
            &Readings::new(),
            &Catalog::empty(),
        );

        assert_eq!(links(&wiring)[0].status.ends[1].item, InfrastructureId("1".into()));
        assert_eq!(wiring.cut_off.ports, [3]);
        assert_eq!(wiring.trunks, Vec::<u32>::new(), "relied on for nothing");
    }

    /// The household of #160: the hall switch on the box's port 4 by its port 8, the hall access
    /// point on its port 1 by its own port 1, the TV on its port 2, and the phone on the access
    /// point's Wi-Fi. The access point was found first. Each reads as the simulator's answer.
    fn hall(state: &State) -> Wiring {
        let item = |id: &str, kind, address: &str| SeenInfrastructure {
            id: InfrastructureId(id.into()),
            hardware_address: address.into(),
            ..seen(kind, None)
        };
        let seen = [
            item("1", InfrastructureKind::AccessPoint, "02:00:00:00:00:22"),
            item("2", InfrastructureKind::Switch, "02:00:00:00:00:21"),
        ];
        let heard = ["02:00:00:00:00:21", "02:00:00:00:00:22", "02:00:00:00:00:03", "02:00:00:00:00:05"];
        let ports = Ports {
            all: vec![1, 2, 3, 4],
            hearing: Some(Hearing {
                since: SignedDuration::ZERO,
                addresses: heard.iter().map(|a| HeardAddress::on_port(*a, 4)).collect(),
            }),
            ..Ports::default()
        };
        let port = |port, speed_mbps, wifi| ReadPort { port, speed_mbps, both_can_mbps: None, wifi };
        let learned = |entries: &[(&str, u32)]| {
            entries.iter().map(|(a, port)| Learned { hardware_address: a.to_string(), port: *port }).collect()
        };
        let neighbour = |port, chassis: &str, far_port, name: &str| Neighbour {
            port,
            chassis: Some(chassis.into()),
            far_port: Some(far_port),
            name: Some(name.into()),
        };
        let switch = ItemReading {
            ports: (1..=8).map(|p| port(p, [1, 2, 8].contains(&p).then_some(1000), false)).collect(),
            neighbours: vec![neighbour(1, "02:00:00:00:00:22", 1, "hall-ap")],
            learned: learned(&[
                ("02:00:00:00:00:03", 2),
                ("02:00:00:00:00:05", 1),
                ("02:00:00:00:00:22", 1),
                ("02:00:00:00:ff:fe", 8),
            ]),
            ..ItemReading::default()
        };
        let access_point = ItemReading {
            ports: vec![port(1, Some(1000), false), port(2, None, true)],
            neighbours: vec![neighbour(1, "02:00:00:00:00:21", 1, "hall-switch")],
            learned: learned(&[
                ("02:00:00:00:00:03", 1),
                ("02:00:00:00:00:05", 2),
                ("02:00:00:00:00:21", 1),
                ("02:00:00:00:ff:fe", 1),
            ]),
            stations: vec![Station { hardware_address: "02:00:00:00:00:05".into(), signal_dbm: -48 }],
            ..ItemReading::default()
        };
        let readings: Readings = [(InfrastructureId("1".into()), access_point), (InfrastructureId("2".into()), switch)]
            .into_iter()
            .collect();
        let devices = [device("3", "02:00:00:00:00:03"), device("5", "02:00:00:00:00:05")];
        wiring(state, &devices, &seen, Some(&ports), &readings, &Catalog::empty())
    }

    /// The state as the owner's store had it (#160): both trusted, and a link set by hand from the
    /// box's port 4 to the access point's port 1, from when the access point was trusted alone and
    /// that was the link the router worked out. Such a link wins over no reading any more.
    fn set_by_hand_before_the_switch_was_trusted() -> State {
        serde_json::from_value(serde_json::json!({
            "infrastructure": {
                "1": { "name": "hall-ap", "group": "untrusted", "trusted": true },
                "2": { "name": "hall-switch", "group": "untrusted", "trusted": true },
            },
            "links": { "by_hand": [[{ "item": "appliance", "port": 4 }, { "item": "1", "port": 1 }]] },
        }))
        .unwrap()
    }

    /// The link that reaches `item`, by its two ends.
    fn link_to(wiring: &Wiring, item: &str) -> Option<[ItemPort; 2]> {
        let link = links(wiring).into_iter().find(|l| l.status.ends[1].item.0 == item)?;
        Some([link.status.ends[0].clone(), link.status.ends[1].clone()])
    }

    fn at(item: &str, port: u32) -> ItemPort {
        ItemPort { item: InfrastructureId(item.into()), port: Some(port) }
    }

    #[test]
    fn an_access_point_on_a_switch_port_hangs_off_that_port_not_the_box_port_the_switch_is_on() {
        let wiring = hall(&set_by_hand_before_the_switch_was_trusted());

        assert_eq!(link_to(&wiring, "1"), Some([at("2", 1), at("1", 1)]));
        assert_eq!(wiring.ports[3].link, Some(InfrastructureId("2".into())), "the box's port 4 has one cable");
    }

    #[test]
    fn a_switch_whose_forwarding_table_has_the_box_on_its_uplink_is_linked_to_the_box_there() {
        let wiring = hall(&set_by_hand_before_the_switch_was_trusted());

        assert_eq!(link_to(&wiring, "2"), Some([at("appliance", 4), at("2", 8)]));
        let uplink = wiring.items[&InfrastructureId("2".into())].iter().find(|p| p.port == 8).unwrap();
        assert_eq!(uplink.link, Some(wiring::appliance()));
    }

    #[test]
    fn hidden_while_offline_unless_trusted_or_in_the_black_hole() {
        for kind in [InfrastructureKind::Switch, InfrastructureKind::AccessPoint] {
            let item = SeenInfrastructure { over_wifi: true, ..seen(kind, None) };
            let shown = |state: &State, online: &Online| {
                infrastructure_item(state, &item, &Checks::new(), online, &Wiring::default(), &Catalog::empty())
                    .status
                    .shown
            };
            let mut state = State::default();
            assert!(!shown(&state, &Online::new()));
            assert!(shown(&state, &Online::from([item.hardware_address.clone()])));
            for (trusted, black_hole) in [(true, false), (false, true)] {
                state
                    .infrastructure
                    .insert(item.id.clone(), InfrastructureIntent { trusted, black_hole, ..default_intent(&item) });
                assert!(shown(&state, &Online::new()));
            }
        }
        assert!(appliance(&State::default(), &Wiring::default(), false).status.shown);
    }
}
