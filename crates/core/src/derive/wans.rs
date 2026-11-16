use crate::{
    observations::PortLeases,
    resources::{Wan, WanId, WanLease, WanSpec, WanStatus},
    wan_pick,
};

/// The WANs as clients see them: one, on the port the WAN pick chose, with that port's lease and
/// whether the internet comes through it now.
///
/// `leases` is `None` while no HAL is connected: then nobody can tell what the ports see, and the
/// WAN says it is being checked rather than that there is no cable.
pub fn wans(leases: Option<&PortLeases>) -> Vec<Wan> {
    let port = leases.and_then(wan_pick::pick);
    let wan_lease = port.and_then(|p| leases?.get(&p));
    vec![Wan {
        id: WanId::first(),
        spec: WanSpec { port },
        status: WanStatus {
            checking: leases.is_none(),
            lease: wan_lease.map(|l| WanLease { address: l.address.clone(), gateway: l.gateway.clone() }),
            internet: wan_lease.is_some_and(|l| l.internet),
        },
    }]
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Time, UpstreamLease};

    use super::*;

    fn lease(port: u32, obtained: &str, reached: Option<&str>, internet: bool) -> (u32, UpstreamLease) {
        let lease = UpstreamLease {
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            obtained: Time(obtained.parse().unwrap()),
            internet,
            reached_internet: reached.map(|t| Time(t.parse().unwrap())),
        };
        (port, lease)
    }

    #[test]
    fn while_no_hal_is_connected_the_one_wan_is_being_checked() {
        assert_eq!(
            wans(None),
            vec![Wan {
                id: WanId("1".into()),
                spec: WanSpec { port: None },
                status: WanStatus { checking: true, lease: None, internet: false },
            }]
        );
    }

    #[test]
    fn with_no_lease_there_is_one_wan_on_no_port_with_no_lease_and_no_internet() {
        assert_eq!(
            wans(Some(&PortLeases::new()))[0],
            Wan {
                id: WanId("1".into()),
                spec: WanSpec { port: None },
                status: WanStatus { checking: false, lease: None, internet: false },
            }
        );
    }

    #[test]
    fn the_wan_shows_the_lease_and_the_internet_now_of_the_picked_port_only() {
        let leases = PortLeases::from([
            lease(1, "2030-01-01T10:00:00Z", None, false),
            lease(2, "2030-01-01T10:05:00Z", Some("2030-01-01T10:06:00Z"), false),
        ]);

        let wan = &wans(Some(&leases))[0];

        assert_eq!(wan.spec.port, Some(2));
        assert_eq!(
            wan.status,
            WanStatus {
                checking: false,
                lease: Some(WanLease { address: "198.51.100.102".into(), gateway: Some("198.51.100.1".into()) }),
                internet: false,
            }
        );
    }
}
