use crate::{
    observations::{Checks, Online, SeenInfrastructure},
    resources::{Check, Infrastructure, InfrastructureStatus},
    state::{GroupId, InfrastructureIntent, InfrastructureKind, InfrastructureSpec, State},
};

/// A switch or an access point as clients see it: what the scan found, what people set for it (see
/// [`spec`]), how the appliance's latest check of it went (`checks`), and whether it is reachable:
/// the HAL sees its hardware address on the network (`online`), as it sees a device's. Nothing is
/// adoptable in this build.
pub fn infrastructure_item(
    state: &State,
    seen: &SeenInfrastructure,
    checks: &Checks,
    online: &Online,
) -> Infrastructure {
    Infrastructure {
        id: seen.id.clone(),
        spec: spec(state, seen),
        status: InfrastructureStatus {
            model: seen.model.clone(),
            hardware_address: seen.hardware_address.clone(),
            ip_address: seen.ip_address.clone(),
            online: online.contains(&seen.hardware_address),
            adoptable: false,
            check: match checks.get(&seen.id) {
                None => Check::Unchecked,
                Some(true) => Check::Passed,
                Some(false) => Check::Failed,
            },
            first_seen: seen.first_seen,
            last_seen: seen.last_seen,
        },
    }
}

/// Every switch and access point, in the order a scan first found them.
pub fn infrastructure(
    state: &State,
    seen: &[SeenInfrastructure],
    checks: &Checks,
    online: &Online,
) -> Vec<Infrastructure> {
    seen.iter().map(|s| infrastructure_item(state, s, checks, online)).collect()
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
            InfrastructureKind::Switch => "Switch",
            InfrastructureKind::AccessPoint => "Access point",
        };
        let address = &seen.hardware_address;
        format!("{kind} {}", address.get(address.len().saturating_sub(5)..).unwrap_or(address))
    });
    InfrastructureIntent { name, group: GroupId::untrusted(), trusted: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::InfrastructureId;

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
        }
    }

    #[test]
    fn a_switch_nobody_touched_is_named_as_it_named_itself_in_untrusted_not_trusted_nor_adoptable() {
        let item = infrastructure_item(
            &State::default(),
            &seen(InfrastructureKind::Switch, Some("hall-switch")),
            &Checks::new(),
            &Online::new(),
        );

        assert_eq!(item.id, InfrastructureId("1".into()));
        assert_eq!(
            item.spec,
            InfrastructureSpec {
                kind: InfrastructureKind::Switch,
                name: "hall-switch".into(),
                group: GroupId::untrusted(),
                trusted: false,
            }
        );
        assert_eq!(item.status.model.as_deref(), Some("Example GS-8"));
        assert_eq!(item.status.ip_address, "192.0.2.21");
        assert!(!item.status.adoptable);
        assert!(!item.status.online, "nothing sees it");
        assert_eq!(item.status.check, Check::Unchecked);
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
    fn its_status_says_how_the_latest_check_went() {
        let item = |check: Option<bool>| {
            let checks: Checks = check.map(|c| (InfrastructureId("1".into()), c)).into_iter().collect();
            infrastructure_item(&State::default(), &seen(InfrastructureKind::Switch, None), &checks, &Online::new())
                .status
                .check
        };
        assert_eq!((item(None), item(Some(true)), item(Some(false))), (Check::Unchecked, Check::Passed, Check::Failed));
    }

    #[test]
    fn it_is_reachable_while_the_hal_sees_its_hardware_address_on_the_network() {
        let reachable = |online: &[&str]| {
            let online: Online = online.iter().map(|a| a.to_string()).collect();
            infrastructure_item(&State::default(), &seen(InfrastructureKind::Switch, None), &Checks::new(), &online)
                .status
                .online
        };
        assert!(reachable(&["02:00:00:00:00:21"]));
        assert!(!reachable(&["02:00:00:00:00:01"]), "another address is someone else");
        assert!(!reachable(&[]));
    }
}
