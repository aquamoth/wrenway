//! A GS1900's VLANs and ports over SNMP (Q-BRIDGE-MIB, with the family's quirks: a write shows 0.5
//! to 4 seconds later, one table row per request, a port list always whole), as an adoption sets
//! them with `public`, and as an adopted switch is kept to the plan (#259).
//!
//! **Kept to the plan** ([`configure`]): the router's own community only reads, and the VLAN and
//! port pages of its web UI were never captured, so the driver drives none of them. It reads the
//! switch with its own community first and changes nothing while it is as the plan says. Otherwise
//! it signs in to the web UI with the admin password it kept, adds a community that may write
//! through the communities' form the adoption drives (a random name, never kept), sets the VLANs
//! and ports over standard SNMP, and each port's PoE (#237) by its web UI's PoE port page: the
//! agent reads POWER-ETHERNET-MIB's `pethPsePortAdminEnable` but refuses to write it
//! (`notWritable`, firmware V2.90), so the driver only reads it back there. Then it deletes that community by its row's Delete link, and saves. A leftover one, from a
//! change cut short, is deleted the next time first.

use std::{collections::BTreeMap, future::Future, net::Ipv4Addr};

use wrenway_adoption::{
    Credentials, Failure, PortRole, PortsApplied, PortsPlan, Reach, Timing, WebPorts, http::Web, random,
};
use wrenway_snmp::{Answer, Client, Oid, Value, mib};

use crate::{LAN, memberships, number, padded, status_words, web};

/// What every community the driver adds to write with is named after: the rest is random.
const WRITER: &str = "wrenwayw";
/// How many random characters follow it: the name is as long as its add page takes.
const WRITER_RANDOM: usize = web::COMMUNITY_NAME_MAX - WRITER.len();
/// The access right `comm_access` takes for a community that may write.
const READ_WRITE: &str = "1";

/// Whether `check` holds within the time a write takes to show, asked again and again.
pub(crate) async fn read_back<F: Future<Output = bool>>(timing: Timing, mut check: impl FnMut() -> F) -> bool {
    let deadline = tokio::time::Instant::now() + timing.read_back;
    loop {
        if check().await {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(timing.poll).await;
    }
}

fn row_oids(vlan: u16) -> (Oid, Oid) {
    let row = u32::from(vlan);
    (Oid::new(mib::DOT1Q_VLAN_STATIC_ROW_STATUS).child(&[row]), Oid::new(mib::DOT1Q_VLAN_STATIC_NAME).child(&[row]))
}

fn list_oids(vlan: u16) -> [Oid; 2] {
    [mib::DOT1Q_VLAN_STATIC_EGRESS_PORTS, mib::DOT1Q_VLAN_STATIC_UNTAGGED_PORTS]
        .map(|c| Oid::new(c).child(&[u32::from(vlan)]))
}

/// A VLAN's egress and untagged lists, as read.
fn lists(answers: &[Answer]) -> Option<(Vec<u8>, Vec<u8>)> {
    match answers {
        [Answer::Value(_, Value::Bytes(e)), Answer::Value(_, Value::Bytes(u))] => Some((padded(e), padded(u))),
        _ => None,
    }
}

/// Whether the row of `vlan` is active and named `name`.
async fn named(client: &Client, vlan: u16, name: &str) -> Option<bool> {
    let (status, name_at) = row_oids(vlan);
    match client.get(&[status, name_at]).await {
        Ok(answers) => Some(matches!(
            answers.as_slice(),
            [Answer::Value(_, Value::Integer(mib::ROW_ACTIVE)), Answer::Value(_, Value::Bytes(n))] if n == name.as_bytes()
        )),
        Err(wrenway_snmp::Error::NoAnswer) => None,
        Err(_) => Some(false),
    }
}

/// Every VLAN of `vlans` made and named, one row per request, each read back before the next.
pub(crate) async fn make_vlans(
    client: &Client,
    timing: Timing,
    at: Ipv4Addr,
    vlans: &[(u16, String)],
) -> Result<(), Failure> {
    for (vlan, name) in vlans {
        if named(client, *vlan, name).await == Some(true) {
            continue;
        }
        let (status, name_at) = row_oids(*vlan);
        let exists = matches!(client.get(std::slice::from_ref(&status)).await.as_deref(), Ok([Answer::Value(..)]));
        // One row per request: made and named together.
        let mut write = vec![(name_at.clone(), Value::text(name))];
        if !exists {
            write.insert(0, (status.clone(), Value::Integer(mib::CREATE_AND_GO)));
        }
        client.set(&write).await.map_err(|e| Failure::new(format!("it refused VLAN {vlan} ({})", status_words(&e))))?;
        if !read_back(timing, || async { named(client, *vlan, name).await == Some(true) }).await {
            return Err(Failure::new(format!("VLAN {vlan} didn't show within {} seconds", timing.read_back.as_secs())));
        }
        tracing::info!("VLAN {vlan} made on the switch at {at}");
    }
    Ok(())
}

/// How each VLAN's port lists are set in one pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pass {
    /// Every port gets what its role adds, and loses nothing: a port that leaves a VLAN stays in it.
    Adding,
    /// Every port as its role says, exactly.
    Exact,
}

