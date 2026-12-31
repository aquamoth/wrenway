use serde_json::{Value, json};

use wrenway_hal::{
    HeldAddress, HeldAddresses, Observation, Presence, Time, Upstream, UpstreamLease, VlanServer, VlanServers,
};

use crate::support::{TestCore, eventually};

#[tokio::test]
async fn with_no_lease_on_any_port_the_one_wan_is_on_no_port() {
    let core = TestCore::start().await;

    assert_eq!(
        core.get("/api/v1/wans").await,
        (
            200,
            json!({ "items": [{
                "id": "1",
                "spec": { "port": null, "mobile": false, "offline": false, "end_mobile_after": "one_minute" },
                "status": { "checking": false, "lease": null, "internet": false, "ports": [1, 2, 3, 4], "other_routers": [], "held_addresses": [], "vlan_servers": [], "mobile": [] },
            }]})
        )
    );
}

#[tokio::test]
async fn the_port_with_a_lease_is_the_wan_with_its_lease_and_internet_in_status() {
    let core = TestCore::start().await;

    core.report_upstream(2, true);

    let wans = core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["internet"] == true).await;
    assert_eq!(
        wans,
        json!({ "items": [{
            "id": "1",
            "spec": { "port": 2, "mobile": false, "offline": false, "end_mobile_after": "one_minute" },
            "status": {
                "checking": false,
                "lease": { "address": "198.51.100.102", "gateway": "198.51.100.1" },
                "internet": true,
                "ports": [1, 2, 3, 4],
                "other_routers": [],
                "held_addresses": [],
                "vlan_servers": [],
                "mobile": [],
            },
        }]})
    );
}

#[tokio::test]
async fn the_wan_is_read_by_its_id() {
    let core = TestCore::start().await;
    let (_, wans) = core.get("/api/v1/wans").await;

    assert_eq!(core.get("/api/v1/wans/1").await, (200, wans["items"][0].clone()));
    assert_eq!(
        core.get("/api/v1/wans/2").await,
        (404, json!({ "code": "no_such_wan", "message": "There is no WAN 2." }))
    );
}

#[tokio::test]
async fn a_subscription_to_the_wans_sends_them_first_then_each_change() {
    let core = TestCore::start().await;
    let mut live = core.live().await;
    live.subscribe("wans").await;
    let (_, wans) = core.get("/api/v1/wans").await;
    assert_eq!(live.next().await, json!({ "topic": "wans", "kind": "snapshot", "items": wans["items"] }));

    core.report_upstream(2, false);
    let leased = live.next().await;
    assert_eq!(leased["kind"], "changed");
    assert_eq!(leased["item"]["spec"]["port"], 2);
    assert_eq!(leased["item"]["status"]["internet"], false);

    core.report_upstream(2, true);
    let online = live.next().await;
    assert_eq!(online["item"]["status"]["internet"], true);
}

#[tokio::test]
async fn the_owner_sets_the_wan_by_hand_on_a_port_with_no_lease_and_a_later_lease_elsewhere_does_not_move_it() {
    let core = TestCore::start().await;

    let (status, wan) = core.patch("/api/v1/wans/1", json!({ "spec": { "port": 4 } })).await;

    assert_eq!(status, 200);
    assert_eq!(
        wan,
        json!({
            "id": "1",
            "spec": { "port": 4, "mobile": false, "offline": false, "end_mobile_after": "one_minute" },
            "status": { "checking": false, "lease": null, "internet": false, "ports": [1, 2, 3, 4], "other_routers": [], "held_addresses": [], "vlan_servers": [], "mobile": [] },
        })
    );
    assert_eq!(core.get("/api/v1/wans/1").await, (200, wan));
    assert_eq!(core.mock.networks().unwrap().wan, Some(4));

    core.report_upstream(2, true);

    let wans = core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["other_routers"] == json!([2])).await;
    assert_eq!(wans["items"][0]["spec"]["port"], 4);
    assert_eq!(core.mock.networks().unwrap().wan, Some(4));
}

