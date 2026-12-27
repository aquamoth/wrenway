use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{
    Done, LanSubnet, MAX_NAME, checked_name,
    icons::{changed_icon, icon_done},
};
use crate::refusal::Refusal;

/// An access group's id: a short, stable string of the appliance's own. The built-in groups are
/// `home`, `visitors`, `untrusted` and `black_hole`; a group the owner created is a number, `1`,
/// `2`, … in the order they were made, never used again once its group is deleted.
//
// (A `//` comment, so it stays out of the OpenAPI document.) It is a string, not a fixed list,
// because owners create access groups of their own, with ids of their own. A device points at its
// access group by this id (`DeviceSpec::group`), so renaming a group never touches its devices.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "untrusted")]
pub struct GroupId(pub String);

impl std::fmt::Display for GroupId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl GroupId {
    /// Home: the first access group, with management access. The name is a placeholder that the
    /// owner may change; the id stays.
    pub fn home() -> Self {
        GroupId("home".into())
    }

    /// Visitors: guests' devices, with good internet, kept apart from the home's own.
    pub fn visitors() -> Self {
        GroupId("visitors".into())
    }

    /// Untrusted: where a device lands when the appliance doesn't recognise it.
    pub fn untrusted() -> Self {
        GroupId("untrusted".into())
    }

    /// The Black hole: devices that must stay off the network for good.
    pub fn black_hole() -> Self {
        GroupId("black_hole".into())
    }

    /// The setup group: where every device is until Activate, but the one driving setup. It exists
    /// only in what the HAL is handed (see `derive::reachability`): it is no group of
    /// [`GroupId::built_in`], nobody can place a device in it, and it is gone from Activate on.
    pub fn setup() -> Self {
        GroupId("setup".into())
    }

    /// The recovery group: from Activate on, the one device the recovery admits while it is alone
    /// with the box soon after boot ([`crate::recovery`]), when its own group wouldn't let it reach
    /// the management. It reaches the management and nothing else. Like the setup group it exists
    /// only in what the HAL is handed (see `derive::reachability`), and nobody can place a device in
    /// it.
    pub fn recovery() -> Self {
        GroupId("recovery".into())
    }

    /// The Infrastructure network, as the HAL is handed it: the switches and access points the owner
    /// trusted, with a subnet and a VLAN of their own ([`crate::state::State::infrastructure_network`]).
    /// It is no access group: no group of [`GroupId::built_in`], and nobody can place a device in
    /// it. Like the setup group it exists only in what the HAL is handed (see `derive::reachability`).
    pub fn infrastructure() -> Self {
        GroupId("infrastructure".into())
    }

    /// The access groups every appliance has from the start, in the order they are offered. The
    /// groups owners create join them ([`crate::state::State::group_ids`]).
    pub fn built_in() -> [GroupId; 4] {
        [GroupId::home(), GroupId::visitors(), GroupId::untrusted(), GroupId::black_hole()]
    }

    /// Whether every appliance has this group from the start. A built-in group can't be deleted.
    pub fn is_built_in(&self) -> bool {
        GroupId::built_in().contains(self)
    }

    /// The id of the `n`th access group an owner created: `1`, `2`, …
    pub fn own(n: u32) -> Self {
        GroupId(n.to_string())
    }

    /// Which access group an owner created this id names, by the order they were made: `Some(2)`
    /// for `2`; `None` for a built-in group's id, and for any id that isn't such a number. Only
    /// digits make one, so it never meets an id of the appliance's own (`home`, `setup`, …).
    pub fn own_number(&self) -> Option<u32> {
        let digits = !self.0.is_empty() && self.0.bytes().all(|b| b.is_ascii_digit()) && !self.0.starts_with('0');
        digits.then(|| self.0.parse().ok()).flatten()
    }

    /// Whether this is the id of an access group an owner created ([`GroupId::own`]): one that can be
    /// deleted, with a household group's rules.
    pub fn is_own(&self) -> bool {
        self.own_number().is_some()
    }

    /// Whether this group's name is the appliance's own: Visitors and Untrusted, which `CONTEXT.md`
    /// says can't be deleted or renamed. The other built-in groups, Home and the Black hole, can't be
    /// deleted, but their names can change.
    pub fn is_fixed(&self) -> bool {
        matches!(self.0.as_str(), "visitors" | "untrusted")
    }

    /// The spec of a built-in group that nobody changed; `None` for any other id.
    ///
    /// What each may connect to until someone changes it (#454):
    ///
    /// - **Home** may connect to every other group (one an owner creates joins them as it is made,
    ///   `Operation::CreateGroup`), the internet and the appliance's management.
    /// - **Visitors** and **Untrusted** reach the internet only. (Untrusted's throttle is
    ///   [`GroupId::rate_limit`]; the logging of its DNS lookups is the DNS area, which comes later.)
    /// - **The Black hole** reaches nothing, whatever anyone asks.
    pub fn default_spec(&self) -> Option<GroupSpec> {
        let name = match self.0.as_str() {
            "home" => "Home",
            "visitors" => "Visitors",
            "untrusted" => "Untrusted",
            "black_hole" => "Black hole",
            _ => return None,
        };
        let home = *self == GroupId::home();
        let reaches = if home { [GroupId::visitors(), GroupId::untrusted()].into() } else { BTreeSet::new() };
        Some(GroupSpec {
            name: name.into(),
            management: home,
            internet: *self != GroupId::black_hole(),
            reaches,
            ..GroupSpec::household()
        })
    }

    /// Whether this group's devices may open connections to each other: Home's and those of a group an
    /// owner created. Visitors and untrusted devices are kept apart wherever their traffic passes the
    /// box; on a switch or an access point they share, they reach each other whatever it says, so
    /// nobody can change this. Every group's own cell in the web UI's grid is locked (#454).
    pub fn reaches_itself(&self) -> bool {
        *self == GroupId::home() || self.is_own()
    }

