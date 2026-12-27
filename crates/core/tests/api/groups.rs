use serde_json::{Value, json};

use crate::support::TestCore;

/// The VLAN the appliance gives each built-in group: 10, 20, 30 and 40, in the order they are offered.
fn vlan(id: &str) -> u16 {
    match id {
        "home" => 10,
        "visitors" => 20,
        "untrusted" => 30,
        _ => 40,
    }
}

fn group(id: &str, name: &str, fixed: bool) -> Value {
    let reaches: &[&str] = if id == "home" { &["untrusted", "visitors"] } else { &[] };
    json!({
        "id": id,
        "spec": { "name": name, "paused": false, "management": id == "home", "internet": id != "black_hole", "reaches": reaches, "vlan": vlan(id), "count_sites": false },
        "status": { "built_in": true, "fixed": fixed, "access": "free", "limited_by": null, "next_block": null },
    })
}

/// An answer with each group's subnet left out (a group, a list of them, or a live message), since
/// the appliance picks them at random; each must be there.
fn without_subnets((status, mut answer): (u16, Value)) -> (u16, Value) {
    let groups: Vec<&mut Value> = if answer.get("items").is_some() {
        answer["items"].as_array_mut().into_iter().flatten().collect()
    } else if answer.get("item").is_some() {
        vec![&mut answer["item"]]
    } else {
        vec![&mut answer]
    };
    for group in groups {
        let subnet = group["spec"].as_object_mut().and_then(|spec| spec.remove("subnet"));
        assert!(subnet.as_ref().is_some_and(Value::is_string), "a subnet in {group}");
    }
    (status, answer)
}

#[tokio::test]
async fn the_built_in_access_groups_are_listed_in_the_order_they_are_offered() {
    let core = TestCore::start().await;

    let expected = json!({ "items": [
        group("home", "Home", false),
        group("visitors", "Visitors", true),
        group("untrusted", "Untrusted", true),
        group("black_hole", "Black hole", false),
    ]});
    assert_eq!(without_subnets(core.get("/api/v1/groups").await), (200, expected));
}

#[tokio::test]
async fn one_group_is_read_by_its_id_and_one_that_does_not_exist_is_not_found() {
    let core = TestCore::start().await;

    assert_eq!(
        without_subnets(core.get("/api/v1/groups/untrusted").await),
        (200, group("untrusted", "Untrusted", true))
    );
    let expected = json!({ "code": "no_such_group", "message": "There is no access group garage." });
    assert_eq!(core.get("/api/v1/groups/garage").await, (404, expected.clone()));
    assert_eq!(core.patch("/api/v1/groups/garage", json!({ "spec": { "name": "Garage" } })).await, (404, expected));
}

#[tokio::test]
async fn home_is_renamed_in_place_and_the_new_name_stays() {
    let core = TestCore::start().await;

    let (status, renamed) =
        without_subnets(core.patch("/api/v1/groups/home", json!({ "spec": { "name": " Family " } })).await);

    assert_eq!((status, &renamed), (200, &group("home", "Family", false)));
    assert_eq!(without_subnets(core.get("/api/v1/groups/home").await), (200, renamed));
}

#[tokio::test]
async fn visitors_and_untrusted_keep_their_names() {
    let core = TestCore::start().await;

    let (status, error) = core.patch("/api/v1/groups/visitors", json!({ "spec": { "name": "Guests" } })).await;

    assert_eq!(status, 422);
    assert_eq!(error, json!({ "code": "fixed_group", "message": "Visitors is built in: it keeps its name." }));
}

#[tokio::test]
async fn each_group_shows_its_own_subnet_a_192_168_x_0_24_homes_the_lan_and_apart_from_every_other_groups() {
    let core = TestCore::start().await;

    let (_, list) = core.get("/api/v1/groups").await;

    let subnets: Vec<&str> =
        list["items"].as_array().unwrap().iter().map(|g| g["spec"]["subnet"].as_str().unwrap()).collect();
    let networks = core.mock.networks().unwrap();
    let handed: Vec<&str> = networks.groups.iter().map(|g| g.address.as_str()).collect();
    for (n, subnet) in subnets.iter().enumerate() {
        let (network, prefix) = subnet.split_once('/').unwrap();
        let octets: Vec<&str> = network.split('.').collect();
        assert_eq!((&octets[..2], octets[3], prefix), (&["192", "168"][..], "0", "24"), "{subnet}");
        let appliance = format!("{}.1", octets[..3].join("."));
        let home = list["items"][n]["id"] == "home";
        assert_eq!(networks.lan_address == appliance, home, "{subnet}: only Home's is the LAN's (#203)");
        assert_eq!(handed[n], appliance, "the HAL has the appliance on its first address");
        assert!(!subnets[n + 1..].contains(subnet), "{subnet} twice");
    }
}