#[tokio::test]
async fn a_port_the_box_does_not_have_is_refused_with_a_clear_message() {
    let core = TestCore::start().await;

    assert_eq!(
        core.patch("/api/v1/wans/1", json!({ "spec": { "port": 9 } })).await,
        (422, json!({ "code": "no_such_port", "message": "The box has no port 9." }))
    );
    assert_eq!(core.get("/api/v1/wans/1").await.1["spec"]["port"], json!(null));
}

#[tokio::test]
async fn setting_a_wan_that_does_not_exist_or_a_field_that_cannot_be_set_is_refused() {
    let core = TestCore::start().await;

    let (status, error) = core.patch("/api/v1/wans/2", json!({ "spec": { "port": 2 } })).await;
    assert_eq!((status, error["code"].as_str()), (404, Some("no_such_wan")));

    let (status, error) = core.patch("/api/v1/wans/1", json!({ "spec": { "automatic": true } })).await;
    assert_eq!((status, error["code"].as_str()), (422, Some("invalid_request")));
}

#[tokio::test]
async fn another_router_on_a_port_that_is_not_the_wan_is_named_and_before_activate_nobody_untagged_gets_dhcp() {
    let core = TestCore::start().await;
    core.report_quiet_ports();
    let served = || core.mock.dhcp().is_some_and(|d| d.ports == [1, 2, 3, 4]);
    for _ in 0..500 {
        if served() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert!(served(), "every port is served once the HAL has listened on it");

    // The modem on port 2; an old router left on port 3, with no internet of its own.
    core.report_upstream(2, true);
    core.report_upstream(3, false);

    let wans = core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["other_routers"] == json!([3])).await;
    assert_eq!(wans["items"][0]["spec"]["port"], 2);
    // Port 3 stays in the LAN, and the box answers nobody on the LAN untagged meanwhile (#318).
    let dhcp = core.mock.dhcp().unwrap();
    assert_eq!((dhcp.ports, dhcp.quiet_untagged), (vec![1, 3, 4], true));
}

#[tokio::test]
async fn subscribers_hear_a_wan_set_by_hand() {
    let core = TestCore::start().await;
    let mut live = core.live().await;
    live.subscribe("wans").await;
    assert_eq!(live.next().await["kind"], "snapshot");

    let (_, wan) = core.patch("/api/v1/wans/1", json!({ "spec": { "port": 3 } })).await;

    assert_eq!(live.next().await, json!({ "topic": "wans", "kind": "changed", "item": wan }));
}

#[tokio::test]
async fn once_activated_the_signed_in_owner_still_sets_the_wan_by_hand() {
    let core = TestCore::activated().await;

    let (status, wan) = core.patch("/api/v1/wans/1", json!({ "spec": { "port": 3 } })).await;

    assert_eq!(
        (status, &wan["spec"]),
        (200, &json!({ "port": 3, "mobile": false, "offline": false, "end_mobile_after": "one_minute" }))
    );
}

/// A box with one port (#271), such as a bare Raspberry Pi: with the modem on it, it is the WAN, and
/// nothing is served by cable. The LAN stands all the same, for the box's own Wi-Fi.
#[tokio::test]
async fn on_a_one_port_box_the_port_with_the_modem_is_the_wan_and_no_port_is_served() {
    let core = TestCore::on_box(|hal| hal.set_ports(vec![1])).await;

    core.report_upstream(1, true);

    let wans = core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["internet"] == true).await;
    assert_eq!(
        wans["items"][0]["spec"],
        json!({ "port": 1, "mobile": false, "offline": false, "end_mobile_after": "one_minute" })
    );
    assert_eq!(wans["items"][0]["status"]["ports"], json!([1]));
    eventually("the core to hand the WAN", || core.mock.networks().is_some_and(|n| n.wan == Some(1))).await;
    let (networks, dhcp) = (core.mock.networks().unwrap(), core.mock.dhcp().unwrap());
    assert_eq!(dhcp.ports, [] as [u32; 0], "the only port is the WAN: nobody is served by cable");
    assert_eq!(networks.trunks, [] as [u32; 0]);
    assert!(!networks.lan_address.is_empty(), "the LAN has its subnet, with no port on it");
}