    /// The appliance's own limit on how fast each of this group's devices may use the internet once the
    /// appliance is activated; `None` when it has none. (The owner may limit any other group:
    /// [`GroupSpec::download_limit_kbps`] and [`GroupSpec::upload_limit_kbps`].)
    ///
    /// Only Untrusted has one: a device the appliance doesn't recognise keeps a throttled internet
    /// connection (`CONTEXT.md`), slow enough that nobody leaves a device there for long, and fast
    /// enough for it to show what it does. Moving the device to another group lifts the throttle.
    pub fn rate_limit(&self) -> Option<RateLimit> {
        match self.0.as_str() {
            "untrusted" => Some(RateLimit { download_kbps: 1000, upload_kbps: 1000 }),
            _ => None,
        }
    }
}

/// What people set for an access group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct GroupSpec {
    /// The name people know it by.
    #[schema(example = "Home")]
    pub name: String,
    /// Whether it is paused: all network access of its devices is stopped, the appliance's
    /// management included, whatever its schedules say, until someone resumes it. Its devices stay
    /// in it.
    // Saved documents from before pauses existed have no such field: they read as not paused.
    #[serde(default)]
    #[schema(required)]
    pub paused: bool,
    /// Management access: whether its devices may reach the appliance's management (the web UI,
    /// the API), and the switches and access points. Only Home has it from the start; the Black hole
    /// never does, and some group always does.
    pub management: bool,
    /// Whether its devices may reach the internet. Every group's may from the start but the Black
    /// hole's, which never do.
    pub internet: bool,
    /// The other access groups whose devices its devices may open connections to, by id. It works one
    /// way: answers always come back, but a group named here opens connections to this one only when
    /// its own `reaches` names it. Its own id is never here, nor the Black hole's, which nobody
    /// reaches. From the start Home may connect to every group, one made later included, and no other
    /// group to any.
    #[schema(value_type = Vec<String>, example = json!(["visitors", "untrusted"]))]
    pub reaches: BTreeSet<GroupId>,
    /// Its group subnet, technical: the subnet the appliance's DHCP server hands its devices
    /// addresses from, by their hardware address, from Activate on, with the appliance on its first
    /// address. The appliance picks it by itself, as it picks the LAN subnet: a random
    /// `192.168.x.0/24`, apart from the LAN subnet and every other group's. People may change it, to fit
    /// a network already set up. Left out until it has one.
    // Saved as text, as clients see it. Saved documents from before group subnets have none: the
    // appliance picks one for each group (`group_addressing`).
    #[serde(default, skip_serializing_if = "Option::is_none", with = "super::lan::as_text")]
    #[schema(value_type = Option<String>, example = "192.168.42.0/24")]
    pub subnet: Option<LanSubnet>,
    /// Its group VLAN's ID, technical: the VLAN that carries its devices behind a reported or
    /// adopted switch or access point. The appliance picks it by itself: 10, 20, 30 and on, in the
    /// order the groups came, never 1 (the LAN subnet's, untagged). People may change it, to fit a
    /// switch already set up. Left out until it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = 10)]
    pub vlan: Option<u16>,
    /// The icon it shows, by name: `tabler:` and the name of one of Tabler Icons' outline icons, such
    /// as `tabler:luggage`, or `upload:` and the hash of an image uploaded to `POST /icons`. Left out,
    /// the web UI shows its built-in look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = "tabler:luggage")]
    pub icon: Option<String>,
    /// Whether the appliance counts which sites its devices use, and for how long (`GET
    /// /groups/{id}/sites`). Off until someone turns it on.
    // Saved documents from before sites were counted have no such field: they read as off.
    #[serde(default)]
    #[schema(required)]
    pub count_sites: bool,
    /// The most each of its devices may receive from the internet, in kilobits per second. Left out
    /// while that isn't limited, as it is until someone limits it. It limits neither what a device sends
    /// nor what it receives from other devices at home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = 20000)]
    pub download_limit_kbps: Option<u32>,
    /// The most each of its devices may send to the internet, in kilobits per second. Left out while
    /// that isn't limited, as it is until someone limits it. It limits neither what a device receives
    /// nor what it sends to other devices at home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = 5000)]
    pub upload_limit_kbps: Option<u32>,
}

impl GroupSpec {
    /// A household group's spec with nothing set for it yet, not even its name: the internet, no
    /// management access, and no other group.
    fn household() -> GroupSpec {
        GroupSpec {
            name: String::new(),
            paused: false,
            management: false,
            internet: true,
            reaches: BTreeSet::new(),
            subnet: None,
            vlan: None,
            icon: None,
            count_sites: false,
            download_limit_kbps: None,
            upload_limit_kbps: None,
        }
    }
}

/// The access groups as a saved state document holds them. A document saved before management
/// access could be changed has no `management` in a group's spec: each such group reads with the
/// management access it had then, its own default, so that Home keeps it and nobody else gains it. One
/// saved before the owner chose which groups connect to which (#454) has neither `internet` nor
/// `reaches`: each group reads with its defaults, Home's naming the groups the owner had made.
pub(super) fn saved_groups<'de, D: serde::Deserializer<'de>>(
    saved: D,
) -> Result<std::collections::BTreeMap<GroupId, GroupSpec>, D::Error> {
    #[derive(Deserialize)]
    struct Saved {
        name: String,
        #[serde(default)]
        paused: bool,
        management: Option<bool>,
        internet: Option<bool>,
        reaches: Option<BTreeSet<GroupId>>,
        #[serde(default, with = "super::lan::as_text")]
        subnet: Option<LanSubnet>,
        #[serde(default)]
        vlan: Option<u16>,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        count_sites: bool,
        #[serde(default)]
        download_limit_kbps: Option<u32>,
        #[serde(default)]
        upload_limit_kbps: Option<u32>,
    }
    let groups = std::collections::BTreeMap::<GroupId, Saved>::deserialize(saved)?;
    let own: Vec<GroupId> = groups.keys().filter(|id| id.is_own()).cloned().collect();
    Ok(groups
        .into_iter()
        .map(|(id, saved)| {
            let Saved {
                name,
                paused,
                management,
                internet,
                reaches,
                subnet,
                vlan,
                icon,
                count_sites,
                download_limit_kbps,
                upload_limit_kbps,
            } = saved;
            let mut default = id.default_spec().unwrap_or_else(GroupSpec::household);
            if id == GroupId::home() {
                default.reaches.extend(own.iter().cloned());
            }
            let spec = GroupSpec {
                name,
                paused,
                management: management.unwrap_or(default.management),
                internet: internet.unwrap_or(default.internet),
                reaches: reaches.unwrap_or(default.reaches),
                subnet,
                vlan,
                icon,
                count_sites,
                download_limit_kbps,
                upload_limit_kbps,
            };
            (id, spec)
        })
        .collect())
}

