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

    /// Whether this group's name and rules are the appliance's own: Visitors and Untrusted, which
    /// `CONTEXT.md` says "can't be deleted, renamed or given other rules". Such a group can't be
    /// renamed. The other built-in groups, Home and the Black hole, can't be deleted, but their names
    /// can change.
    pub fn is_fixed(&self) -> bool {
        matches!(self.0.as_str(), "visitors" | "untrusted")
    }

    /// The spec of a built-in group that nobody changed; `None` for any other id.
    pub fn default_spec(&self) -> Option<GroupSpec> {
        let name = match self.0.as_str() {
            "home" => "Home",
            "visitors" => "Visitors",
            "untrusted" => "Untrusted",
            "black_hole" => "Black hole",
            _ => return None,
        };
        Some(GroupSpec {
            name: name.into(),
            paused: false,
            management: self.has_management_by_default(),
            subnet: None,
            vlan: None,
            icon: None,
            count_sites: false,
        })
    }

    /// Whether this group's devices reach the appliance's management until someone changes it: only
    /// Home's do (see [`GroupId::reach`]).
    fn has_management_by_default(&self) -> bool {
        self.reach().is_some_and(|reach| reach.management)
    }

    /// What this group's devices may reach once the appliance is activated. `None` for the Black
    /// hole, whose devices reach nothing (all they send is logged and dropped), and for an id that
    /// names no group, so that a device the appliance can't place is never routed. Whether a group
    /// exists is the state's to say ([`crate::state::State::group_ids`]): this is only what its
    /// devices reach if it does.
    ///
    /// These are the rules of the built-in groups, from what each one is (`CONTEXT.md`):
    ///
    /// - **Home** reaches its own devices, the appliance's management and the internet.
    /// - **Visitors** reach the internet only: isolated from each other and from the home's own
    ///   networks, and no management.
    /// - **Untrusted** reaches the internet only: isolated from every other device, itself
    ///   included, and from the management. (Its throttle is [`GroupId::rate_limit`]; the logging of
    ///   its DNS lookups is the DNS area, which comes later.)
    /// - **A group an owner created** ([`GroupId::is_own`]) has a household group's rules, as Home
    ///   has: its own devices and the internet, no throttle, and management access only once the
    ///   owner turns it on in its spec ([`GroupSpec::management`], off when it is created). Which
    ///   other groups it may reach comes later.
    ///
    /// Visitors, Untrusted and the Black hole can never be given other rules. Home's are its
    /// defaults, which the owner's configuration may change once it exists; its management access
    /// can be changed already, in its spec ([`GroupSpec::management`]), which is what the HAL is
    /// handed.
    pub fn reach(&self) -> Option<Reach> {
        let reach = |groups: Vec<GroupId>, management| Reach { groups, internet: true, management };
        match self.0.as_str() {
            "home" => Some(reach(vec![GroupId::home()], true)),
            "visitors" | "untrusted" => Some(reach(vec![], false)),
            _ if self.is_own() => Some(reach(vec![self.clone()], false)),
            _ => None,
        }
    }

    /// How fast each of this group's devices may use the internet once the appliance is activated;
    /// `None` when they aren't limited.
    ///
    /// Only Untrusted is: a device the appliance doesn't recognise keeps a throttled internet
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
    /// the API). Home has it from the start; Visitors, Untrusted and the Black hole never do.
    pub management: bool,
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
}