/// With nothing handing out addresses on it, the only port is served once the HAL has listened
/// there, as any port is: a computer plugged into it reaches the wizard.
#[tokio::test]
async fn on_a_one_port_box_with_no_modem_the_only_port_is_served() {
    let core = TestCore::on_box(|hal| hal.set_ports(vec![1])).await;
    assert_eq!(core.mock.dhcp().unwrap().ports, [] as [u32; 0], "not before the HAL has listened there");

    core.mock.report(Observation::upstream(Upstream { port: 1, lease: None, listened: true }));

    eventually("the core to serve the only port", || core.mock.dhcp().is_some_and(|d| d.ports == [1])).await;
    assert_eq!(core.mock.networks().unwrap().wan, None);
    assert_eq!(core.get("/api/v1/wans/1").await.1["spec"]["port"], json!(null));
}

#[tokio::test]
async fn activate_is_refused_while_another_dhcp_server_hands_out_addresses_on_the_lan() {
    let core = TestCore::signed_in().await;
    core.report_quiet_ports();
    core.report_upstream(2, true);
    core.report_upstream(3, false);
    core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["other_routers"] == json!([3])).await;

    let (status, error) = core.post("/api/v1/setup/activate", json!({})).await;

    assert_eq!((status, error["code"].as_str()), (422, Some("dhcp_server_on_the_lan")));
    assert_eq!(
        error["message"],
        "The router on port 3 hands out addresses on the LAN. Turn its DHCP off, or adopt it, before Activate."
    );
}

#[tokio::test]
async fn activate_is_refused_while_a_dhcp_server_answers_on_a_vlan_the_appliance_uses_and_all_its_dhcp_stops() {
    let core = TestCore::signed_in().await;
    core.report_quiet_ports();
    core.report_upstream(2, true);
    let server = |vlan| VlanServer { port: 3, vlan, hardware_address: "02:00:00:00:01:01".into() };
    core.mock.report(Observation::vlan_servers(VlanServers { servers: vec![server(20)] }));
    let wans = core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["vlan_servers"] != json!([])).await;

    assert_eq!(wans["items"][0]["status"]["vlan_servers"], json!([{ "port": 3, "vlan": 20 }]));
    assert!(core.mock.dhcp().unwrap().quiet_everywhere);
    let (status, error) = core.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!((status, error["code"].as_str()), (422, Some("dhcp_server_on_a_vlan")));
    assert_eq!(
        error["message"],
        "A router behind port 3 hands out addresses on VLAN 20. Turn its DHCP off, or unplug port 3, before Activate."
    );

    // None heard for a while: the appliance serves again, and Activate goes through.
    core.mock.report(Observation::vlan_servers(VlanServers::default()));
    core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["vlan_servers"] == json!([])).await;
    assert!(!core.mock.dhcp().unwrap().quiet_everywhere);
    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
}

/// What `GET /api/v1/system/old-address` answers a browser, without a session, that came by `host`.
async fn old_address(core: &TestCore, host: &str) -> serde_json::Value {
    let request = core.anonymous().request(reqwest::Method::GET, "/api/v1/system/old-address").header("host", host);
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), 200, "it answers before sign-in");
    response.json::<serde_json::Value>().await.unwrap()["status"]["stops_in_seconds"].clone()
}