#[tokio::test]
async fn a_groups_subnet_and_vlan_are_changed_and_the_hal_is_handed_them() {
    let core = TestCore::activated().await;

    let (status, home) =
        core.patch("/api/v1/groups/home", json!({ "spec": { "subnet": "10.20.30.0/24", "vlan": 70 } })).await;

    assert_eq!(status, 200, "{home}");
    assert_eq!((&home["spec"]["subnet"], &home["spec"]["vlan"]), (&json!("10.20.30.0/24"), &json!(70)));
    assert_eq!(core.get("/api/v1/groups/home").await.1, home);
    let networks = core.mock.networks().unwrap();
    let handed = networks.groups.iter().find(|g| g.id == "home").unwrap();
    assert_eq!((handed.address.as_str(), handed.prefix, handed.vlan), ("10.20.30.1", 24, Some(70)));
}

#[tokio::test]
async fn a_subnet_that_clashes_and_vlan_1_or_another_groups_vlan_are_refused_with_words_for_people() {
    let core = TestCore::start().await;
    let visitors = core.get("/api/v1/groups/visitors").await.1["spec"]["subnet"].as_str().unwrap().to_string();
    let lan_address = core.mock.networks().unwrap().lan_address;
    let lan = format!("{}.0/24", lan_address.rsplit_once('.').unwrap().0);

    for (spec, code, message) in [
        (json!({ "subnet": lan }), "subnet_taken", format!("{lan} overlaps the subnet of access group \"Home\".")),
        (
            json!({ "subnet": visitors }),
            "subnet_taken",
            format!("{visitors} overlaps the subnet of access group \"Visitors\"."),
        ),
        (
            json!({ "subnet": "192.168.0.0/16" }),
            "subnet_taken",
            "192.168.0.0/16 overlaps the subnet of access group \"Home\".".into(),
        ),
        (
            json!({ "subnet": "198.51.100.0/24" }),
            "invalid_subnet",
            "198.51.100.0/24 isn't a private subnet. Use one in 10.0.0.0/8, 172.16.0.0/12 or 192.168.0.0/16.".into(),
        ),
        (
            json!({ "subnet": "10.20.30.1/24" }),
            "invalid_subnet",
            "\"10.20.30.1/24\" isn't a subnet written as 192.168.42.0/24.".into(),
        ),
        (json!({ "vlan": 1 }), "invalid_vlan", "VLAN 1 is the untagged LAN's. Use a VLAN ID from 2 to 4094.".into()),
        (json!({ "vlan": 4095 }), "invalid_vlan", "A VLAN ID is a number from 2 to 4094.".into()),
        (json!({ "vlan": 20 }), "vlan_taken", "VLAN 20 is in use by access group \"Visitors\".".into()),
    ] {
        let answer = core.patch("/api/v1/groups/untrusted", json!({ "spec": spec })).await;
        assert_eq!(answer, (422, json!({ "code": code, "message": message })), "{spec}");
    }
    assert_eq!(core.get("/api/v1/groups/untrusted").await.1["spec"]["vlan"], json!(30), "nothing changed");
}

#[tokio::test]
async fn homes_subnet_is_the_lan_subnet_which_follows_it_before_activate_and_stays_after() {
    let core = TestCore::start().await;
    let lan = |core: &TestCore| core.mock.networks().unwrap().lan_address;
    let home = core.get("/api/v1/groups/home").await.1["spec"]["subnet"].as_str().unwrap().to_string();
    assert_eq!(format!("{}.1", home.rsplit_once('.').unwrap().0), lan(&core), "the box's first network (#203)");

    let (status, moved) = core.patch("/api/v1/groups/home", json!({ "spec": { "subnet": "10.20.30.0/24" } })).await;

    assert_eq!(status, 200, "{moved}");
    assert_eq!(lan(&core), "10.20.30.1", "before Activate the LAN subnet moves with Home's");
}

#[tokio::test]
async fn from_activate_on_homes_new_subnet_leaves_the_lan_subnet_where_it_is() {
    let core = TestCore::activated().await;
    let lan_address = core.mock.networks().unwrap().lan_address;
    let narrower = format!("{}.0/25", lan_address.rsplit_once('.').unwrap().0);

    let answer = core.patch("/api/v1/groups/home", json!({ "spec": { "subnet": narrower } })).await;
    let (status, _) = core.patch("/api/v1/groups/home", json!({ "spec": { "subnet": "10.20.31.0/24" } })).await;

    let message = format!("{narrower} overlaps the LAN subnet.");
    assert_eq!(answer, (422, json!({ "code": "subnet_taken", "message": message })));
    assert_eq!(status, 200);
    assert_eq!(core.mock.networks().unwrap().lan_address, lan_address, "the LAN subnet stays");
}

