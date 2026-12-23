//! A GS1900's VLANs and ports over SNMP (Q-BRIDGE-MIB, with the family's quirks: a write shows 0.5
//! to 4 seconds later, one table row per request, a port list always whole), as an adoption sets
//! them with `public`, and as an adopted switch is kept to the plan (#259).
//!
//! **Kept to the plan** ([`configure`]): the router's own community only reads, and the VLAN and
//! port pages of its web UI were never captured, so the driver drives none of them. It reads the
//! switch once with its own community first (batched SNMP GETs) to see what differs, and changes
//! nothing while it is as the plan says. Otherwise it signs in to the web UI with the admin
//! password it kept (reusing its TLS session across requests), removes any leftover write
//! community from a change cut short, and:
//! - when only PoE differs (#237), skips adding a write community altogether, sets each changed
//!   port's PoE through its web UI's PoE port page (`cmd=773` -> `774` -> `775`) and reads it back
//!   over the router's read-only community (the agent reads POWER-ETHERNET-MIB's
//!   `pethPsePortAdminEnable` but refuses to write it, `notWritable`, firmware V2.90);
//! - when VLANs or ports differ, adds a temporary read-write community through the communities'
//!   form already read (a random name, never kept), sets only the VLANs, ports, PVIDs and admin
//!   states that differ over standard SNMP (and any PoE changes through the web UI), then deletes
//!   that community by its row's Delete link and confirms it no longer answers SNMP.
//!
//! Finally it saves once (`GET cmd=6`) and signs out.

