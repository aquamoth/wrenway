use crate::{
    observations::SeenInfrastructure,
    resources::{Infrastructure, InfrastructureStatus},
    state::{InfrastructureKind, InfrastructureSpec},
};

/// A switch or an access point as clients see it: what the scan found. Nobody sets anything for one
/// yet, so its spec is the one the scan gave it: its kind, and the name it gave for itself, or
/// after its kind and the end of its hardware address when it gave none. Nothing is adoptable in
/// this build.
pub fn infrastructure_item(seen: &SeenInfrastructure) -> Infrastructure {
    let name = seen.name.clone().unwrap_or_else(|| {
        let kind = match seen.kind {
            InfrastructureKind::Switch => "Switch",
            InfrastructureKind::AccessPoint => "Access point",
        };
        let address = &seen.hardware_address;
        format!("{kind} {}", address.get(address.len().saturating_sub(5)..).unwrap_or(address))
    });
    Infrastructure {
        id: seen.id.clone(),
        spec: InfrastructureSpec { kind: seen.kind, name },
        status: InfrastructureStatus {
            model: seen.model.clone(),
            hardware_address: seen.hardware_address.clone(),
            ip_address: seen.ip_address.clone(),
            adoptable: false,
            first_seen: seen.first_seen,
            last_seen: seen.last_seen,
        },
    }
}

/// Every switch and access point, in the order a scan first found them.
pub fn infrastructure(seen: &[SeenInfrastructure]) -> Vec<Infrastructure> {
    seen.iter().map(infrastructure_item).collect()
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
    fn a_switch_is_named_as_it_named_itself_and_is_not_adoptable() {
        let item = infrastructure_item(&seen(InfrastructureKind::Switch, Some("hall-switch")));

        assert_eq!(item.id, InfrastructureId("1".into()));
        assert_eq!(item.spec, InfrastructureSpec { kind: InfrastructureKind::Switch, name: "hall-switch".into() });
        assert_eq!(item.status.model.as_deref(), Some("Example GS-8"));
        assert_eq!(item.status.ip_address, "192.0.2.21");
        assert!(!item.status.adoptable);
    }

    #[test]
    fn one_that_gave_no_name_is_named_after_its_kind_and_the_end_of_its_hardware_address() {
        assert_eq!(infrastructure_item(&seen(InfrastructureKind::Switch, None)).spec.name, "Switch 00:21");
        assert_eq!(infrastructure_item(&seen(InfrastructureKind::AccessPoint, None)).spec.name, "Access point 00:21");
    }
}
