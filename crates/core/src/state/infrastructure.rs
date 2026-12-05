use serde::{Deserialize, Serialize};

use super::{Done, GroupId, checked_name};
use crate::refusal::Refusal;

/// An item of infrastructure's id: the appliance's own, never a hardware address. It never changes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "1")]
pub struct InfrastructureId(pub String);

impl std::fmt::Display for InfrastructureId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A port on an item of infrastructure: an end of a link, a device's attachment point, or what an
/// anomaly is on.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ItemPort {
    /// The item, by its id: `appliance` for the appliance itself.
    #[schema(value_type = String, example = "appliance")]
    pub item: InfrastructureId,
    /// The port on it, by the number printed on it (a switch's bridge port number, which small
    /// switches print); absent where the appliance can't tell which (an inferred switch's, a switch
    /// that hasn't answered over SNMP, or an access point's Wi-Fi).
    #[serde(default)]
    pub port: Option<u32>,
}

/// What an item of infrastructure is. What it answers over SNMP tells a switch from an access
/// point; the appliance is one too, and so is an inferred switch, which the appliance works out
/// from what it hears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InfrastructureKind {
    Switch,
    AccessPoint,
    /// The appliance itself.
    Appliance,
    /// Several hardware addresses heard behind one port, none of them a switch or an access point the
    /// appliance knows: an unmanaged switch, a computer running virtual machines, or a switch or an
    /// access point nobody trusted.
    InferredSwitch,
}

impl InfrastructureKind {
    /// How the store writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            InfrastructureKind::Switch => "switch",
            InfrastructureKind::AccessPoint => "access_point",
            InfrastructureKind::Appliance => "appliance",
            InfrastructureKind::InferredSwitch => "inferred_switch",
        }
    }

    /// The kind the store wrote as `text`.
    pub fn parse(text: &str) -> Option<InfrastructureKind> {
        match text {
            "switch" => Some(InfrastructureKind::Switch),
            "access_point" => Some(InfrastructureKind::AccessPoint),
            _ => None,
        }
    }

    /// The kind in words, as people read it: `switch`, `access point`.
    pub fn word(self) -> &'static str {
        match self {
            InfrastructureKind::Switch => "switch",
            InfrastructureKind::AccessPoint => "access point",
            InfrastructureKind::Appliance => "router",
            InfrastructureKind::InferredSwitch => "inferred switch",
        }
    }
}

/// A switch or an access point as clients see what is set for it: what it is, as it answered over
/// SNMP, and what people set for it (see [`InfrastructureIntent`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfrastructureSpec {
    /// What it is, as it told from what it answered over SNMP. Nobody sets it.
    pub kind: InfrastructureKind,
    /// The name people know it by: the name it gave for itself, until people name it.
    pub name: String,
    /// The access group it is in, by its id: `untrusted` until someone moves it. Nothing is adopted
    /// in this build, so every switch and access point has one, and the Black hole (`black_hole`)
    /// works for it as for a device: everything it sends is logged and dropped.
    pub group: GroupId,
    /// Whether it is trusted: set up by hand, checked by the appliance, and Reported. The appliance
    /// shows it and reports what it can read from it, but never configures it.
    pub trusted: bool,
}

/// What people set for a switch or an access point, as the state document keeps it: everything in
/// its spec but its kind, which it tells over SNMP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfrastructureIntent {
    pub name: String,
    pub group: GroupId,
    #[serde(default)]
    pub trusted: bool,
}

impl InfrastructureSpec {
    /// The spec of an item of `kind` whose intent is `intent`.
    pub fn of(kind: InfrastructureKind, intent: InfrastructureIntent) -> InfrastructureSpec {
        InfrastructureSpec { kind, name: intent.name, group: intent.group, trusted: intent.trusted }
    }

    /// What people set in it, for the state document.
    pub fn intent(&self) -> InfrastructureIntent {
        InfrastructureIntent { name: self.name.clone(), group: self.group.clone(), trusted: self.trusted }
    }

    /// What changed from `before` to this spec, as a revision's summary says it. `group` is the name
    /// of the access group it is in now.
    pub fn summary_since(&self, before: &InfrastructureSpec, group: &str) -> String {
        let item = format!("{} \"{}\"", self.kind.word(), before.name);
        let mut done = Vec::new();
        if self.name != before.name {
            done.push(Done::renamed(&item, &self.name));
        }
        if self.group != before.group {
            done.push(Done { first: format!("Moved {item} to {group}"), then: format!("moved it to {group}") });
        }
        if self.trusted != before.trusted {
            done.push(match self.trusted {
                true => Done { first: format!("Trusted {item}"), then: "trusted it".into() },
                false => Done { first: format!("Stopped trusting {item}"), then: "stopped trusting it".into() },
            });
        }
        // With nothing else: the name it showed, given to it for good, so it stays when it names
        // itself otherwise.
        Done::summary(&done).unwrap_or_else(|| format!("Named {} \"{}\"", self.kind.word(), self.name))
    }
}

/// A change to a switch's or an access point's spec, as a client writes it. A field left out stays
/// as it is.
// Serialized too, since a changeset's preview hands its operations back as they were sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InfrastructureSpecPatch {
    /// A new name: 1 to 64 characters, without leading or trailing spaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The access group to move it to, by its id: `black_hole` sends it to the Black hole, and
    /// `untrusted` takes it out again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "black_hole")]
    pub group: Option<GroupId>,
    /// `true` trusts it, which makes it Reported; refused until the appliance's check of it has
    /// passed (`POST /infrastructure/{id}/check`). `false` stops trusting it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted: Option<bool>,
}