/// The lists of one VLAN `pass` sets, from what they are now.
fn wanted(
    egress: &[u8],
    untagged: &[u8],
    roles: &BTreeMap<u32, PortRole>,
    vlan: u16,
    pass: Pass,
) -> (Vec<u8>, Vec<u8>) {
    let (exact_egress, exact_untagged) = memberships(egress, untagged, roles, vlan);
    match pass {
        Pass::Exact => (exact_egress, exact_untagged),
        Pass::Adding => {
            // A port that stays or becomes a member is as its role says; one that leaves keeps what it has.
            let egress: Vec<u8> = egress.iter().zip(&exact_egress).map(|(now, want)| now | want).collect();
            let untagged = untagged
                .iter()
                .zip(&exact_egress)
                .zip(&exact_untagged)
                .map(|((now, member), want)| (now & !member) | want)
                .collect();
            (egress, untagged)
        }
    }
}

/// Each VLAN of `vlans` (and the LAN, last) with its ports as `pass` sets them, egress and untagged
/// together in one request, each read back before the next.
pub(crate) async fn set_ports(
    client: &Client,
    timing: Timing,
    at: Ipv4Addr,
    roles: &BTreeMap<u32, PortRole>,
    vlans: &[u16],
    pass: Pass,
) -> Result<(), Failure> {
    // The LAN last: every other VLAN's ports first, then the LAN's, which a trunk keeps.
    for vlan in vlans.iter().copied().filter(|v| *v != LAN).chain([LAN]) {
        let columns = list_oids(vlan);
        let now = client.get(&columns).await.ok().as_deref().and_then(lists);
        let Some((egress, untagged)) = now else {
            return Err(Failure::new(format!("VLAN {vlan}'s ports couldn't be read")));
        };
        let (egress_wanted, untagged_wanted) = wanted(&egress, &untagged, roles, vlan, pass);
        if (&egress_wanted, &untagged_wanted) == (&egress, &untagged) {
            continue;
        }
        // Egress and untagged together, or a port added to egress turns untagged too; each whole.
        client
            .set(&[
                (columns[0].clone(), Value::Bytes(egress_wanted.clone())),
                (columns[1].clone(), Value::Bytes(untagged_wanted.clone())),
            ])
            .await
            .map_err(|e| Failure::new(format!("it refused VLAN {vlan}'s ports ({})", status_words(&e))))?;
        let set = read_back(timing, || async {
            client.get(&columns).await.ok().as_deref().and_then(lists)
                == Some((egress_wanted.clone(), untagged_wanted.clone()))
        })
        .await;
        if !set {
            return Err(Failure::new(format!(
                "VLAN {vlan}'s ports didn't show within {} seconds",
                timing.read_back.as_secs()
            )));
        }
        tracing::info!("VLAN {vlan}'s ports set on the switch at {at}");
    }
    Ok(())
}

fn is(answers: Option<&[Answer]>, wanted: i64) -> bool {
    matches!(answers, Some([Answer::Value(_, v)]) if number(v) == Some(wanted))
}

/// Each port of `roles` on the LAN as an untagged frame's VLAN (its PVID), but a disabled one.
pub(crate) async fn set_pvids(client: &Client, timing: Timing, roles: &BTreeMap<u32, PortRole>) -> Result<(), Failure> {
    for (port, _) in roles.iter().filter(|(_, role)| **role != PortRole::Disabled) {
        let pvid = Oid::new(mib::DOT1Q_PVID).child(&[*port]);
        let lan = i64::from(LAN);
        if is(client.get(std::slice::from_ref(&pvid)).await.ok().as_deref(), lan) {
            continue;
        }
        client
            .set(&[(pvid.clone(), Value::Gauge(u32::from(LAN)))])
            .await
            .map_err(|e| Failure::new(format!("it refused port {port}'s PVID ({})", status_words(&e))))?;
        if !read_back(timing, || async { is(client.get(std::slice::from_ref(&pvid)).await.ok().as_deref(), lan) }).await
        {
            return Err(Failure::new(format!("port {port}'s PVID didn't show")));
        }
    }
    Ok(())
}