#[tokio::test]
async fn a_browser_at_the_old_address_is_told_how_long_it_lasts_once_that_server_is_silenced() {
    let core = TestCore::signed_in().await;
    core.report_quiet_ports();
    core.report_upstream(2, true);
    // An access point at its factory settings hands out 192.168.1.0/24 on port 3; the box holds
    // 192.168.1.100 there until 5 minutes 42 seconds from now, by the mock's clock.
    let lease = UpstreamLease {
        address: "192.168.1.100".into(),
        gateway: Some("192.168.1.1".into()),
        obtained: Time("2030-01-01T00:00:00Z".parse().unwrap()),
        internet: false,
        reached_internet: None,
        server_hardware_address: Some("02:00:00:00:01:01".into()),
    };
    core.mock.report(Observation::upstream(Upstream { port: 3, lease: Some(lease), listened: true }));
    let until = Time("2030-01-01T00:05:42Z".parse().unwrap());
    let held = HeldAddress { port: 3, address: "192.168.1.100".into(), prefix: 24, until };
    core.mock.report(Observation::held(HeldAddresses { addresses: vec![held] }));
    core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["held_addresses"] != json!([])).await;

    // While it still hands out addresses, reconnecting would get one of its own again.
    assert_eq!(old_address(&core, "192.168.1.100").await, json!(null));

    // Silenced: no offer from it for a while.
    core.mock.report(Observation::upstream(Upstream { port: 3, lease: None, listened: true }));
    core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["other_routers"] == json!([])).await;

    assert_eq!(old_address(&core, "192.168.1.100").await, json!(342));
    assert_eq!(old_address(&core, "192.168.1.100:8443").await, json!(342));
    for elsewhere in ["router.local", "router.home.arpa", "192.168.1.1", "127.0.0.1"] {
        assert_eq!(old_address(&core, elsewhere).await, json!(null), "{elsewhere}");
    }
}

/// The device with hardware address `mac`, as `GET /api/v1/devices` lists it.
async fn device(core: &TestCore, mac: &str) -> serde_json::Value {
    let (_, list) = core.get("/api/v1/devices").await;
    let found = list["items"].as_array().unwrap().iter().find(|d| d["status"]["hardware_addresses"][0] == mac);
    found.cloned().unwrap_or_default()
}

#[tokio::test]
async fn a_device_still_at_an_address_in_the_old_range_is_on_an_old_ip_until_it_renews_into_the_appliances() {
    const LAPTOP: &str = "02:00:00:00:00:51";
    let core = TestCore::signed_in().await;
    core.report_quiet_ports();
    core.report_upstream(2, true);
    // An access point at its factory settings hands out 192.168.1.0/24 on port 3, where the box
    // holds 192.168.1.100, and a laptop on its network is heard at an address it handed out.
    let lease = UpstreamLease {
        address: "192.168.1.100".into(),
        gateway: Some("192.168.1.1".into()),
        obtained: Time("2030-01-01T00:00:00Z".parse().unwrap()),
        internet: false,
        reached_internet: None,
        server_hardware_address: Some("02:00:00:00:01:01".into()),
    };
    core.mock.report(Observation::upstream(Upstream { port: 3, lease: Some(lease), listened: true }));
    let until = Time("2030-01-01T01:00:00Z".parse().unwrap());
    let held = HeldAddress { port: 3, address: "192.168.1.100".into(), prefix: 24, until };
    core.mock.report(Observation::held(HeldAddresses { addresses: vec![held] }));
    core.mock.report(Observation::presence(Presence::online(LAPTOP, Some("192.168.1.50".into()))));
    core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["held_addresses"] != json!([])).await;
    let laptop = core.get_until("/api/v1/devices", |d| d["items"].as_array().is_some_and(|i| !i.is_empty())).await;
    assert_eq!(laptop["items"][0]["status"]["ip_address"], "192.168.1.50");

    // While that server still hands out addresses, the box serves nobody untagged: asking again
    // would only get one of its own again.
    assert_eq!(device(&core, LAPTOP).await["status"]["old_ip"], false);

    // Silenced: the box serves its own range again, and the laptop is still on an old IP.
    core.mock.report(Observation::upstream(Upstream { port: 3, lease: None, listened: true }));
    core.get_until("/api/v1/wans", |w| w["items"][0]["status"]["other_routers"] == json!([])).await;
    assert_eq!(device(&core, LAPTOP).await["status"]["old_ip"], true);

    // Offline, it is on no network.
    core.mock.report(Observation::presence(Presence::offline(LAPTOP)));
    core.get_until("/api/v1/devices", |d| d["items"][0]["status"]["online"] == false).await;
    assert_eq!(device(&core, LAPTOP).await["status"]["old_ip"], false);
    core.mock.report(Observation::presence(Presence::online(LAPTOP, Some("192.168.1.50".into()))));
    core.get_until("/api/v1/devices", |d| d["items"][0]["status"]["old_ip"] == true).await;

    // Plugged in again, it asks the box, and gets an address in the box's own range.
    let renewed = core.report_lease_at(LAPTOP, "laptop", "192.0.2.10").await;
    assert_eq!(renewed["status"]["ip_address"], "192.0.2.10");
    assert_eq!(device(&core, LAPTOP).await["status"]["old_ip"], false);
}