/// A change to an access group's spec, as a client writes it. A field left out stays as it is.
// Serialized too, since a changeset's preview hands its operations back: a field left out is left
// out there as well, so the operation reads back as it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupSpecPatch {
    /// A new name: 1 to 64 characters, without leading or trailing spaces. Visitors and Untrusted
    /// keep their names: for them only the name they have is taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `true` pauses the group, `false` resumes it. Every group can be paused, Visitors and
    /// Untrusted included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    /// `false` turns the group's management access off, `true` on. The Black hole reaches nothing, so
    /// for it only `false` is taken (`black_hole`), and the last group that has it keeps it
    /// (`last_management`). After Activate this is a risky change: it reverts in 90 seconds unless it
    /// is confirmed (`/changesets/pending`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub management: Option<bool>,
    /// `false` keeps the group's devices off the internet, `true` lets them on it again. For the Black
    /// hole only `false` is taken (`black_hole`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internet: Option<bool>,
    /// The other access groups its devices may open connections to, all of them, by id: one left out
    /// loses what was open too. The group's own id is taken and left out, since that isn't anyone's to
    /// change. An id that names no group is refused (`no_such_group`), and so is the Black hole's, and
    /// any for the Black hole itself (`black_hole`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Vec<String>>, example = json!(["visitors", "untrusted"]))]
    pub reaches: Option<BTreeSet<GroupId>>,
    /// A new group subnet, technical, written as `192.168.42.0/24`: a private subnet (in
    /// `10.0.0.0/8`, `172.16.0.0/12` or `192.168.0.0/16`, from `/8` to `/30`) that overlaps neither
    /// the LAN subnet, another group's, nor a network upstream. The group's devices move to it: one
    /// alone on a box port at once, any other at its next renewal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = "192.168.50.0/24")]
    pub subnet: Option<String>,
    /// A new group VLAN ID, technical: from 2 to 4094 (1 is the LAN's, untagged), and no other
    /// group's. Changing the VLAN of a group with management access is a risky change after Activate,
    /// since devices behind a switch set up for the old one may no longer reach the appliance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(example = 70)]
    pub vlan: Option<u64>,
    /// A new icon, by name: `tabler:` and the name of one of Tabler Icons' outline icons (lowercase
    /// letters and digits, with single dashes between them), such as `tabler:luggage`, 64 characters
    /// at most; or `upload:` and the hash `POST /icons` answered for an image uploaded (refused with
    /// `no_such_icon` while the router doesn't keep it). A name of another form is refused
    /// (`invalid_icon`); which icons there are is the web UI's to know, and it draws one it doesn't
    /// know as the group's built-in look. `null` takes the icon away, so the group shows its built-in
    /// look again. Every group's icon can change, Visitors and Untrusted included.
    #[serde(default, deserialize_with = "super::icons::clearable", skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "tabler:luggage", pattern = "^(tabler:[a-z0-9]+(-[a-z0-9]+)*|upload:[0-9a-f]{64})$", max_length = 71)]
    pub icon: Option<Option<String>>,
    /// `true` has the appliance count which sites the group's devices use, `false` stops it: what was
    /// counted stays until it is a year old, or erased. Every group's but the Black hole's, which
    /// reaches nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count_sites: Option<bool>,
    /// A new limit on what each of the group's devices may receive from the internet, in kilobits per
    /// second, from 100 to 10000000 (refused with `invalid_download_limit` otherwise); `null` takes the
    /// limit away. Neither Untrusted, which has the appliance's own limit (`fixed_group`), nor the Black
    /// hole, which reaches nothing (`black_hole`), takes one.
    #[serde(default, deserialize_with = "super::icons::clearable", skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<u64>, example = 20000, minimum = 100, maximum = 10000000)]
    pub download_limit_kbps: Option<Option<u64>>,
    /// A new limit on what each of the group's devices may send to the internet, in kilobits per second,
    /// from 100 to 10000000 (refused with `invalid_upload_limit` otherwise); `null` takes the limit
    /// away. Neither Untrusted, which has the appliance's own limit (`fixed_group`), nor the Black hole,
    /// which reaches nothing (`black_hole`), takes one.
    #[serde(default, deserialize_with = "super::icons::clearable", skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<u64>, example = 5000, minimum = 100, maximum = 10000000)]
    pub upload_limit_kbps: Option<Option<u64>>,
}

