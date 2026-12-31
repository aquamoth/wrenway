use crate::{
    observations::SeenInfrastructure,
    resources::{Wifi, WifiStatus},
    state::{InfrastructureId, InfrastructureKind, State},
};

/// The household's Wi-Fi as clients see it, or `None` while the appliance has none to configure.
pub fn wifi(state: &State, infrastructure: &[SeenInfrastructure]) -> Option<Wifi> {
    let spec = state.wifi.clone()?;
    let suggested_country = state.time_zone.as_deref().and_then(crate::state::suggested_country).map(String::from);
    let access_points = access_points(state, infrastructure);
    Some(Wifi { spec, status: WifiStatus { access_points, built_in: None, suggested_country } })
}

/// The access points that serve the Wi-Fi, in the order they were first found: every trusted one
/// that isn't in the Black hole. Trust and the Black hole are set apart, so one may be both: then
/// it serves nobody.
pub fn access_points(state: &State, infrastructure: &[SeenInfrastructure]) -> Vec<InfrastructureId> {
    super::known_infrastructure(state, infrastructure)
        .iter()
        .filter(|seen| seen.kind == InfrastructureKind::AccessPoint)
        .filter(|seen| {
            let spec = super::infrastructure_spec(state, seen);
            spec.trusted && !spec.black_hole
        })
        .map(|seen| seen.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{InfrastructureIntent, WifiSpec};

    fn seen(id: &str, kind: InfrastructureKind) -> SeenInfrastructure {
        SeenInfrastructure {
            id: InfrastructureId(id.into()),
            kind,
            hardware_address: format!("02:00:00:00:00:2{id}"),
            ip_address: Some(format!("192.0.2.2{id}")),
            name: Some(format!("ap-{id}")),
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

    fn set(state: &mut State, id: &str, black_hole: bool, trusted: bool) {
        let intent = InfrastructureIntent {
            name: format!("ap-{id}"),
            black_hole,
            trusted,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId(id.into()), intent);
    }

    #[test]
    fn only_trusted_access_points_out_of_the_black_hole_serve_the_wifi() {
        use InfrastructureKind::*;
        let found = [seen("1", AccessPoint), seen("2", Switch), seen("3", AccessPoint), seen("4", AccessPoint)];
        let mut state = State::default();
        assert_eq!(access_points(&state, &found), [] as [InfrastructureId; 0], "nobody trusted any");

        set(&mut state, "1", false, true);
        set(&mut state, "2", false, true);
        set(&mut state, "3", true, true);
        set(&mut state, "4", false, false);

        assert_eq!(access_points(&state, &found), [InfrastructureId("1".into())]);
    }

    #[test]
    fn there_is_no_wifi_until_the_state_has_one_and_then_it_says_which_access_points_serve_it() {
        let found = [seen("1", InfrastructureKind::AccessPoint)];
        let mut state = State::default();
        set(&mut state, "1", false, true);
        assert_eq!(wifi(&state, &found), None);

        let spec = WifiSpec {
            name: "Copper Den".into(),
            password: "otter-maple-canyon-ember-4172".into(),
            country: None,
            on_screen: true,
            on_router: true,
        };
        state.wifi = Some(spec.clone());

        let status =
            WifiStatus { access_points: vec![InfrastructureId("1".into())], built_in: None, suggested_country: None };
        assert_eq!(wifi(&state, &found), Some(Wifi { spec, status }));
    }

    #[test]
    fn the_saved_time_zone_suggests_the_country_the_box_is_in() {
        let spec = WifiSpec {
            name: "Copper Den".into(),
            password: "otter-maple-canyon-ember-4172".into(),
            country: None,
            on_screen: true,
            on_router: true,
        };
        let mut state = State { wifi: Some(spec), ..State::default() };
        let suggested = |state: &State| wifi(state, &[]).unwrap().status.suggested_country;
        assert_eq!(suggested(&state), None, "no time zone saved");

        state.time_zone = Some("America/Santiago".into());
        assert_eq!(suggested(&state).as_deref(), Some("CL"));
        state.time_zone = Some("Etc/UTC".into());
        assert_eq!(suggested(&state), None, "a time zone of no country");
    }
}