use std::{
    collections::BTreeMap,
    future::Future,
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_adoption::{
    Credentials, Failure, PortRole, PortsApplied, PortsPlan, Reach, Timing, WebPorts, http::Web, random,
};
use wrenway_snmp::{Answer, Client, Oid, Value, mib};

use crate::{LAN, SNMP_WAIT, memberships, number, padded, status_words, web};

/// What every community the driver adds to write with is named after: the rest is random.
const WRITER: &str = "wrenwayw";
/// How many random characters follow it: the name is as long as its add page takes.
const WRITER_RANDOM: usize = web::COMMUNITY_NAME_MAX - WRITER.len();
/// The access right `comm_access` takes for a community that may write.
const READ_WRITE: &str = "1";
/// Short SNMP timeout when probing whether a temporary write community has appeared or disappeared,
/// so a dropped packet doesn't stall for `timing.answer`.
const PROBE_WAIT: Duration = Duration::from_millis(250);
/// Maximum wait between read-back polls while keeping an adopted switch to the plan.
const FOLLOW_POLL: Duration = Duration::from_millis(100);
/// Max scalar OIDs per batched SNMP GET (small enough for any embedded agent and UDP MTU).
const SCALAR_BATCH: usize = 16;
/// Max port-list OIDs per batched SNMP GET (2 VLANs × 2 lists × 128 octets ≈ 560 bytes).
const LIST_BATCH: usize = 4;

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

/// Reads `oids` in chunks of at most `chunk` per SNMP GET, falling back to single-OID GETs if an
/// agent refuses a batched PDU. `None` when the agent gives no answer or can't be reached.
async fn get_batched(client: &Client, oids: &[Oid], chunk: usize) -> Option<Vec<Option<Answer>>> {
    let mut out = Vec::with_capacity(oids.len());
    for part in oids.chunks(chunk.max(1)) {
        match client.get(part).await {
            Ok(answers) => out.extend(answers.into_iter().map(Some)),
            Err(wrenway_snmp::Error::NoAnswer | wrenway_snmp::Error::Io(_)) => return None,
            Err(_) if part.len() > 1 => {
                for oid in part {
                    match client.get(std::slice::from_ref(oid)).await {
                        Ok(mut answers) => out.push(answers.pop()),
                        Err(wrenway_snmp::Error::NoAnswer | wrenway_snmp::Error::Io(_)) => return None,
                        Err(_) => out.push(None),
                    }
                }
            }
            Err(_) => out.extend(std::iter::repeat_n(None, part.len())),
        }
    }
    Some(out)
}

/// Creates or renames one static VLAN and reads it back until active and named.
async fn make_one_vlan(
    client: &Client,
    timing: Timing,
    at: Ipv4Addr,
    vlan: u16,
    name: &str,
    exists: bool,
) -> Result<(), Failure> {
    let (status, name_at) = row_oids(vlan);
    // One row per request: made and named together.
    let mut write = vec![(name_at, Value::text(name))];
    if !exists {
        write.insert(0, (status, Value::Integer(mib::CREATE_AND_GO)));
    }
    client.set(&write).await.map_err(|e| Failure::new(format!("it refused VLAN {vlan} ({})", status_words(&e))))?;
    if !read_back(timing, || async { named(client, vlan, name).await == Some(true) }).await {
        return Err(Failure::new(format!("VLAN {vlan} didn't show within {} seconds", timing.read_back.as_secs())));
    }
    tracing::info!("VLAN {vlan} made on the switch at {at}");
    Ok(())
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
        let (status, _) = row_oids(*vlan);
        let exists = matches!(client.get(std::slice::from_ref(&status)).await.as_deref(), Ok([Answer::Value(..)]));
        make_one_vlan(client, timing, at, *vlan, name, exists).await?;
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

/// Cached `(egress, untagged)` port lists per VLAN ID.
type VlanLists = BTreeMap<u16, (Vec<u8>, Vec<u8>)>;

/// Each VLAN of `vlans` (and the LAN, last) with its ports as `pass` sets them, egress and untagged
/// together in one request, each read back before the next. When `cached` holds a VLAN's current
/// lists, they are used without re-reading and updated after each write.
async fn set_ports_cached(
    client: &Client,
    timing: Timing,
    at: Ipv4Addr,
    roles: &BTreeMap<u32, PortRole>,
    vlans: &[u16],
    pass: Pass,
    mut cached: Option<&mut VlanLists>,
) -> Result<(), Failure> {
    // The LAN last: every other VLAN's ports first, then the LAN's, which a trunk keeps.
    for vlan in vlans.iter().copied().filter(|v| *v != LAN).chain([LAN]) {
        let columns = list_oids(vlan);
        let (egress, untagged) = match cached.as_deref().and_then(|m| m.get(&vlan)).cloned() {
            Some(pair) => pair,
            None => {
                let now = client.get(&columns).await.ok().as_deref().and_then(lists);
                let Some(pair) = now else {
                    return Err(Failure::new(format!("VLAN {vlan}'s ports couldn't be read")));
                };
                if let Some(map) = cached.as_deref_mut() {
                    map.insert(vlan, pair.clone());
                }
                pair
            }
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
        if let Some(map) = cached.as_deref_mut() {
            map.insert(vlan, (egress_wanted, untagged_wanted));
        }
        tracing::info!("VLAN {vlan}'s ports set on the switch at {at}");
    }
    Ok(())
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
    set_ports_cached(client, timing, at, roles, vlans, pass, None).await
}

fn is(answers: Option<&[Answer]>, wanted: i64) -> bool {
    matches!(answers, Some([Answer::Value(_, v)]) if number(v) == Some(wanted))
}

fn answer_is(answer: Option<&Answer>, wanted: i64) -> bool {
    matches!(answer, Some(Answer::Value(_, v)) if number(v) == Some(wanted))
}

/// Sets PVID to `LAN` on each port in `ports` and reads each back.
async fn set_pvid_ports(client: &Client, timing: Timing, ports: &[u32]) -> Result<(), Failure> {
    let lan = i64::from(LAN);
    for &port in ports {
        let pvid = Oid::new(mib::DOT1Q_PVID).child(&[port]);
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

/// Each port of `roles` on the LAN as an untagged frame's VLAN (its PVID), but a disabled one.
pub(crate) async fn set_pvids(client: &Client, timing: Timing, roles: &BTreeMap<u32, PortRole>) -> Result<(), Failure> {
    let lan = i64::from(LAN);
    for (port, _) in roles.iter().filter(|(_, role)| **role != PortRole::Disabled) {
        let pvid = Oid::new(mib::DOT1Q_PVID).child(&[*port]);
        if is(client.get(std::slice::from_ref(&pvid)).await.ok().as_deref(), lan) {
            continue;
        }
        set_pvid_ports(client, timing, &[*port]).await?;
    }
    Ok(())
}

/// Sets `ifAdminStatus` on each port in `ports` to `disabled` (down or up) and reads each back.
async fn set_admin_ports(client: &Client, timing: Timing, ports: &[u32], disabled: bool) -> Result<(), Failure> {
    let state = if disabled { mib::DOWN } else { mib::UP };
    let turn = if disabled { "off" } else { "on" };
    for &port in ports {
        let admin = Oid::new(mib::IF_ADMIN_STATUS).child(&[port]);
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
        set_admin_ports(client, timing, &[*port], disabled).await?;
    }
    Ok(())
}

/// Each port's PoE as the switch tells it (#237), by its number: whether it is turned on. A GS1900 has
/// one PSE group, and its index there is the port's number. `None` when it doesn't answer; empty on a
/// model without PoE.
async fn poe(client: &Client) -> Option<BTreeMap<u32, bool>> {
    let rows = match client.walk(&Oid::new(mib::PETH_PSE_PORT_ADMIN_ENABLE), 128).await {
        Ok(rows) => rows,
        Err(wrenway_snmp::Error::NoAnswer | wrenway_snmp::Error::Io(_)) => return None,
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

/// Turns PoE `on` (or off) for each port in `ports` by its web UI ([`turn_poe`]), and reads each
/// back over `reader` (which may be the router's read-only community).
async fn set_poe_ports(
    ui: &mut web::Ui,
    at: Ipv4Addr,
    reader: &Client,
    timing: Timing,
    ports: &[u32],
    on: bool,
) -> Result<(), Failure> {
    let want = if on { mib::TRUE } else { mib::FALSE };
    let turn = if on { "on" } else { "off" };
    for &port in ports {
        turn_poe(ui, at, port, on).await?;
        let admin = poe_oid(port);
        if !read_back(timing, || async { is(reader.get(std::slice::from_ref(&admin)).await.ok().as_deref(), want) })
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

/// What the switch currently holds relative to `plan`, read once over the router's read-only
/// community.
struct SwitchState {
    /// Planned VLANs not yet active with the planned name: `(vlan, name, row_exists)`.
    missing_vlans: Vec<(u16, String, bool)>,
    /// Current `(egress, untagged)` lists for each existing VLAN in the plan + LAN.
    vlan_lists: VlanLists,
    /// Non-disabled ports whose PVID isn't `LAN`.
    wrong_pvids: Vec<u32>,
    /// Non-disabled ports whose `ifAdminStatus` isn't `UP`.
    enable_admin: Vec<u32>,
    /// Disabled ports whose `ifAdminStatus` isn't `DOWN`.
    disable_admin: Vec<u32>,
    /// PoE ports currently off that the plan wants on.
    poe_on: Vec<u32>,
    /// PoE ports currently on that the plan wants off.
    poe_off: Vec<u32>,
}

impl SwitchState {
    fn vlans_differ(&self, plan: &PortsPlan) -> bool {
        plan.vlans.iter().map(|(v, _)| *v).filter(|v| *v != LAN).chain([LAN]).any(|vlan| {
            let Some((egress, untagged)) = self.vlan_lists.get(&vlan) else {
                return true;
            };
            memberships(egress, untagged, &plan.port_roles, vlan) != (egress.clone(), untagged.clone())
        })
    }

    fn needs_snmp(&self, plan: &PortsPlan) -> bool {
        !self.missing_vlans.is_empty()
            || !self.wrong_pvids.is_empty()
            || !self.enable_admin.is_empty()
            || !self.disable_admin.is_empty()
            || self.vlans_differ(plan)
    }

    fn needs_poe(&self) -> bool {
        !self.poe_on.is_empty() || !self.poe_off.is_empty()
    }
}

/// Reads everything [`configure`] checks against `plan` in one batched pass over `client`.
/// `None` when the switch doesn't answer SNMP.
async fn read_state(client: &Client, plan: &PortsPlan) -> Option<SwitchState> {
    // Verify the switch answers, and read all planned VLAN statuses and names in one batch.
    let mut header_oids = vec![Oid::new(mib::SYS_NAME)];
    for (vlan, _) in &plan.vlans {
        let (status, name_at) = row_oids(*vlan);
        header_oids.push(status);
        header_oids.push(name_at);
    }
    let header_answers = get_batched(client, &header_oids, SCALAR_BATCH).await?;
    let mut missing_vlans = Vec::new();
    for (i, (vlan, wanted_name)) in plan.vlans.iter().enumerate() {
        let status = header_answers.get(1 + i * 2).and_then(Option::as_ref);
        let name = header_answers.get(2 + i * 2).and_then(Option::as_ref);
        let active_and_named = matches!(
            (status, name),
            (Some(Answer::Value(_, Value::Integer(mib::ROW_ACTIVE))), Some(Answer::Value(_, Value::Bytes(n))))
                if n == wanted_name.as_bytes()
        );
        if !active_and_named {
            let exists = matches!(status, Some(Answer::Value(..)));
            missing_vlans.push((*vlan, wanted_name.clone(), exists));
        }
    }

    // Read egress/untagged lists for every planned VLAN (plus LAN) that already exists.
    let all_vlans: Vec<u16> = plan.vlans.iter().map(|(v, _)| *v).filter(|v| *v != LAN).chain([LAN]).collect();
    let readable_vlans: Vec<u16> =
        all_vlans.iter().copied().filter(|v| !missing_vlans.iter().any(|(mv, _, exists)| mv == v && !exists)).collect();
    let list_oid_vec: Vec<Oid> = readable_vlans.iter().flat_map(|v| list_oids(*v)).collect();
    let list_answers = get_batched(client, &list_oid_vec, LIST_BATCH).await?;
    let mut vlan_lists = BTreeMap::new();
    for (i, &vlan) in readable_vlans.iter().enumerate() {
        if let (Some(e), Some(u)) =
            (list_answers.get(i * 2).and_then(Option::as_ref), list_answers.get(i * 2 + 1).and_then(Option::as_ref))
            && let Some(pair) = lists(&[e.clone(), u.clone()])
        {
            vlan_lists.insert(vlan, pair);
        }
    }

    // Read every port's ifAdminStatus (and dot1qPvid for non-disabled ports) in batched GETs.
    let mut port_oids = Vec::with_capacity(plan.port_roles.len() * 2);
    let mut port_meta: Vec<(u32, PortRole, usize, Option<usize>)> = Vec::with_capacity(plan.port_roles.len());
    for (&port, &role) in &plan.port_roles {
        let admin_idx = port_oids.len();
        port_oids.push(Oid::new(mib::IF_ADMIN_STATUS).child(&[port]));
        let pvid_idx = if role != PortRole::Disabled {
            let idx = port_oids.len();
            port_oids.push(Oid::new(mib::DOT1Q_PVID).child(&[port]));
            Some(idx)
        } else {
            None
        };
        port_meta.push((port, role, admin_idx, pvid_idx));
    }
    let port_answers = get_batched(client, &port_oids, SCALAR_BATCH).await?;
    let mut wrong_pvids = Vec::new();
    let mut enable_admin = Vec::new();
    let mut disable_admin = Vec::new();
    for (port, role, admin_idx, pvid_idx) in port_meta {
        let admin_ans = port_answers.get(admin_idx).and_then(Option::as_ref);
        if role == PortRole::Disabled {
            if !answer_is(admin_ans, mib::DOWN) {
                disable_admin.push(port);
            }
        } else {
            if !answer_is(admin_ans, mib::UP) {
                enable_admin.push(port);
            }
            if let Some(idx) = pvid_idx {
                let pvid_ans = port_answers.get(idx).and_then(Option::as_ref);
                if !answer_is(pvid_ans, i64::from(LAN)) {
                    wrong_pvids.push(port);
                }
            }
        }
    }

    // Read PoE admin states.
    let poe_now = poe(client).await?;
    let mut poe_on = Vec::new();
    let mut poe_off = Vec::new();
    for (port, is_on) in poe_now {
        let want_on = !plan.poe_off.contains(&port);
        if want_on && !is_on {
            poe_on.push(port);
        } else if !want_on && is_on {
            poe_off.push(port);
        }
    }

    Some(SwitchState { missing_vlans, vlan_lists, wrong_pvids, enable_admin, disable_admin, poe_on, poe_off })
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
    let started = Instant::now();
    plan.keeps_its_way()?;
    let at = reach.at;
    let own = creds.snmp_community.as_deref().ok_or_else(|| Failure::new("the router has no SNMP community yet"))?;
    let password =
        creds.admin_password.as_deref().ok_or_else(|| Failure::new("the router kept no admin password for it"))?;
    let snmp_wait = timing.answer.min(SNMP_WAIT);
    let follow_timing = Timing { poll: timing.poll.min(FOLLOW_POLL), ..timing };
    let connect = |community: String, wait: Duration| async move {
        Client::connect(std::net::SocketAddr::from((at, snmp_port)), &community, wait)
            .await
            .map_err(|e| Failure::new(format!("its SNMP agent can't be reached: {e}")))
    };
    let reader = connect(own.to_string(), snmp_wait).await?;
    let Some(mut state) = read_state(&reader, plan).await else {
        return Ok(None);
    };
    let t_read = started.elapsed();
    let needs_snmp = state.needs_snmp(plan);
    let needs_poe = state.needs_poe();
    if !needs_snmp && !needs_poe {
        return Ok(Some(PortsApplied { changed: false }));
    }

    let mut ui = web::Ui {
        web: Web::https_only(web_ports, timing.answer).through(reach.connector.clone()).pinned_to(reach.pin.clone()),
    };
    match ui.login(at, password, timing.read_back).await {
        Ok(true) => {}
        Ok(false) => return Err(Failure::refused("its web UI refused the admin password the router gave it")),
        Err(why) => return Err(Failure::new(format!("its web UI didn't answer: {why}"))),
    }
    let t_login = started.elapsed();

    // Any left from a change cut short first: none may write but while a change is made.
    let communities_page = remove_writers(&mut ui, at, None, None).await?;
    let t_clean = started.elapsed();

    if !needs_snmp {
        // PoE-only change: no write community is needed; read back over the read-only community.
        let set = async {
            set_poe_ports(&mut ui, at, &reader, follow_timing, &state.poe_on, true).await?;
            set_poe_ports(&mut ui, at, &reader, follow_timing, &state.poe_off, false).await
        }
        .await;
        if let Err(e) = set {
            ui.logout(at).await;
            return Err(e);
        }
    } else {
        let writer: String = format!(
            "{WRITER}{}",
            (0..WRITER_RANDOM).map(|_| char::from(ALPHABET[random::below(ALPHABET.len())])).collect::<String>()
        );
        let mut after_add: Option<(String, String)> = None;
        let set = async {
            after_add = add_writer(&mut ui, at, &communities_page, &writer).await?;
            let probe = connect(writer.clone(), timing.answer.min(PROBE_WAIT)).await?;
            if !read_back(follow_timing, || async { probe.get(&[Oid::new(mib::SYS_NAME)]).await.is_ok() }).await {
                return Err(Failure::new("it didn't answer the community the router added to set its ports"));
            }
            let client = connect(writer.clone(), snmp_wait).await?;
            let vlans: Vec<u16> = plan.vlans.iter().map(|(v, _)| *v).collect();
            let roles = &plan.port_roles;
            for (vlan, name, exists) in &state.missing_vlans {
                make_one_vlan(&client, follow_timing, at, *vlan, name, *exists).await?;
                // Re-read this VLAN's port lists after creation/rename.
                state.vlan_lists.remove(vlan);
            }
            set_admin_ports(&client, follow_timing, &state.enable_admin, false).await?;
            if !state.poe_on.is_empty() {
                after_add = None;
                set_poe_ports(&mut ui, at, &reader, follow_timing, &state.poe_on, true).await?;
            }
            set_ports_cached(&client, follow_timing, at, roles, &vlans, Pass::Adding, Some(&mut state.vlan_lists))
                .await?;
            set_pvid_ports(&client, follow_timing, &state.wrong_pvids).await?;
            set_ports_cached(&client, follow_timing, at, roles, &vlans, Pass::Exact, Some(&mut state.vlan_lists))
                .await?;
            set_admin_ports(&client, follow_timing, &state.disable_admin, true).await?;
            if !state.poe_off.is_empty() {
                after_add = None;
                set_poe_ports(&mut ui, at, &reader, follow_timing, &state.poe_off, false).await?;
            }
            Ok(())
        }
        .await;
        let initial = if set.is_ok() { after_add } else { None };
        let removed = remove_writers(&mut ui, at, initial, Some((&writer, &reader, snmp_port, follow_timing))).await;
        if let Err(e) = set {
            ui.logout(at).await;
            return Err(e);
        }
        if let Err(e) = removed {
            ui.logout(at).await;
            return Err(e);
        }
    }
    let t_applied = started.elapsed();

    // Saved once: a GET of it saves, so it is never asked again blindly.
    let answer = ui.get(at, 6, &[]).await?;
    let t_saved = started.elapsed();
    ui.logout(at).await;
    let t_done = started.elapsed();
    tracing::debug!(
        "GS1900 at {at} timing (needs_snmp={needs_snmp}, needs_poe={needs_poe}): read={:.2}s login={:.2}s clean={:.2}s apply={:.2}s save={:.2}s logout={:.2}s total={:.2}s",
        t_read.as_secs_f64(),
        (t_login - t_read).as_secs_f64(),
        (t_clean - t_login).as_secs_f64(),
        (t_applied - t_clean).as_secs_f64(),
        (t_saved - t_applied).as_secs_f64(),
        (t_done - t_saved).as_secs_f64(),
        t_done.as_secs_f64(),
    );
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

/// Extracts the communities page and its token when `body` already is `cmd=2572`.
fn communities_page(body: Option<String>) -> Option<(String, String)> {
    let body = body?;
    if web::form_on(&body, 2572, 2573).is_ok()
        && let Some(token) = web::field_value(&body, "XSSID")
    {
        return Some((body, token));
    }
    None
}

/// Adds the community `name`, which may write, by the communities page's Add form (`cmd=2572`) and
/// the add page (`cmd=2573`) it leads to. Returns the refreshed `cmd=2572` page and token if the
/// switch answered with it directly.
async fn add_writer(
    ui: &mut web::Ui,
    at: Ipv4Addr,
    communities: &str,
    name: &str,
) -> Result<Option<(String, String)>, Failure> {
    let add = web::form_on(communities, 2572, 2573)?;
    let page = ui
        .submit(at, 2572, &add, &[], web::pressed(&add))
        .await?
        .ok_or_else(|| Failure::new("its web UI didn't answer its communities' Add"))?;
    let form = web::form_on(&page, 2573, 2575)?;
    let after =
        ui.submit(at, 2573, &form, &[("comm_name", name), ("comm_access", READ_WRITE)], web::pressed(&form)).await?;
    Ok(communities_page(after))
}

/// Deletes every community the driver added to write with, by its row's Delete link, starting from
/// `initial` when the caller already holds a fresh `cmd=2572` page and token. Returns the clean
/// `cmd=2572` page. With `gone`, confirms that community no longer answers SNMP while the switch
/// still answers `reader`.
async fn remove_writers(
    ui: &mut web::Ui,
    at: Ipv4Addr,
    initial: Option<(String, String)>,
    gone: Option<(&str, &Client, u16, Timing)>,
) -> Result<String, Failure> {
    let (mut page, mut token) = match initial {
        Some(pair) => pair,
        None => ui.page(at, 2572).await?,
    };
    // One at a time: a row's link is read again from the page each deletion leaves.
    for _ in 0..8 {
        let Some(name) = web::communities(&page).into_iter().find(|name| name.starts_with(WRITER)) else { break };
        let link = web::delete_link(&page, &name)
            .ok_or_else(|| Failure::new("its web UI didn't list a Delete for the community the router added"))?;
        let after = ui.follow(at, &link, &token).await?;
        (page, token) = match communities_page(after) {
            Some(pair) => pair,
            None => ui.page(at, 2572).await?,
        };
    }
    if web::communities(&page).iter().any(|name| name.starts_with(WRITER)) {
        return Err(Failure::new("the community the router added to set its ports couldn't be removed"));
    }
    if let Some((name, reader, snmp_port, timing)) = gone {
        let client = Client::connect(std::net::SocketAddr::from((at, snmp_port)), name, timing.answer.min(PROBE_WAIT))
            .await
            .map_err(|e| Failure::new(format!("its SNMP agent can't be reached: {e}")))?;
        let dead = read_back(timing, || async {
            if client.get(&[Oid::new(mib::SYS_NAME)]).await.is_ok() {
                return false;
            }
            reader.get(&[Oid::new(mib::SYS_NAME)]).await.is_ok()
        })
        .await;
        if !dead {
            return Err(Failure::new("it still answers the community the router added to set its ports"));
        }
    }
    Ok(page)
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