/// Each port of `roles` that is `disabled` turned off, or each that isn't turned on, where it isn't
/// so already. Its port number is its interface index, as on every GS1900.
pub(crate) async fn set_admin(
    client: &Client,
    timing: Timing,
    roles: &BTreeMap<u32, PortRole>,
    disabled: bool,
) -> Result<(), Failure> {
    let state = if disabled { mib::DOWN } else { mib::UP };
    for (port, _) in roles.iter().filter(|(_, role)| (**role == PortRole::Disabled) == disabled) {
        let admin = Oid::new(mib::IF_ADMIN_STATUS).child(&[*port]);
        if is(client.get(std::slice::from_ref(&admin)).await.ok().as_deref(), state) {
            continue;
        }
        let turn = if disabled { "off" } else { "on" };
        client
            .set(&[(admin.clone(), Value::Integer(state))])
            .await
            .map_err(|e| Failure::new(format!("it refused to turn port {port} {turn} ({})", status_words(&e))))?;
        if !read_back(timing, || async { is(client.get(std::slice::from_ref(&admin)).await.ok().as_deref(), state) })
            .await
        {
            return Err(Failure::new(format!("port {port} didn't turn {turn}")));
        }
    }
    Ok(())
}

/// Each port's PoE as the switch tells it (#237), by its number: whether it is turned on. A GS1900 has
/// one PSE group, and its index there is the port's number. `None` when it doesn't answer; empty on a
/// model without PoE.
async fn poe(client: &Client) -> Option<BTreeMap<u32, bool>> {
    let rows = match client.walk(&Oid::new(mib::PETH_PSE_PORT_ADMIN_ENABLE), 128).await {
        Ok(rows) => rows,
        Err(wrenway_snmp::Error::NoAnswer) => return None,
        Err(_) => Vec::new(),
    };
    let column = mib::PETH_PSE_PORT_ADMIN_ENABLE.len();
    Some(
        rows.iter()
            .filter_map(|(oid, value)| match oid.0.get(column..) {
                Some([1, port]) => Some((*port, number(value)? == mib::TRUE)),
                _ => None,
            })
            .collect(),
    )
}

fn poe_oid(port: u32) -> Oid {
    Oid::new(mib::PETH_PSE_PORT_ADMIN_ENABLE).child(&[1, port])
}

/// Each port with PoE whose PoE `plan` has `on` turned so, where it isn't already, by its web UI
/// ([`turn_poe`]), and read back with `client`: on first, before anything is taken away, and off
/// last.
pub(crate) async fn set_poe(
    ui: &mut web::Ui,
    at: Ipv4Addr,
    client: &Client,
    timing: Timing,
    plan: &PortsPlan,
    on: bool,
) -> Result<(), Failure> {
    let Some(now) = poe(client).await else { return Err(Failure::new("its PoE couldn't be read")) };
    let want = if on { mib::TRUE } else { mib::FALSE };
    let turn = if on { "on" } else { "off" };
    for (port, is_on) in now {
        if plan.poe_off.contains(&port) == on || is_on == on {
            continue;
        }
        turn_poe(ui, at, port, on).await?;
        let admin = poe_oid(port);
        if !read_back(timing, || async { is(client.get(std::slice::from_ref(&admin)).await.ok().as_deref(), want) })
            .await
        {
            return Err(Failure::new(format!("it didn't turn PoE {turn} on port {port}")));
        }
        tracing::info!("PoE turned {turn} on port {port}");
    }
    Ok(())
}

/// Turns PoE on or off on `port` as the owner does on its PoE port page (`cmd=773`): ticks the
/// port, presses Edit, whose script submits the list's form (`cmd=774`) without a button, and
/// applies the edit page's form (`cmd=775`) with `state` changed and every other field as the page
/// gave it. The power limit's field goes only when the limit is the owner's: the page's script
/// disables it as the page loads while the limit is by class, and a browser sends no disabled
/// field.
async fn turn_poe(ui: &mut web::Ui, at: Ipv4Addr, port: u32, on: bool) -> Result<(), Failure> {
    let number = port.to_string();
    let (page, _) = ui.page(at, 773).await?;
    let list = web::form_on(&page, 773, 774)?;
    let edit = ui
        .submit(at, 773, &list, &[("port", &number)], None)
        .await?
        .ok_or_else(|| Failure::new(format!("its web UI didn't answer the Edit of port {port}'s PoE")))?;
    let form = web::form_on(&edit, 774, 775)?;
    if form.value("portlist").as_deref() != Some(number.as_str()) {
        return Err(Failure::new(format!("its web UI's PoE edit page isn't port {port}'s")));
    }
    ui.send(at, &form, &poe_edit(&form, on)?).await?;
    Ok(())
}

