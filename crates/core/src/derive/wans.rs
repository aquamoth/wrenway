use crate::{
    observations::SeenUpstream,
    resources::{Wan, WanId, WanLease, WanSpec, WanStatus},
    wan_pick,
};

/// The WANs as clients see them: one, on the port the WAN pick chose, with that port's lease and
/// whether the internet comes through it.
pub fn wans(upstreams: &[SeenUpstream]) -> Vec<Wan> {
    let port = wan_pick::pick(upstreams);
    let on = port.and_then(|p| upstreams.iter().find(|u| u.port == p));
    vec![Wan {
        id: WanId::first(),
        spec: WanSpec { port },
        status: WanStatus {
            lease: on.map(|u| WanLease { address: u.address.clone(), gateway: u.gateway.clone() }),
            internet: on.is_some_and(|u| u.internet_since.is_some()),
        },
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upstream(port: u32, leased: &str, online: Option<&str>) -> SeenUpstream {
        SeenUpstream {
            port,
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            leased_at: leased.parse().unwrap(),
            internet_since: online.map(|t| t.parse().unwrap()),
        }
    }

    #[test]
    fn with_no_lease_there_is_one_wan_on_no_port_with_no_lease_and_no_internet() {
        assert_eq!(
            wans(&[]),
            vec![Wan {
                id: WanId("1".into()),
                spec: WanSpec { port: None },
                status: WanStatus { lease: None, internet: false },
            }]
        );
    }

    #[test]
    fn the_wan_shows_the_lease_and_the_internet_of_the_picked_port_only() {
        let ports = [
            upstream(1, "2030-01-01T10:00:00Z", None),
            upstream(2, "2030-01-01T10:05:00Z", Some("2030-01-01T10:06:00Z")),
        ];

        let wan = &wans(&ports)[0];

        assert_eq!(wan.spec.port, Some(2));
        assert_eq!(
            wan.status,
            WanStatus {
                lease: Some(WanLease { address: "198.51.100.102".into(), gateway: Some("198.51.100.1".into()) }),
                internet: true,
            }
        );
    }
}