impl GroupSpec {
    /// What changed from `before` to this spec, as a revision's summary says it, with other groups'
    /// names from `name_of`.
    pub fn summary_since(&self, before: &GroupSpec, name_of: impl Fn(&GroupId) -> String) -> String {
        let item = format!("access group \"{}\"", before.name);
        let mut done = Vec::new();
        if self.name != before.name {
            done.push(Done::renamed(&item, &self.name));
        }
        if self.paused != before.paused {
            done.push(Done::paused(&item, self.paused));
        }
        if self.management != before.management {
            done.push(Done::management(&item, self.management));
        }
        if self.internet != before.internet {
            done.push(Done::internet(&item, self.internet));
        }
        let names = |groups: Vec<&GroupId>| groups.into_iter().map(&name_of).collect::<Vec<_>>().join(", ");
        let added = names(self.reaches.difference(&before.reaches).collect());
        if !added.is_empty() {
            done.push(Done::connects(&item, &added, true));
        }
        let removed = names(before.reaches.difference(&self.reaches).collect());
        if !removed.is_empty() {
            done.push(Done::connects(&item, &removed, false));
        }
        if let Some(subnet) = self.subnet.filter(|subnet| before.subnet != Some(*subnet)) {
            done.push(Done::set(&item, "subnet", &subnet.to_string()));
        }
        if let Some(vlan) = self.vlan.filter(|vlan| before.vlan != Some(*vlan)) {
            done.push(Done::set(&item, "VLAN ID", &vlan.to_string()));
        }
        done.extend(icon_done(&item, &before.icon, &self.icon));
        if self.count_sites != before.count_sites {
            done.push(Done::time_per_site(&item, self.count_sites));
        }
        if self.download_limit_kbps != before.download_limit_kbps {
            done.push(Done::speed_limit(&item, "download limit", self.download_limit_kbps));
        }
        if self.upload_limit_kbps != before.upload_limit_kbps {
            done.push(Done::speed_limit(&item, "upload limit", self.upload_limit_kbps));
        }
        // The engine saves no change that changes nothing, so this fallback is never a revision's.
        Done::summary(&done).unwrap_or_else(|| format!("Changed {item}"))
    }
}

impl GroupSpecPatch {
    /// The spec of a new access group an owner creates, `id`, from what this says: its name, which
    /// it needs, and anything else it gives (a subnet, a VLAN, management access, a pause, an icon). What it
    /// leaves out is a household group's: the internet, no management access, no other group, not
    /// paused, and the subnet and VLAN still to be picked (`None`).
    pub fn created(&self, id: &GroupId) -> Result<GroupSpec, Refusal> {
        if self.name.is_none() {
            return Err(Refusal::invalid(
                "invalid_name",
                format!("An access group's name needs 1 to {MAX_NAME} characters."),
            ));
        }
        self.apply_to(id, &GroupSpec::household())
    }

    /// The spec of group `id` with this change made, or why it can't be.
    pub fn apply_to(&self, id: &GroupId, spec: &GroupSpec) -> Result<GroupSpec, Refusal> {
        let mut spec = spec.clone();
        if let Some(name) = &self.name {
            let name = checked_name(name, "An access group's")?;
            // A fixed group's own name is taken, so that a client may send a group's whole spec back
            // with one field changed.
            if id.is_fixed() && name != spec.name {
                return Err(Refusal::invalid("fixed_group", format!("{} is built in: it keeps its name.", spec.name)));
            }
            spec.name = name;
        }
        if let Some(paused) = self.paused {
            spec.paused = paused;
        }
        let black_hole = *id == GroupId::black_hole();
        let nothing = |what: &str| {
            Refusal::invalid("black_hole", format!("{} reaches nothing: it can't have {what}.", spec.name))
        };
        if black_hole && self.management == Some(true) {
            return Err(nothing("management access"));
        }
        if black_hole && self.internet == Some(true) {
            return Err(nothing("the internet"));
        }
        if black_hole && self.reaches.as_ref().is_some_and(|groups| groups.iter().any(|group| group != id)) {
            return Err(nothing("other groups"));
        }
        spec.management = self.management.unwrap_or(spec.management);
        spec.internet = self.internet.unwrap_or(spec.internet);
        if let Some(reaches) = &self.reaches {
            spec.reaches = reaches.iter().filter(|group| *group != id).cloned().collect();
        }
        if let Some(text) = &self.subnet {
            spec.subnet = Some(private_subnet(text)?);
        }
        if let Some(vlan) = self.vlan {
            spec.vlan = Some(group_vlan(vlan)?);
        }
        spec.icon = changed_icon(&spec.icon, &self.icon)?;
        if let Some(count_sites) = self.count_sites.filter(|c| *c != spec.count_sites) {
            if *id == GroupId::black_hole() {
                return Err(Refusal::invalid(
                    "black_hole",
                    format!("{} reaches nothing: it has no sites to count.", spec.name),
                ));
            }
            spec.count_sites = count_sites;
        }
        for (change, limit, new) in [
            (self.download_limit_kbps, &DOWNLOAD_LIMIT, &mut spec.download_limit_kbps),
            (self.upload_limit_kbps, &UPLOAD_LIMIT, &mut spec.upload_limit_kbps),
        ] {
            let Some(change) = change else { continue };
            if change.is_some() && black_hole {
                return Err(Refusal::invalid(
                    "black_hole",
                    format!("{} reaches nothing: it has no {} to limit.", spec.name, limit.what),
                ));
            }
            if change.is_some() && id.rate_limit().is_some() {
                return Err(Refusal::invalid(
                    "fixed_group",
                    format!("{} is built in: it keeps its own limit.", spec.name),
                ));
            }
            *new = change.map(|kbps| limit.checked(kbps)).transpose()?;
        }
        Ok(spec)
    }
}

/// The private IPv4 networks (RFC 1918): a group subnet is inside one of them.
const PRIVATE: [LanSubnet; 3] = [
    LanSubnet { network: std::net::Ipv4Addr::new(10, 0, 0, 0), prefix: 8 },
    LanSubnet { network: std::net::Ipv4Addr::new(172, 16, 0, 0), prefix: 12 },
    LanSubnet { network: std::net::Ipv4Addr::new(192, 168, 0, 0), prefix: 16 },
];

/// The group subnet `text` names, or why it can't be one: it is written as `192.168.42.0/24`, and
/// is private. Whether it clashes with another network is [`crate::group_addressing::clash`].
fn private_subnet(text: &str) -> Result<LanSubnet, Refusal> {
    let subnet: LanSubnet = text.parse().map_err(|wrong| Refusal::invalid("invalid_subnet", format!("{wrong}.")))?;
    if !PRIVATE.iter().any(|private| subnet.prefix >= private.prefix && private.contains(subnet.network)) {
        return Err(Refusal::invalid(
            "invalid_subnet",
            format!("{subnet} isn't a private subnet. Use one in 10.0.0.0/8, 172.16.0.0/12 or 192.168.0.0/16."),
        ));
    }
    Ok(subnet)
}