#[tokio::test]
async fn two_groups_given_one_subnet_in_one_changeset_are_refused_together() {
    let core = TestCore::start().await;
    let update = |id: &str| json!({ "op": "update_group", "id": id, "spec": { "subnet": "10.20.30.0/24" } });

    let (status, refusal) = core
        .post("/api/v1/changesets", json!({ "spec": { "operations": [update("home"), update("visitors")] } }))
        .await;

    assert_eq!(status, 422, "{refusal}");
    assert_eq!(
        refusal,
        json!({
            "code": "subnet_taken",
            "message": "Operation 2: 10.20.30.0/24 overlaps the subnet of access group \"Home\".",
        })
    );
    assert_ne!(core.get("/api/v1/groups/home").await.1["spec"]["subnet"], json!("10.20.30.0/24"), "all or none");
}

#[tokio::test]
async fn after_activate_a_new_subnet_is_a_revision_and_a_new_vlan_for_home_is_risky() {
    let core = TestCore::activated().await;

    let subnet = core.patch("/api/v1/groups/visitors", json!({ "spec": { "subnet": "10.20.30.0/24" } })).await;
    let (_, pending) = core.get("/api/v1/changesets/pending").await;
    let vlan = core.patch("/api/v1/groups/home", json!({ "spec": { "vlan": 70 } })).await;

    assert_eq!(subnet.0, 200, "{}", subnet.1);
    assert_eq!(pending["code"], "not_pending", "a new subnet is not risky: {pending}");
    assert_eq!(vlan.0, 200, "{}", vlan.1);
    let (_, revisions) = core.get("/api/v1/revisions").await;
    let summaries: Vec<&str> =
        revisions["items"].as_array().unwrap().iter().map(|r| r["status"]["summary"].as_str().unwrap()).collect();
    assert_eq!(
        summaries[..2],
        [
            "Changed the VLAN ID of access group \"Home\" to 70",
            "Changed the subnet of access group \"Visitors\" to 10.20.30.0/24",
        ]
    );
    let (status, window) = core.get("/api/v1/changesets/pending").await;
    assert_eq!(status, 200, "Home's new VLAN opened a confirm window: {window}");
}

#[tokio::test]
async fn a_change_to_a_field_clients_may_not_set_is_refused() {
    let core = TestCore::start().await;

    let (status, error) = core.patch("/api/v1/groups/home", json!({ "spec": { "fixed": false } })).await;

    assert_eq!((status, error["code"].as_str()), (422, Some("invalid_request")));
}

#[tokio::test]
async fn a_built_in_group_can_not_be_deleted() {
    let core = TestCore::start().await;

    for (id, name) in
        [("home", "Home"), ("visitors", "Visitors"), ("untrusted", "Untrusted"), ("black_hole", "Black hole")]
    {
        let expected = json!({ "code": "built_in", "message": format!("{name} is built in: it can't be deleted.") });
        assert_eq!(core.delete(&format!("/api/v1/groups/{id}")).await, (422, expected), "for {id}");
    }
    assert_eq!(core.delete("/api/v1/groups/garage").await.0, 404);
    assert_eq!(core.get("/api/v1/groups").await.1["items"].as_array().unwrap().len(), 4);
}

#[tokio::test]
async fn the_owner_creates_a_group_of_their_own_which_is_listed_after_home_and_heard_live() {
    let core = TestCore::activated().await;
    let mut live = core.live().await;
    live.subscribe("groups").await;
    live.next().await;

    let (status, kids) = core.post("/api/v1/groups", json!({ "spec": { "name": "Kids" } })).await;

    assert_eq!(status, 201, "{kids}");
    assert_eq!(kids["id"], "1");
    assert_eq!(kids["spec"]["name"], "Kids");
    assert_eq!(kids["spec"]["management"], false);
    assert_eq!(kids["spec"]["vlan"], 50);
    assert!(kids["spec"]["subnet"].is_string(), "{kids}");
    assert_eq!(kids["status"]["built_in"], false);
    // Every group, so that a client lists it in its place: after Home.
    let (_, list) = core.get("/api/v1/groups").await;
    assert_eq!(live.next().await, json!({ "topic": "groups", "kind": "snapshot", "items": list["items"] }));
    let ids: Vec<&Value> = list["items"].as_array().unwrap().iter().map(|g| &g["id"]).collect();
    assert_eq!(ids, ["home", "1", "visitors", "untrusted", "black_hole"]);
    assert_eq!(list["items"][1], kids);
    assert_eq!(core.get("/api/v1/revisions").await.1["items"][0]["status"]["summary"], "Created access group \"Kids\"");
}