/// The PoE edit page's `form` as a browser sends it to turn the port's PoE `on` or off: see
/// [`turn_poe`].
pub(crate) fn poe_edit(form: &web::Form, on: bool) -> Result<Vec<(String, String)>, Failure> {
    let mut fields = web::fill(form, 774, &[("state", if on { "1" } else { "0" })], web::pressed(form))?;
    if form.value("portLimitMode").as_deref() != Some("1") {
        fields.retain(|(name, _)| name != "portPowerLimit");
    }
    Ok(fields)
}

/// Whether the switch `client` reads is as `plan` says: every VLAN made and named, each VLAN's ports
/// and each port's PVID and state as its role says. `None` when it doesn't answer.
async fn in_step(client: &Client, plan: &PortsPlan) -> Option<bool> {
    let roles = &plan.port_roles;
    client.get(&[Oid::new(mib::SYS_NAME)]).await.ok()?;
    for (vlan, name) in &plan.vlans {
        if !named(client, *vlan, name).await? {
            return Some(false);
        }
    }
    for vlan in plan.vlans.iter().map(|(v, _)| *v).filter(|v| *v != LAN).chain([LAN]) {
        let read = match client.get(&list_oids(vlan)).await {
            Ok(answers) => lists(&answers),
            Err(wrenway_snmp::Error::NoAnswer) => return None,
            Err(_) => None,
        };
        let Some((egress, untagged)) = read else { return Some(false) };
        if memberships(&egress, &untagged, roles, vlan) != (egress, untagged) {
            return Some(false);
        }
    }
    for (port, role) in roles {
        let pvid = client.get(&[Oid::new(mib::DOT1Q_PVID).child(&[*port])]).await.ok();
        if *role != PortRole::Disabled && !is(pvid.as_deref(), i64::from(LAN)) {
            return Some(false);
        }
        let admin = client.get(&[Oid::new(mib::IF_ADMIN_STATUS).child(&[*port])]).await.ok();
        let state = if *role == PortRole::Disabled { mib::DOWN } else { mib::UP };
        if !is(admin.as_deref(), state) {
            return Some(false);
        }
    }
    if poe(client).await?.iter().any(|(port, on)| *on == plan.poe_off.contains(port)) {
        return Some(false);
    }
    Some(true)
}

/// The GS1900 at `reach` set to `plan`, as the module says: `Ok(None)` when it doesn't answer.
pub(crate) async fn configure(
    snmp_port: u16,
    web_ports: WebPorts,
    timing: Timing,
    reach: &Reach,
    creds: &Credentials,
    plan: &PortsPlan,
) -> Result<Option<PortsApplied>, Failure> {
    plan.keeps_its_way()?;
    let at = reach.at;
    let own = creds.snmp_community.as_deref().ok_or_else(|| Failure::new("the router has no SNMP community yet"))?;
    let password =
        creds.admin_password.as_deref().ok_or_else(|| Failure::new("the router kept no admin password for it"))?;
    let connect = |community: String| async move {
        Client::connect(std::net::SocketAddr::from((at, snmp_port)), &community, timing.answer)
            .await
            .map_err(|e| Failure::new(format!("its SNMP agent can't be reached: {e}")))
    };
    let reader = connect(own.to_string()).await?;
    match in_step(&reader, plan).await {
        None => return Ok(None),
        Some(true) => return Ok(Some(PortsApplied { changed: false })),
        Some(false) => {}
    }
    let mut ui = web::Ui {
        web: Web::new(web_ports, timing.answer).through(reach.connector.clone()).pinned_to(reach.pin.clone()),
    };
    match ui.login(at, password, timing.read_back).await {
        Ok(true) => {}
        Ok(false) => return Err(Failure::refused("its web UI refused the admin password the router gave it")),
        Err(why) => return Err(Failure::new(format!("its web UI didn't answer: {why}"))),
    }
    // Any left from a change cut short first: none may write but while a change is made.
    remove_writers(&mut ui, at, None).await?;
    let writer: String = format!(
        "{WRITER}{}",
        (0..WRITER_RANDOM).map(|_| char::from(ALPHABET[random::below(ALPHABET.len())])).collect::<String>()
    );
    let set = async {
        add_writer(&mut ui, at, &writer).await?;
        let client = connect(writer.clone()).await?;
        if !read_back(timing, || async { client.get(&[Oid::new(mib::SYS_NAME)]).await.is_ok() }).await {
            return Err(Failure::new("it didn't answer the community the router added to set its ports"));
        }
        let vlans: Vec<u16> = plan.vlans.iter().map(|(v, _)| *v).collect();
        let roles = &plan.port_roles;
        make_vlans(&client, timing, at, &plan.vlans).await?;
        set_admin(&client, timing, roles, false).await?;
        set_poe(&mut ui, at, &client, timing, plan, true).await?;
        set_ports(&client, timing, at, roles, &vlans, Pass::Adding).await?;
        set_pvids(&client, timing, roles).await?;
        set_ports(&client, timing, at, roles, &vlans, Pass::Exact).await?;
        set_admin(&client, timing, roles, true).await?;
        set_poe(&mut ui, at, &client, timing, plan, false).await
    }
    .await;
    let removed = remove_writers(&mut ui, at, Some((&writer, snmp_port, timing))).await;
    set?;
    removed?;
    // Saved once: a GET of it saves, so it is never asked again blindly.
    let answer = ui.get(at, 6, &[]).await?;
    ui.logout(at).await;
    match answer {
        Some(body) if !body.to_ascii_lowercase().contains("fail") && !body.contains("Error") => {
            tracing::info!("the switch at {at} has its ports as the plan says, saved");
            Ok(Some(PortsApplied { changed: true }))
        }
        Some(_) => Err(Failure::new("its web UI refused to save")),
        None => Err(Failure::new("its web UI didn't answer the save")),
    }
}