/// `vlan` as a group VLAN's ID, or why it can't be one: from 2 to 4094, since 1 is the LAN's.
fn group_vlan(vlan: u64) -> Result<u16, Refusal> {
    match vlan {
        1 => Err(Refusal::invalid("invalid_vlan", "VLAN 1 is the untagged LAN's. Use a VLAN ID from 2 to 4094.")),
        2..=4094 => Ok(vlan as u16),
        _ => Err(Refusal::invalid("invalid_vlan", "A VLAN ID is a number from 2 to 4094.")),
    }
}

/// A limit the owner may set on what each device of a group receives from the internet, or sends to it.
struct OwnersLimit {
    /// What it limits, as a refusal names it.
    what: &'static str,
    /// Why one is refused, as a code and in words.
    refused: (&'static str, &'static str),
}

const DOWNLOAD_LIMIT: OwnersLimit = OwnersLimit {
    what: "downloads",
    refused: ("invalid_download_limit", "A download limit is from 0.1 to 10000 Mbit/s."),
};
const UPLOAD_LIMIT: OwnersLimit =
    OwnersLimit { what: "uploads", refused: ("invalid_upload_limit", "An upload limit is from 0.1 to 10000 Mbit/s.") };

impl OwnersLimit {
    /// `kbps` as such a limit, or why it can't be: from 0.1 Mbit/s, under which hardly anything works,
    /// to 10 Gbit/s, over any port's speed.
    fn checked(&self, kbps: u64) -> Result<u32, Refusal> {
        match kbps {
            100..=10_000_000 => Ok(kbps as u32),
            _ => Err(Refusal::invalid(self.refused.0, self.refused.1)),
        }
    }
}