#[tokio::test]
async fn a_new_group_needs_a_name_no_other_group_has() {
    let core = TestCore::activated().await;

    let (status, error) = core.post("/api/v1/groups", json!({ "spec": {} })).await;
    assert_eq!((status, error["code"].as_str()), (422, Some("invalid_name")));
    let (status, error) = core.post("/api/v1/groups", json!({ "spec": { "name": "visitors" } })).await;
    assert_eq!(
        (status, error),
        (422, json!({ "code": "name_taken", "message": "There is an access group called \"visitors\" already." }))
    );
}

#[tokio::test]
async fn deleting_a_group_moves_its_devices_to_the_group_named_or_to_untrusted() {
    let core = TestCore::activated().await;
    let tablet = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let laptop = core.report_lease("02:00:00:00:00:02", "laptop").await;
    for (name, device) in [("Kids", &tablet), ("Guests", &laptop)] {
        let (_, group) = core.post("/api/v1/groups", json!({ "spec": { "name": name } })).await;
        let path = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
        assert_eq!(core.patch(&path, json!({ "spec": { "group": group["id"] } })).await.0, 200);
    }

    assert_eq!(core.delete("/api/v1/groups/1?devices_to=1").await.1["code"], "same_group");
    assert_eq!(core.delete("/api/v1/groups/1?devices_to=garage").await.1["code"], "no_such_group");
    assert_eq!(core.delete("/api/v1/groups/1?devices_to=home").await, (204, Value::Null));
    assert_eq!(core.delete("/api/v1/groups/2").await, (204, Value::Null));

    for (device, group) in [(&tablet, "home"), (&laptop, "untrusted")] {
        let (_, now) = core.get(&format!("/api/v1/devices/{}", device["id"].as_str().unwrap())).await;
        assert_eq!(now["spec"]["group"], group, "{now}");
    }
    assert_eq!(core.get("/api/v1/groups/1").await.0, 404);
    let summaries: Vec<Value> = core.get("/api/v1/revisions").await.1["items"].as_array().unwrap()[..2]
        .iter()
        .map(|r| r["status"]["summary"].clone())
        .collect();
    assert_eq!(
        summaries,
        [
            "Deleted access group \"Guests\" and moved its device to Untrusted",
            "Deleted access group \"Kids\" and moved its device to Home",
        ]
    );
}

#[tokio::test]
async fn once_activated_a_rename_by_the_signed_in_owner_is_made() {
    let core = TestCore::activated().await;

    let (status, renamed) = core.patch("/api/v1/groups/home", json!({ "spec": { "name": "Family" } })).await;

    assert_eq!((status, renamed["spec"]["name"].as_str()), (200, Some("Family")));
}

#[tokio::test]
async fn a_subscription_sends_every_group_first_and_then_each_rename() {
    let core = TestCore::start().await;
    let (_, list) = core.get("/api/v1/groups").await;
    let (mut first, mut second) = (core.live().await, core.live().await);
    for live in [&mut first, &mut second] {
        live.subscribe("groups").await;
        assert_eq!(live.next().await, json!({ "topic": "groups", "kind": "snapshot", "items": list["items"] }));
    }

    let (_, renamed) = core.patch("/api/v1/groups/home", json!({ "spec": { "name": "Family" } })).await;

    for live in [&mut first, &mut second] {
        assert_eq!(live.next().await, json!({ "topic": "groups", "kind": "changed", "item": renamed }));
    }
}

#[tokio::test]
async fn a_group_is_paused_and_resumed_its_status_says_so_and_every_subscriber_hears_it() {
    let core = TestCore::activated().await;
    let mut live = core.live().await;
    live.subscribe("groups").await;
    live.next().await;

    let (status, paused) =
        without_subnets(core.patch("/api/v1/groups/untrusted", json!({ "spec": { "paused": true } })).await);

    let expected = json!({
        "id": "untrusted",
        "spec": { "name": "Untrusted", "paused": true, "management": false, "internet": true, "reaches": [], "vlan": 30, "count_sites": false },
        "status": { "built_in": true, "fixed": true, "access": "paused", "limited_by": null, "next_block": null },
    });
    assert_eq!((status, &paused), (200, &expected));
    assert_eq!(
        without_subnets((0, live.next().await)).1,
        json!({ "topic": "groups", "kind": "changed", "item": expected })
    );
    assert_eq!(without_subnets(core.get("/api/v1/groups/untrusted").await), (200, expected));

    let (status, resumed) =
        without_subnets(core.patch("/api/v1/groups/untrusted", json!({ "spec": { "paused": false } })).await);

    assert_eq!((status, &resumed), (200, &group("untrusted", "Untrusted", true)));
    assert_eq!(
        without_subnets((0, live.next().await)).1,
        json!({ "topic": "groups", "kind": "changed", "item": resumed })
    );
}