/// Letters and digits, as a community the router adds is named with.
const ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Adds the community `name`, which may write, by its communities' Add and the page that leads to.
async fn add_writer(ui: &mut web::Ui, at: Ipv4Addr, name: &str) -> Result<(), Failure> {
    let (page, _) = ui.page(at, 2572).await?;
    let add = web::form_on(&page, 2572, 2573)?;
    let page = ui
        .submit(at, 2572, &add, &[], web::pressed(&add))
        .await?
        .ok_or_else(|| Failure::new("its web UI didn't answer its communities' Add"))?;
    let form = web::form_on(&page, 2573, 2575)?;
    ui.submit(at, 2573, &form, &[("comm_name", name), ("comm_access", READ_WRITE)], web::pressed(&form)).await?;
    Ok(())
}

/// Deletes every community the driver added to write with, by its row's Delete link; with `gone`,
/// that one's name, and checks it no longer answers.
async fn remove_writers(ui: &mut web::Ui, at: Ipv4Addr, gone: Option<(&str, u16, Timing)>) -> Result<(), Failure> {
    // One at a time: a row's link is read again from the page each deletion leaves.
    for _ in 0..8 {
        let (page, token) = ui.page(at, 2572).await?;
        let Some(name) = web::communities(&page).into_iter().find(|name| name.starts_with(WRITER)) else { break };
        let link = web::delete_link(&page, &name)
            .ok_or_else(|| Failure::new("its web UI didn't list a Delete for the community the router added"))?;
        ui.follow(at, &link, &token).await?;
    }
    let (page, _) = ui.page(at, 2572).await?;
    if web::communities(&page).iter().any(|name| name.starts_with(WRITER)) {
        return Err(Failure::new("the community the router added to set its ports couldn't be removed"));
    }
    if let Some((name, snmp_port, timing)) = gone {
        let client = Client::connect(std::net::SocketAddr::from((at, snmp_port)), name, timing.answer)
            .await
            .map_err(|e| Failure::new(format!("its SNMP agent can't be reached: {e}")))?;
        if !read_back(timing, || async { client.get(&[Oid::new(mib::SYS_NAME)]).await.is_err() }).await {
            return Err(Failure::new("it still answers the community the router added to set its ports"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adding_pass_gives_each_port_what_its_role_adds_and_takes_nothing_away() {
        // Port 1 leaves VLAN 10 (a trunk no more), port 2 joins it as a trunk.
        let roles = BTreeMap::from([(1, PortRole::Untagged), (2, PortRole::Trunk)]);
        let (egress, untagged) = (vec![0x80], vec![0x00]);
        let (e, u) = wanted(&egress, &untagged, &roles, 10, Pass::Adding);
        assert_eq!((e[0], u[0]), (0xC0, 0x00), "port 1 stays, port 2 joins tagged");
        let (e, u) = wanted(&e, &u, &roles, 10, Pass::Exact);
        assert_eq!((e[0], u[0]), (0x40, 0x00), "then port 1 leaves");
    }
}