impl InfrastructureSpecPatch {
    /// `spec` with this change made, or why it can't be. `groups` are the access groups there are,
    /// and `checked` says whether the appliance's latest check of it passed: it is trusted only
    /// then (422 `not_checked`).
    pub fn apply_to(
        &self,
        spec: &InfrastructureSpec,
        groups: &[GroupId],
        checked: bool,
    ) -> Result<InfrastructureSpec, Refusal> {
        let mut changed = spec.clone();
        if let Some(name) = &self.name {
            let whose = match spec.kind {
                InfrastructureKind::AccessPoint => "An access point's",
                _ => "A switch's",
            };
            changed.name = checked_name(name, whose)?;
        }
        if let Some(group) = &self.group {
            if !groups.contains(group) {
                return Err(Refusal::invalid("no_such_group", format!("There is no access group {group}.")));
            }
            changed.group = group.clone();
        }
        if let Some(trusted) = self.trusted {
            if trusted && !spec.trusted && !checked {
                return Err(Refusal::invalid(
                    "not_checked",
                    format!(
                        "The appliance hasn't read \"{}\" over SNMP yet: set it up by hand and check it first, then \
                         trust it.",
                        spec.name
                    ),
                ));
            }
            changed.trusted = trusted;
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::MAX_NAME;

    fn switch() -> InfrastructureSpec {
        InfrastructureSpec {
            kind: InfrastructureKind::Switch,
            name: "hall-switch".into(),
            group: GroupId::untrusted(),
            trusted: false,
        }
    }

    fn patch(name: Option<&str>, group: Option<GroupId>, trusted: Option<bool>) -> InfrastructureSpecPatch {
        InfrastructureSpecPatch { name: name.map(Into::into), group, trusted }
    }

    #[test]
    fn a_new_name_is_trimmed_and_an_empty_or_too_long_one_is_refused_in_words_for_its_kind() {
        let renamed = patch(Some("  Hall switch "), None, None).apply_to(&switch(), &GroupId::built_in(), false);
        assert_eq!(renamed.unwrap().name, "Hall switch");

        for name in ["", "  ", &"x".repeat(MAX_NAME + 1)] {
            let refusal = patch(Some(name), None, None).apply_to(&switch(), &GroupId::built_in(), false).unwrap_err();
            assert_eq!(refusal.code(), "invalid_name");
            assert_eq!(refusal.message(), "A switch's name needs 1 to 64 characters.");
        }
        let access_point = InfrastructureSpec { kind: InfrastructureKind::AccessPoint, ..switch() };
        let refusal = patch(Some(""), None, None).apply_to(&access_point, &GroupId::built_in(), false).unwrap_err();
        assert_eq!(refusal.message(), "An access point's name needs 1 to 64 characters.");
    }

    #[test]
    fn it_goes_to_the_black_hole_and_comes_out_of_it_by_its_access_group() {
        let holed = patch(None, Some(GroupId::black_hole()), None).apply_to(&switch(), &GroupId::built_in(), false);
        let holed = holed.unwrap();
        assert_eq!(holed, InfrastructureSpec { group: GroupId::black_hole(), ..switch() });

        let out = patch(None, Some(GroupId::untrusted()), None).apply_to(&holed, &GroupId::built_in(), false);
        assert_eq!(out.unwrap(), switch());

        let refusal = patch(None, Some(GroupId("garage".into())), None)
            .apply_to(&switch(), &GroupId::built_in(), false)
            .unwrap_err();
        assert_eq!(refusal.code(), "no_such_group");
    }

    #[test]
    fn it_is_trusted_only_once_its_check_has_passed() {
        let trust = patch(None, None, Some(true));

        let refusal = trust.apply_to(&switch(), &GroupId::built_in(), false).unwrap_err();
        assert_eq!(refusal.code(), "not_checked");
        assert_eq!(
            refusal.message(),
            "The appliance hasn't read \"hall-switch\" over SNMP yet: set it up by hand and check it first, then \
             trust it."
        );

        let trusted = trust.apply_to(&switch(), &GroupId::built_in(), true).unwrap();
        assert_eq!(trusted, InfrastructureSpec { trusted: true, ..switch() });
        assert_eq!(trust.apply_to(&trusted, &GroupId::built_in(), false), Ok(trusted.clone()), "trusted already");
        assert_eq!(patch(None, None, Some(false)).apply_to(&trusted, &GroupId::built_in(), false), Ok(switch()));
    }

    #[test]
    fn a_revision_says_what_was_done_to_which_switch_or_access_point() {
        let item = switch();
        let renamed = InfrastructureSpec { name: "Hall switch".into(), ..item.clone() };
        let holed = InfrastructureSpec { group: GroupId::black_hole(), ..item.clone() };
        let trusted = InfrastructureSpec { trusted: true, ..item.clone() };
        let access_point = InfrastructureSpec { kind: InfrastructureKind::AccessPoint, ..item.clone() };

        assert_eq!(renamed.summary_since(&item, "Untrusted"), "Renamed switch \"hall-switch\" to \"Hall switch\"");
        assert_eq!(holed.summary_since(&item, "Black hole"), "Moved switch \"hall-switch\" to Black hole");
        assert_eq!(trusted.summary_since(&item, "Untrusted"), "Trusted switch \"hall-switch\"");
        assert_eq!(item.summary_since(&trusted, "Untrusted"), "Stopped trusting switch \"hall-switch\"");
        assert_eq!(
            InfrastructureSpec { trusted: true, ..renamed.clone() }.summary_since(&item, "Untrusted"),
            "Renamed switch \"hall-switch\" to \"Hall switch\" and trusted it"
        );
        assert_eq!(access_point.summary_since(&access_point, "Untrusted"), "Named access point \"hall-switch\"");
    }
}