#[tokio::test]
async fn a_groups_downloads_and_uploads_are_limited_a_limit_changed_and_removed_and_the_hal_handed_each() {
    let core = TestCore::activated().await;
    let (_, things) = core.post("/api/v1/groups", json!({ "spec": { "name": "Things" } })).await;
    let id = things["id"].as_str().unwrap();
    let path = format!("/api/v1/groups/{id}");
    assert_eq!(things["spec"].get("upload_limit_kbps"), None, "none at first");
    let device = core.report_lease_at("02:00:00:00:00:01", "camera", "192.0.2.10").await;
    let device = format!("/api/v1/devices/{}", device["id"].as_str().unwrap());
    assert_eq!(core.patch(&device, json!({ "spec": { "group": id } })).await.0, 200);
    let handed = || {
        let groups = core.mock.rate_limits().unwrap().groups.into_iter();
        groups.filter(|g| g.id == id).map(|g| (g.devices, g.download_kbps, g.upload_kbps)).collect::<Vec<_>>()
    };
    assert_eq!(handed(), []);

    for kbps in [5000, 1500] {
        let (status, limited) = core.patch(&path, json!({ "spec": { "upload_limit_kbps": kbps } })).await;

        assert_eq!((status, &limited["spec"]["upload_limit_kbps"]), (200, &json!(kbps)));
        assert_eq!(handed(), [(vec!["02:00:00:00:00:01".to_string()], None, Some(kbps))]);
    }
    let (status, refusal) = core.patch(&path, json!({ "spec": { "upload_limit_kbps": 0 } })).await;
    assert_eq!((status, &refusal["code"]), (422, &json!("invalid_upload_limit")), "{refusal}");
    let (status, refusal) =
        core.patch("/api/v1/groups/untrusted", json!({ "spec": { "upload_limit_kbps": 5000 } })).await;
    assert_eq!((status, &refusal["code"]), (422, &json!("fixed_group")), "{refusal}");

    let both = json!({ "spec": { "download_limit_kbps": 20000 } });
    let (status, limited) = core.patch(&path, both).await;
    assert_eq!((status, &limited["spec"]["download_limit_kbps"]), (200, &json!(20000)));
    assert_eq!(handed(), [(vec!["02:00:00:00:00:01".to_string()], Some(20000), Some(1500))]);
    let (status, refusal) = core.patch(&path, json!({ "spec": { "download_limit_kbps": 99 } })).await;
    assert_eq!((status, &refusal["code"]), (422, &json!("invalid_download_limit")), "{refusal}");

    let none = json!({ "spec": { "download_limit_kbps": null, "upload_limit_kbps": null } });
    let (status, free) = core.patch(&path, none).await;

    assert_eq!((status, free["spec"].get("upload_limit_kbps")), (200, None));
    assert_eq!(handed(), []);
}

// ---- the lockout rules: nobody pauses the access group the device they are using is in ----

#[tokio::test]
async fn pausing_the_group_the_requests_device_is_in_is_refused_and_another_group_is_not() {
    let core = TestCore::activated().await;
    let (tablet, on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    assert_eq!(core.patch(&path, json!({ "spec": { "group": "home" } })).await.0, 200);

    assert_eq!(
        on_the_tablet.patch("/api/v1/groups/home", json!({ "spec": { "paused": true } })).await,
        (
            422,
            json!({
                "code": "cuts_your_own_access",
                "message": "The device you are using, \"tablet\", is in access group \"Home\": pausing the group \
                            would cut you off, so you can't pause it."
            })
        )
    );
    assert_eq!(core.get("/api/v1/groups/home").await.1["spec"]["paused"], false);

    let (status, visitors) =
        on_the_tablet.patch("/api/v1/groups/visitors", json!({ "spec": { "paused": true } })).await;
    assert_eq!((status, &visitors["spec"]["paused"]), (200, &json!(true)), "another group");
    let (status, home) = core.patch("/api/v1/groups/home", json!({ "spec": { "paused": true } })).await;
    assert_eq!((status, &home["spec"]["paused"]), (200, &json!(true)), "from no device");
}