/// How fast each device of an access group may use the internet: the appliance's own limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    /// The most it may receive from the internet, in kilobits per second.
    pub download_kbps: u32,
    /// The most it may send to the internet, in kilobits per second.
    pub upload_kbps: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{refusal::RefusalKind, state::MAX_NAME};

    #[test]
    fn the_built_in_access_groups_are_home_visitors_untrusted_and_the_black_hole() {
        let ids = GroupId::built_in().map(|g| g.0);

        assert_eq!(ids, ["home", "visitors", "untrusted", "black_hole"]);
    }

    fn ids(ids: &[&str]) -> BTreeSet<GroupId> {
        ids.iter().map(|id| GroupId(id.to_string())).collect()
    }

    #[test]
    fn home_starts_with_everything_visitors_and_untrusted_with_the_internet_and_the_black_hole_with_nothing() {
        let spec = |id: GroupId| id.default_spec().unwrap();
        let may = |id: GroupId| (spec(id.clone()).reaches, spec(id.clone()).internet, spec(id).management);

        assert_eq!(may(GroupId::home()), (ids(&["visitors", "untrusted"]), true, true));
        assert_eq!(may(GroupId::visitors()), (ids(&[]), true, false));
        assert_eq!(may(GroupId::untrusted()), (ids(&[]), true, false));
        assert_eq!(may(GroupId::black_hole()), (ids(&[]), false, false));
        let themselves = GroupId::built_in().map(|id| id.reaches_itself());
        assert_eq!(themselves, [true, false, false, false], "only a household group's devices reach each other");
    }

    #[test]
    fn a_group_an_owner_created_is_a_number_and_reaches_its_own_devices() {
        let kids = GroupId::own(3);

        assert_eq!(kids.0, "3");
        assert_eq!(kids.own_number(), Some(3));
        assert!(kids.reaches_itself());
        assert_eq!(kids.rate_limit(), None, "no throttle");
        assert!(!kids.is_built_in() && !kids.is_fixed());
        for id in ["home", "setup", "recovery", "infrastructure", "", "07", "1a"] {
            assert_eq!(GroupId(id.into()).own_number(), None, "for {id:?}");
        }
    }

    #[test]
    fn a_new_group_needs_a_name_and_starts_with_the_internet_and_no_other_group() {
        let id = GroupId::own(1);

        let kids = GroupSpecPatch { name: Some(" Kids ".into()), ..Default::default() }.created(&id).unwrap();
        let refusal = GroupSpecPatch::default().created(&id).unwrap_err();
        let managed =
            GroupSpecPatch { name: Some("Office".into()), management: Some(true), ..Default::default() }.created(&id);

        assert_eq!(kids, GroupSpec { name: "Kids".into(), ..GroupSpec::household() });
        assert!(kids.internet && !kids.management && kids.reaches.is_empty());
        assert_eq!(
            (refusal.code(), refusal.message()),
            ("invalid_name", "An access group's name needs 1 to 64 characters.")
        );
        assert!(managed.unwrap().management, "an owner's own group may have management access");
    }

    #[test]
    fn only_untrusted_is_throttled_to_a_megabit_each_way() {
        let throttle = RateLimit { download_kbps: 1000, upload_kbps: 1000 };

        assert_eq!(GroupId::untrusted().rate_limit(), Some(throttle));
        for id in [GroupId::home(), GroupId::visitors(), GroupId::black_hole(), GroupId("garage".into())] {
            assert_eq!(id.rate_limit(), None, "for {id}");
        }
    }

    /// For a summary that names no other group.
    fn no_name(id: &GroupId) -> String {
        panic!("no summary here names {id}")
    }

    fn rename(name: &str) -> GroupSpecPatch {
        GroupSpecPatch { name: Some(name.into()), ..Default::default() }
    }

    fn home() -> GroupSpec {
        GroupId::home().default_spec().unwrap()
    }

    #[test]
    fn home_can_be_renamed_and_the_new_name_is_trimmed() {
        let renamed = rename("  Family ").apply_to(&GroupId::home(), &home()).unwrap();

        assert_eq!(renamed, GroupSpec { name: "Family".into(), ..home() });
    }

    #[test]
    fn an_empty_or_too_long_group_name_is_refused() {
        for name in ["", "  ", &"x".repeat(MAX_NAME + 1)] {
            let refusal = rename(name).apply_to(&GroupId::home(), &home()).unwrap_err();
            assert_eq!(refusal.code(), "invalid_name", "for {name:?}");
            assert_eq!(refusal.message(), "An access group's name needs 1 to 64 characters.");
        }
    }

    #[test]
    fn visitors_and_untrusted_keep_their_names() {
        for id in [GroupId::visitors(), GroupId::untrusted()] {
            let spec = id.default_spec().unwrap();

            let refusal = rename("Guests").apply_to(&id, &spec).unwrap_err();

            assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "fixed_group"), "for {id}");
            assert_eq!(refusal.message(), format!("{} is built in: it keeps its name.", spec.name));
        }
    }

    #[test]
    fn a_fixed_group_takes_its_own_name_so_a_patch_may_carry_it() {
        let untrusted = GroupId::untrusted().default_spec().unwrap();

        assert_eq!(rename(" Untrusted ").apply_to(&GroupId::untrusted(), &untrusted), Ok(untrusted));
    }

    #[test]
    fn the_black_hole_can_be_renamed_like_home() {
        let black_hole = GroupId::black_hole().default_spec().unwrap();

        let renamed = rename("Banned").apply_to(&GroupId::black_hole(), &black_hole);

        assert_eq!(renamed, Ok(GroupSpec { name: "Banned".into(), ..black_hole }));
    }

    #[test]
    fn a_patch_without_a_name_leaves_the_spec_of_any_group() {
        assert_eq!(GroupSpecPatch::default().apply_to(&GroupId::untrusted(), &home()), Ok(home()));
    }

    fn pause(paused: bool) -> GroupSpecPatch {
        GroupSpecPatch { paused: Some(paused), ..Default::default() }
    }

    #[test]
    fn every_group_is_paused_and_resumed_by_a_patch_and_keeps_its_name_even_a_fixed_one() {
        for id in GroupId::built_in() {
            let spec = id.default_spec().unwrap();
            assert!(!spec.paused, "{id} starts unpaused");

            let paused = pause(true).apply_to(&id, &spec).unwrap();

            assert_eq!(paused, GroupSpec { paused: true, ..spec.clone() }, "for {id}");
            assert_eq!(pause(false).apply_to(&id, &paused), Ok(spec), "for {id}");
        }
    }

    fn management(on: bool) -> GroupSpecPatch {
        GroupSpecPatch { management: Some(on), ..Default::default() }
    }

    #[test]
    fn only_home_starts_with_management_access() {
        let has = GroupId::built_in().map(|id| id.default_spec().unwrap().management);

        assert_eq!(has, [true, false, false, false]);
    }

    #[test]
    fn homes_management_access_is_turned_off_and_on_by_a_patch() {
        let off = management(false).apply_to(&GroupId::home(), &home()).unwrap();

        assert_eq!(off, GroupSpec { management: false, ..home() });
        assert_eq!(management(true).apply_to(&GroupId::home(), &off), Ok(home()));
    }

    #[test]
    fn every_group_but_the_black_hole_is_given_and_denied_the_management_the_internet_and_other_groups() {
        let all = GroupSpecPatch {
            management: Some(true),
            internet: Some(true),
            reaches: Some(ids(&["home", "visitors", "untrusted", "1"])),
            ..Default::default()
        };
        let none = GroupSpecPatch {
            management: Some(false),
            internet: Some(false),
            reaches: Some(ids(&[])),
            ..Default::default()
        };
        for id in [GroupId::home(), GroupId::visitors(), GroupId::untrusted(), GroupId::own(1)] {
            let spec = id.default_spec().unwrap_or_else(GroupSpec::household);

            let given = all.apply_to(&id, &spec).unwrap();
            let denied = none.apply_to(&id, &given).unwrap();

            assert!(given.management && given.internet, "for {id}");
            assert!(!given.reaches.contains(&id) && given.reaches.len() == 3, "its own id is left out, for {id}");
            assert!(!denied.management && !denied.internet && denied.reaches.is_empty(), "for {id}");
        }
    }

    #[test]
    fn the_black_hole_reaches_nothing_whatever_is_asked_and_takes_its_own_spec_back() {
        let id = GroupId::black_hole();
        let black_hole = GroupSpec { name: "Banned".into(), ..id.default_spec().unwrap() };
        let refused = |patch: GroupSpecPatch| patch.apply_to(&id, &black_hole).unwrap_err();

        for (patch, message) in [
            (management(true), "Banned reaches nothing: it can't have management access."),
            (
                GroupSpecPatch { internet: Some(true), ..Default::default() },
                "Banned reaches nothing: it can't have the internet.",
            ),
            (
                GroupSpecPatch { reaches: Some(ids(&["home"])), ..Default::default() },
                "Banned reaches nothing: it can't have other groups.",
            ),
        ] {
            let refusal = refused(patch);
            assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "black_hole"));
            assert_eq!(refusal.message(), message);
        }
        let same = GroupSpecPatch { internet: Some(false), reaches: Some(ids(&[])), ..management(false) };
        assert_eq!(same.apply_to(&id, &black_hole), Ok(black_hole.clone()));
    }

    #[test]
    fn a_group_saved_before_its_rules_could_change_reads_with_its_defaults() {
        let saved = r#"{"groups": {
            "home": {"name": "Family"},
            "1": {"name": "Kids", "management": true},
            "untrusted": {"name": "Untrusted", "paused": true}
        }}"#;

        let state: crate::state::State = serde_json::from_str(saved).unwrap();

        let family = GroupSpec { name: "Family".into(), reaches: ids(&["1", "untrusted", "visitors"]), ..home() };
        assert_eq!(state.groups[&GroupId::home()], family, "Home connects to the groups made before, too");
        let kids = GroupSpec { name: "Kids".into(), management: true, ..GroupSpec::household() };
        assert_eq!(state.groups[&GroupId::own(1)], kids);
        let untrusted = GroupSpec { paused: true, ..GroupId::untrusted().default_spec().unwrap() };
        assert_eq!(state.groups[&GroupId::untrusted()], untrusted);
        let saved_now = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<crate::state::State>(&saved_now).unwrap(), state);
    }

    #[test]
    fn a_revision_says_which_groups_a_group_may_connect_to_now_and_its_internet() {
        let name = |id: &GroupId| id.default_spec().map_or("Things".to_string(), |spec| spec.name);
        let before = GroupSpec { reaches: ids(&["visitors"]), ..home() };
        let summary = |after: GroupSpec| after.summary_since(&before, name);

        assert_eq!(
            summary(GroupSpec { reaches: ids(&["visitors", "1"]), ..home() }),
            "Let access group \"Home\" connect to Things"
        );
        assert_eq!(
            summary(GroupSpec { reaches: ids(&[]), ..home() }),
            "Stopped access group \"Home\" connecting to Visitors"
        );
        assert_eq!(
            summary(GroupSpec { reaches: ids(&["1", "untrusted"]), internet: false, ..home() }),
            "Turned off the internet for access group \"Home\", let it connect to Things, Untrusted and stopped it \
             connecting to Visitors"
        );
    }

    #[test]
    fn a_revision_says_which_group_was_paused_resumed_or_renamed() {
        let paused = GroupSpec { paused: true, ..home() };
        let renamed_and_paused = GroupSpec { name: "Family".into(), ..paused.clone() };

        assert_eq!(paused.summary_since(&home(), no_name), "Paused access group \"Home\"");
        assert_eq!(home().summary_since(&paused, no_name), "Resumed access group \"Home\"");
        assert_eq!(
            GroupSpec { name: "Family".into(), ..home() }.summary_since(&home(), no_name),
            "Renamed access group \"Home\" to \"Family\""
        );
        assert_eq!(
            renamed_and_paused.summary_since(&home(), no_name),
            "Renamed access group \"Home\" to \"Family\" and paused it"
        );
    }

    #[test]
    fn a_revision_says_whose_management_access_was_turned_off_or_on() {
        let off = GroupSpec { management: false, ..home() };

        assert_eq!(off.summary_since(&home(), no_name), "Turned off management access for access group \"Home\"");
        assert_eq!(home().summary_since(&off, no_name), "Turned on management access for access group \"Home\"");
        assert_eq!(
            GroupSpec { paused: true, ..off.clone() }.summary_since(&home(), no_name),
            "Paused access group \"Home\" and turned off its management access"
        );
    }

    #[test]
    fn every_groups_sites_are_counted_once_asked_for_but_the_black_holes() {
        let count = |on| GroupSpecPatch { count_sites: Some(on), ..Default::default() };
        for id in GroupId::built_in().into_iter().filter(|id| *id != GroupId::black_hole()) {
            let spec = id.default_spec().unwrap();
            assert!(!spec.count_sites);
            assert_eq!(count(true).apply_to(&id, &spec).unwrap(), GroupSpec { count_sites: true, ..spec });
        }
        let (id, spec) = (GroupId::black_hole(), GroupId::black_hole().default_spec().unwrap());
        assert_eq!(count(false).apply_to(&id, &spec).unwrap(), spec);
        assert_eq!(count(true).apply_to(&id, &spec).unwrap_err().code(), "black_hole");

        let on = GroupSpec { count_sites: true, ..home() };
        assert_eq!(on.summary_since(&home(), no_name), "Turned on time per site for access group \"Home\"");
        assert_eq!(home().summary_since(&on, no_name), "Turned off time per site for access group \"Home\"");
    }

    fn down(kbps: Option<u64>) -> GroupSpecPatch {
        GroupSpecPatch { download_limit_kbps: Some(kbps), ..Default::default() }
    }

    fn up(kbps: Option<u64>) -> GroupSpecPatch {
        GroupSpecPatch { upload_limit_kbps: Some(kbps), ..Default::default() }
    }

    #[test]
    fn a_groups_downloads_and_uploads_are_limited_each_on_its_own_and_a_limit_changed_and_taken_away() {
        for id in [GroupId::home(), GroupId::visitors(), GroupId::own(1)] {
            let spec = id.default_spec().unwrap_or_else(GroupSpec::household);
            assert_eq!((spec.download_limit_kbps, spec.upload_limit_kbps), (None, None), "{id} starts without");

            let slower = down(Some(20_000)).apply_to(&id, &spec).unwrap();
            let both = up(Some(5000)).apply_to(&id, &slower).unwrap();
            let left = GroupSpecPatch::default().apply_to(&id, &both).unwrap();

            assert_eq!(slower, GroupSpec { download_limit_kbps: Some(20_000), ..spec.clone() });
            assert_eq!(both, GroupSpec { upload_limit_kbps: Some(5000), ..slower.clone() });
            assert_eq!(left, both, "a patch that says nothing of them leaves them");
            assert_eq!(up(None).apply_to(&id, &both), Ok(slower.clone()));
            assert_eq!(down(None).apply_to(&id, &slower), Ok(spec));
        }
        let written = |text: &str| serde_json::from_str::<GroupSpecPatch>(text).unwrap();
        assert_eq!(written(r#"{"download_limit_kbps": null}"#), down(None));
        assert_eq!(written(r#"{"download_limit_kbps": 100}"#), down(Some(100)));
        assert_eq!(written(r#"{"upload_limit_kbps": null}"#), up(None));
        assert_eq!(written(r#"{"upload_limit_kbps": 100}"#), up(Some(100)));
        assert_eq!(written("{}"), GroupSpecPatch::default());
    }

    #[test]
    fn a_limit_out_of_range_or_for_untrusted_or_the_black_hole_is_refused() {
        type Limit = fn(Option<u64>) -> GroupSpecPatch;
        for (limit, what, code, message) in [
            (down as Limit, "downloads", "invalid_download_limit", "A download limit is from 0.1 to 10000 Mbit/s."),
            (up as Limit, "uploads", "invalid_upload_limit", "An upload limit is from 0.1 to 10000 Mbit/s."),
        ] {
            for kbps in [0, 99, 10_000_001, u64::MAX] {
                let refusal = limit(Some(kbps)).apply_to(&GroupId::home(), &home()).unwrap_err();
                assert_eq!((refusal.code(), refusal.message()), (code, message));
            }
            assert!(limit(Some(10_000_000)).apply_to(&GroupId::home(), &home()).is_ok());
            for (id, code, message) in [
                (GroupId::untrusted(), "fixed_group", "Untrusted is built in: it keeps its own limit.".to_string()),
                (
                    GroupId::black_hole(),
                    "black_hole",
                    format!("Black hole reaches nothing: it has no {what} to limit."),
                ),
            ] {
                let spec = id.default_spec().unwrap();
                let refusal = limit(Some(5000)).apply_to(&id, &spec).unwrap_err();
                assert_eq!((refusal.code(), refusal.message()), (code, message.as_str()));
                assert_eq!(limit(None).apply_to(&id, &spec), Ok(spec), "it has none to take away");
            }
        }
    }

    #[test]
    fn a_revision_says_what_a_limit_is_now() {
        let limited = |kbps| GroupSpec { upload_limit_kbps: Some(kbps), ..home() };
        let slower = GroupSpec { download_limit_kbps: Some(20_000), ..home() };

        assert_eq!(
            limited(5000).summary_since(&home(), no_name),
            "Changed the upload limit of access group \"Home\" to 5 Mbit/s"
        );
        assert_eq!(
            GroupSpec { paused: true, ..limited(1500) }.summary_since(&limited(5000), no_name),
            "Paused access group \"Home\" and changed its upload limit to 1.5 Mbit/s"
        );
        assert_eq!(home().summary_since(&limited(5000), no_name), "Removed the upload limit of access group \"Home\"");
        assert_eq!(
            slower.summary_since(&home(), no_name),
            "Changed the download limit of access group \"Home\" to 20 Mbit/s"
        );
        assert_eq!(home().summary_since(&slower, no_name), "Removed the download limit of access group \"Home\"");
    }

    fn readdress(subnet: Option<&str>, vlan: Option<u64>) -> GroupSpecPatch {
        GroupSpecPatch { subnet: subnet.map(Into::into), vlan, ..Default::default() }
    }

    #[test]
    fn a_groups_subnet_and_vlan_are_changed_by_a_patch_any_group_alike() {
        for id in GroupId::built_in() {
            let spec = id.default_spec().unwrap();

            let changed = readdress(Some(" 10.20.0.0/16 "), Some(70)).apply_to(&id, &spec).unwrap();

            let subnet = LanSubnet { network: std::net::Ipv4Addr::new(10, 20, 0, 0), prefix: 16 };
            assert_eq!(changed, GroupSpec { subnet: Some(subnet), vlan: Some(70), ..spec }, "for {id}");
        }
    }

    #[test]
    fn a_subnet_written_wrong_or_not_private_is_refused() {
        for (wrong, message) in [
            ("192.168.42.1/24", "\"192.168.42.1/24\" isn't a subnet written as 192.168.42.0/24."),
            ("router", "\"router\" isn't a subnet written as 192.168.42.0/24."),
            (
                "198.51.100.0/24",
                "198.51.100.0/24 isn't a private subnet. Use one in 10.0.0.0/8, 172.16.0.0/12 or 192.168.0.0/16.",
            ),
            (
                "172.0.0.0/8",
                "172.0.0.0/8 isn't a private subnet. Use one in 10.0.0.0/8, 172.16.0.0/12 or 192.168.0.0/16.",
            ),
        ] {
            let refusal = readdress(Some(wrong), None).apply_to(&GroupId::home(), &home()).unwrap_err();
            assert_eq!(
                (refusal.kind, refusal.code(), refusal.message()),
                (RefusalKind::Invalid, "invalid_subnet", message)
            );
        }
        assert!(readdress(Some("172.31.4.0/22"), None).apply_to(&GroupId::home(), &home()).is_ok());
    }

    #[test]
    fn vlan_1_and_ids_out_of_range_are_refused() {
        let refused = |vlan| readdress(None, Some(vlan)).apply_to(&GroupId::home(), &home()).unwrap_err();

        assert_eq!(refused(1).message(), "VLAN 1 is the untagged LAN's. Use a VLAN ID from 2 to 4094.");
        for vlan in [0, 4095, 70_000] {
            assert_eq!(
                (refused(vlan).code(), refused(vlan).message()),
                ("invalid_vlan", "A VLAN ID is a number from 2 to 4094.")
            );
        }
        for vlan in [2, 4094] {
            assert_eq!(
                readdress(None, Some(vlan)).apply_to(&GroupId::home(), &home()).unwrap().vlan,
                Some(vlan as u16)
            );
        }
    }

    #[test]
    fn a_revision_says_which_groups_subnet_or_vlan_changed_to_what() {
        let before = GroupSpec { subnet: Some(LanSubnet::slash_24(192, 168, 42)), vlan: Some(10), ..home() };
        let subnet = GroupSpec { subnet: Some(LanSubnet::slash_24(192, 168, 50)), ..before.clone() };
        let both = GroupSpec { vlan: Some(70), ..subnet.clone() };

        assert_eq!(
            subnet.summary_since(&before, no_name),
            "Changed the subnet of access group \"Home\" to 192.168.50.0/24"
        );
        assert_eq!(
            both.summary_since(&before, no_name),
            "Changed the subnet of access group \"Home\" to 192.168.50.0/24 and changed its VLAN ID to 70"
        );
    }
}