#[tokio::test]
async fn before_activate_the_wan_is_not_set_to_the_port_the_device_driving_setup_is_on() {
    // The phone is behind an access point on port 2: as the WAN, port 2 would serve it nothing.
    let core = TestCore::start().await;
    let (_, on_the_phone) = core.device_browser("02:00:00:00:00:01", "phone", "127.0.2.1").await;
    core.mock.report(crate::links::heard(&[("02:00:00:00:00:01", 2)]));
    let to = |port: u32| json!({ "spec": { "port": port } });

    // Until the core has heard where the phone is, nothing is refused: set the WAN back each time.
    let mut answer = on_the_phone.patch("/api/v1/wans/1", to(2)).await;
    for _ in 0..200 {
        if answer.0 != 200 {
            break;
        }
        assert_eq!(core.patch("/api/v1/wans/1", to(1)).await.0, 200);
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        answer = on_the_phone.patch("/api/v1/wans/1", to(2)).await;
    }

    assert_eq!(
        answer,
        (
            422,
            json!({ "code": "cuts_your_own_access", "message": "You are connected through port 2. Pick another port." })
        )
    );
    assert_eq!(on_the_phone.patch("/api/v1/wans/1", to(3)).await.0, 200, "another port");
    assert_eq!(core.patch("/api/v1/wans/1", to(2)).await.0, 200, "from no device the appliance can tell");
}

#[tokio::test]
async fn a_phone_is_listed_by_its_name_and_used_alone_once_the_owner_chooses_mobile_internet() {
    let core = TestCore::activated().await;
    core.patch("/api/v1/wans/1", json!({ "spec": { "port": 1 } })).await;
    core.report_upstream(1, true);
    core.report_phone();
    let phone = |in_use: bool| {
        json!([{
            "id": "EXAMPLE0001",
            "name": "Pixel 7a",
            "sharing": true,
            "in_use": in_use,
            "internet": true,
            "lease": { "address": "198.51.100.201", "gateway": "198.51.100.1" },
        }])
    };
    let leased = |wan: &Value| wan["status"]["mobile"][0]["lease"] != Value::Null;
    assert_eq!(core.get_until("/api/v1/wans/1", leased).await["status"]["mobile"], phone(false), "it waits");

    let spec = json!({ "spec": { "mobile": true, "end_mobile_after": "never" } });
    let (status, wan) = core.patch("/api/v1/wans/1", spec).await;

    assert_eq!(
        (status, &wan["spec"]),
        (200, &json!({ "port": null, "mobile": true, "offline": false, "end_mobile_after": "never" }))
    );
    assert_eq!(core.get("/api/v1/wans/1").await.1["status"]["mobile"], phone(true));
    let both = core.patch("/api/v1/wans/1", json!({ "spec": { "port": 1, "mobile": true } })).await;
    assert_eq!((both.0, &both.1["code"]), (422, &json!("one_internet")));
    assert_eq!(core.get("/api/v1/wans/2/usage?period=day").await.0, 404);
}