/// The access groups as a saved state document holds them. A document saved before management
/// access could be changed has no `management` in a group's spec: each such group reads with the
/// management access it had then, its own default, so that Home keeps it and nobody else gains it.
pub(super) fn saved_groups<'de, D: serde::Deserializer<'de>>(
    saved: D,
) -> Result<std::collections::BTreeMap<GroupId, GroupSpec>, D::Error> {
    #[derive(Deserialize)]
    struct Saved {
        name: String,
        #[serde(default)]
        paused: bool,
        management: Option<bool>,
        #[serde(default, with = "super::lan::as_text")]
        subnet: Option<LanSubnet>,
        #[serde(default)]
        vlan: Option<u16>,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        count_sites: bool,
    }
    let groups = std::collections::BTreeMap::<GroupId, Saved>::deserialize(saved)?;
    Ok(groups
        .into_iter()
        .map(|(id, Saved { name, paused, management, subnet, vlan, icon, count_sites })| {
            let management = management.unwrap_or_else(|| id.has_management_by_default());
            (id, GroupSpec { name, paused, management, subnet, vlan, icon, count_sites })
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
    /// `false` turns the group's management access off, `true` on: Home's, and that of a group an
    /// owner created, which has none when it is created. Visitors and Untrusted keep their rules, and
    /// the Black hole reaches nothing; for them only the value they have is taken. After Activate
    /// this is a risky change: it reverts in 90 seconds unless it is confirmed
    /// (`/changesets/pending`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub management: Option<bool>,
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
}

impl GroupSpec {
    /// What changed from `before` to this spec, as a revision's summary says it.
    pub fn summary_since(&self, before: &GroupSpec) -> String {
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
        if let Some(subnet) = self.subnet.filter(|subnet| before.subnet != Some(*subnet)) {
            done.push(Done::set(&item, "subnet", &subnet.to_string()));
        }
        if let Some(vlan) = self.vlan.filter(|vlan| before.vlan != Some(*vlan)) {
            done.push(Done::set(&item, "VLAN ID", &vlan.to_string()));
        }
        done.extend(icon_done(&item, &before.icon, &self.icon));
        if self.count_sites != before.count_sites {
            done.push(Done::counting_sites(&item, self.count_sites));
        }
        // The engine saves no change that changes nothing, so this fallback is never a revision's.
        Done::summary(&done).unwrap_or_else(|| format!("Changed {item}"))
    }
}

impl GroupSpecPatch {
    /// The spec of a new access group an owner creates, `id`, from what this says: its name, which
    /// it needs, and anything else it gives (a subnet, a VLAN, management access, a pause, an icon). What it
    /// leaves out is a household group's: no management access, not paused, and the subnet and VLAN
    /// still to be picked (`None`).
    pub fn created(&self, id: &GroupId) -> Result<GroupSpec, Refusal> {
        if self.name.is_none() {
            return Err(Refusal::invalid(
                "invalid_name",
                format!("An access group's name needs 1 to {MAX_NAME} characters."),
            ));
        }
        let fresh = GroupSpec {
            name: String::new(),
            paused: false,
            management: false,
            subnet: None,
            vlan: None,
            icon: None,
            count_sites: false,
        };
        self.apply_to(id, &fresh)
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
        if let Some(management) = self.management.filter(|m| *m != spec.management) {
            if id.is_fixed() {
                return Err(Refusal::invalid("fixed_group", format!("{} is built in: it keeps its rules.", spec.name)));
            }
            if *id == GroupId::black_hole() {
                return Err(Refusal::invalid(
                    "black_hole",
                    format!("{} reaches nothing: it can't have management access.", spec.name),
                ));
            }
            spec.management = management;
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

/// What the devices of an access group may reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    /// The groups whose devices they may open connections to; the group itself when its devices may
    /// reach each other.
    pub groups: Vec<GroupId>,
    /// Whether they may reach the internet.
    pub internet: bool,
    /// Management access: whether they may reach the appliance's management (the web UI, the API).
    pub management: bool,
}

/// How fast each device of an access group may use the internet.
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

    #[test]
    fn only_home_reaches_other_devices_and_the_management_and_the_black_hole_reaches_nothing() {
        let home = Reach { groups: vec![GroupId::home()], internet: true, management: true };
        let internet_only = Reach { groups: vec![], internet: true, management: false };

        assert_eq!(GroupId::home().reach(), Some(home));
        assert_eq!(GroupId::visitors().reach(), Some(internet_only.clone()));
        assert_eq!(GroupId::untrusted().reach(), Some(internet_only));
        assert_eq!(GroupId::black_hole().reach(), None);
        assert_eq!(GroupId("garage".into()).reach(), None, "a group that doesn't exist routes nothing");
    }

    #[test]
    fn a_group_an_owner_created_is_a_number_and_reaches_its_own_devices_and_the_internet() {
        let kids = GroupId::own(3);

        assert_eq!(kids.0, "3");
        assert_eq!(kids.own_number(), Some(3));
        assert_eq!(kids.reach(), Some(Reach { groups: vec![kids.clone()], internet: true, management: false }));
        assert_eq!(kids.rate_limit(), None, "no throttle");
        assert!(!kids.is_built_in() && !kids.is_fixed());
        for id in ["home", "setup", "recovery", "infrastructure", "", "07", "1a"] {
            assert_eq!(GroupId(id.into()).own_number(), None, "for {id:?}");
        }
    }

    #[test]
    fn a_new_group_needs_a_name_and_starts_as_a_household_groups_spec() {
        let id = GroupId::own(1);

        let kids = GroupSpecPatch { name: Some(" Kids ".into()), ..Default::default() }.created(&id).unwrap();
        let refusal = GroupSpecPatch::default().created(&id).unwrap_err();
        let managed =
            GroupSpecPatch { name: Some("Office".into()), management: Some(true), ..Default::default() }.created(&id);

        assert_eq!(
            kids,
            GroupSpec {
                name: "Kids".into(),
                paused: false,
                management: false,
                subnet: None,
                vlan: None,
                icon: None,
                count_sites: false
            }
        );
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

    fn rename(name: &str) -> GroupSpecPatch {
        GroupSpecPatch { name: Some(name.into()), ..Default::default() }
    }

    fn home() -> GroupSpec {
        GroupSpec {
            name: "Home".into(),
            paused: false,
            management: true,
            subnet: None,
            vlan: None,
            icon: None,
            count_sites: false,
        }
    }

    #[test]
    fn home_can_be_renamed_and_the_new_name_is_trimmed() {
        let renamed = rename("  Family ").apply_to(&GroupId::home(), &home()).unwrap();

        assert_eq!(
            renamed,
            GroupSpec {
                name: "Family".into(),
                paused: false,
                management: true,
                subnet: None,
                vlan: None,
                icon: None,
                count_sites: false
            }
        );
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
        let renamed = rename("Banned").apply_to(&GroupId::black_hole(), &GroupId::black_hole().default_spec().unwrap());

        assert_eq!(
            renamed,
            Ok(GroupSpec {
                name: "Banned".into(),
                paused: false,
                management: false,
                subnet: None,
                vlan: None,
                icon: None,
                count_sites: false
            })
        );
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
    fn visitors_and_untrusted_keep_their_rules_and_the_black_hole_never_reaches_the_management() {
        for id in [GroupId::visitors(), GroupId::untrusted()] {
            let spec = id.default_spec().unwrap();

            let refusal = management(true).apply_to(&id, &spec).unwrap_err();

            assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "fixed_group"), "for {id}");
            assert_eq!(refusal.message(), format!("{} is built in: it keeps its rules.", spec.name));
            assert_eq!(management(false).apply_to(&id, &spec), Ok(spec), "its own rule is taken, for {id}");
        }
        let black_hole = GroupSpec { name: "Banned".into(), ..GroupId::black_hole().default_spec().unwrap() };

        let refusal = management(true).apply_to(&GroupId::black_hole(), &black_hole).unwrap_err();

        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "black_hole"));
        assert_eq!(refusal.message(), "Banned reaches nothing: it can't have management access.");
    }

    #[test]
    fn a_group_saved_before_management_access_could_change_reads_with_its_own() {
        let saved = r#"{"groups": {"home": {"name": "Family"}, "untrusted": {"name": "Untrusted", "paused": true}}}"#;

        let state: crate::state::State = serde_json::from_str(saved).unwrap();

        assert_eq!(
            state.groups[&GroupId::home()],
            GroupSpec {
                name: "Family".into(),
                paused: false,
                management: true,
                subnet: None,
                vlan: None,
                icon: None,
                count_sites: false
            }
        );
        assert!(!state.groups[&GroupId::untrusted()].management);
    }

    #[test]
    fn a_revision_says_which_group_was_paused_resumed_or_renamed() {
        let paused = GroupSpec { paused: true, ..home() };
        let renamed_and_paused = GroupSpec {
            name: "Family".into(),
            paused: true,
            management: true,
            subnet: None,
            vlan: None,
            icon: None,
            count_sites: false,
        };

        assert_eq!(paused.summary_since(&home()), "Paused access group \"Home\"");
        assert_eq!(home().summary_since(&paused), "Resumed access group \"Home\"");
        assert_eq!(
            GroupSpec { name: "Family".into(), ..home() }.summary_since(&home()),
            "Renamed access group \"Home\" to \"Family\""
        );
        assert_eq!(
            renamed_and_paused.summary_since(&home()),
            "Renamed access group \"Home\" to \"Family\" and paused it"
        );
    }

    #[test]
    fn a_revision_says_whose_management_access_was_turned_off_or_on() {
        let off = GroupSpec { management: false, ..home() };

        assert_eq!(off.summary_since(&home()), "Turned off management access for access group \"Home\"");
        assert_eq!(home().summary_since(&off), "Turned on management access for access group \"Home\"");
        assert_eq!(
            GroupSpec { paused: true, ..off.clone() }.summary_since(&home()),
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
        assert_eq!(on.summary_since(&home()), "Turned on the counting of sites for access group \"Home\"");
        assert_eq!(home().summary_since(&on), "Turned off the counting of sites for access group \"Home\"");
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

        assert_eq!(subnet.summary_since(&before), "Changed the subnet of access group \"Home\" to 192.168.50.0/24");
        assert_eq!(
            both.summary_since(&before),
            "Changed the subnet of access group \"Home\" to 192.168.50.0/24 and changed its VLAN ID to 70"
        );
    }
}
