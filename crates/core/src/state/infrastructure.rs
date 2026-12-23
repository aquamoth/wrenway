use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Done, checked_name};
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
///
/// It is in no access group (#179): one nobody trusted yet has Untrusted's rules for its own traffic,
/// one trusted is in the Infrastructure network, and one in the Black hole is black-holed, whether
/// it is trusted or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfrastructureSpec {
    /// What it is, as it told from what it answered over SNMP. Nobody sets it.
    pub kind: InfrastructureKind,
    /// The name people know it by: the name it gave for itself, until people name it.
    pub name: String,
    /// Whether it is in the Black hole: everything it sends is logged and dropped, whatever its
    /// trust, which it keeps for when it is taken out again. Nothing is adopted in this build.
    pub black_hole: bool,
    /// Whether it is trusted, and so Reported: the household's, so the appliance reads it, answers
    /// its RADIUS requests and puts it in the Infrastructure network. The appliance shows it and
    /// reports what it can read from it, but never configures it: the owner sets it up by hand.
    pub trusted: bool,
    /// The ports whose PoE the owner turned off (#237), on an adopted switch whose driver sets PoE;
    /// every other port with PoE has it on.
    pub poe_off: BTreeSet<u32>,
    /// Whether the owner un-adopted it (#364): the appliance keeps the admin password it gave it, and
    /// sets nothing on it until the owner has it take it up again.
    pub unadopted: bool,
}

/// What people set for a switch or an access point, as the state document keeps it: everything in
/// its spec but its kind, which it tells over SNMP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InfrastructureIntent {
    pub name: String,
    // Documents from before #179 kept an access group, `group`, instead: migration 0011 turned the
    // Black hole's into this and dropped the rest.
    #[serde(default)]
    pub black_hole: bool,
    #[serde(default)]
    pub trusted: bool,
    /// The owner untrusted it (#208): one reached by cable, which is trusted from the moment it is
    /// found, stays untrusted until the owner trusts it again, heard again or after a restart. Left
    /// out of the document while it isn't set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub untrusted: bool,
    /// The ports whose PoE the owner turned off (#237). Left out of the document while there are none.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub poe_off: BTreeSet<u32>,
    /// The owner un-adopted it (#364). Left out of the document while it isn't set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unadopted: bool,
}

impl InfrastructureSpec {
    /// The spec of an item of `kind` whose intent is `intent`.
    pub fn of(kind: InfrastructureKind, intent: InfrastructureIntent) -> InfrastructureSpec {
        InfrastructureSpec {
            kind,
            name: intent.name,
            black_hole: intent.black_hole,
            trusted: intent.trusted,
            poe_off: intent.poe_off,
            unadopted: intent.unadopted,
        }
    }

    /// What people set in it, for the state document; whether the owner untrusted one reached by
    /// cable (`untrusted`) only the changeset knows, which knows how it is reached.
    pub fn intent(&self) -> InfrastructureIntent {
        InfrastructureIntent {
            name: self.name.clone(),
            black_hole: self.black_hole,
            trusted: self.trusted,
            untrusted: false,
            poe_off: self.poe_off.clone(),
            unadopted: self.unadopted,
        }
    }

    /// What changed from `before` to this spec, as a revision's summary says it. `black_hole` is the
    /// Black hole's name, which the owner may change.
    pub fn summary_since(&self, before: &InfrastructureSpec, black_hole: &str) -> String {
        let item = format!("{} \"{}\"", self.kind.word(), before.name);
        let mut done = Vec::new();
        if self.name != before.name {
            done.push(Done::renamed(&item, &self.name));
        }
        if self.black_hole != before.black_hole {
            done.push(match self.black_hole {
                true => {
                    Done { first: format!("Moved {item} to {black_hole}"), then: format!("moved it to {black_hole}") }
                }
                false => Done {
                    first: format!("Took {item} out of {black_hole}"),
                    then: format!("took it out of {black_hole}"),
                },
            });
        }
        if self.trusted != before.trusted {
            done.push(match self.trusted {
                true => Done { first: format!("Trusted {item}"), then: "trusted it".into() },
                false => Done { first: format!("Untrusted {item}"), then: "untrusted it".into() },
            });
        }
        if self.unadopted != before.unadopted {
            done.push(match self.unadopted {
                true => Done { first: format!("Un-adopted {item}"), then: "un-adopted it".into() },
                false => Done { first: format!("Adopted {item} again"), then: "adopted it again".into() },
            });
        }
        let turned = |on: bool| {
            let ports: Vec<u32> = match on {
                true => before.poe_off.difference(&self.poe_off).copied().collect(),
                false => self.poe_off.difference(&before.poe_off).copied().collect(),
            };
            let ports = match ports.as_slice() {
                [] => return None,
                [port] => format!("port {port}"),
                [first @ .., last] => {
                    let first: Vec<String> = first.iter().map(u32::to_string).collect();
                    format!("ports {} and {last}", first.join(", "))
                }
            };
            let turn = if on { "on" } else { "off" };
            Some(Done {
                first: format!("Turned PoE {turn} for {ports} of {item}"),
                then: format!("turned PoE {turn} for {ports}"),
            })
        };
        done.extend([turned(false), turned(true)].into_iter().flatten());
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
    /// `true` sends it to the Black hole: everything it sends is logged and dropped. `false` takes it
    /// out again, trusted or not as it was. A switch or an access point is in no access group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub black_hole: Option<bool>,
    /// `true` trusts it, which makes it Reported: it is the household's, so the appliance reads it
    /// over SNMP, answers its RADIUS requests and puts it in the Infrastructure network. It needs no
    /// check first: the check (`POST /infrastructure/{id}/check`) comes after, and confirms the hand
    /// setup. `false` untrusts it, a risky change from Activate on, since the port it is on loses its
    /// trunk: one reached by cable too, which then stays untrusted until it is trusted again (#208).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trusted: Option<bool>,
    /// PoE turned on (`true`) or off (`false`) per port, by the port's number (#237), on an adopted
    /// switch whose driver sets PoE (`status.adoption.sets_poe`); a port left out stays as it is.
    /// Off only on a port with PoE (`poe` of the port). Turning it off is a risky change from Activate
    /// on: what the port powers turns off, perhaps the device the caller is using too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<BTreeMap<String, bool>>, example = json!({ "3": false }))]
    pub poe: Option<BTreeMap<u32, bool>>,
    /// `false` un-adopts one the appliance adopted (#364): it sets nothing on it any more, and leaves
    /// its settings and its admin password as they are, which it goes on handing out. `true` takes one
    /// un-adopted up again as it is, with that password. One never adopted is adopted with `POST
    /// /infrastructure/{id}/adopt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted: Option<bool>,
}

impl InfrastructureSpecPatch {
    /// `spec` with this change made, or why it can't be.
    pub fn apply_to(&self, spec: &InfrastructureSpec) -> Result<InfrastructureSpec, Refusal> {
        let mut changed = spec.clone();
        if let Some(name) = &self.name {
            let whose = match spec.kind {
                InfrastructureKind::AccessPoint => "An access point's",
                _ => "A switch's",
            };
            changed.name = checked_name(name, whose)?;
        }
        if let Some(black_hole) = self.black_hole {
            changed.black_hole = black_hole;
        }
        if let Some(trusted) = self.trusted {
            changed.trusted = trusted;
        }
        if let Some(adopted) = self.adopted {
            changed.unadopted = !adopted;
        }
        for (port, on) in self.poe.iter().flatten() {
            match on {
                true => changed.poe_off.remove(port),
                false => changed.poe_off.insert(*port),
            };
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
            black_hole: false,
            trusted: false,
            poe_off: BTreeSet::new(),
            unadopted: false,
        }
    }

    fn patch(name: Option<&str>, black_hole: Option<bool>, trusted: Option<bool>) -> InfrastructureSpecPatch {
        InfrastructureSpecPatch {
            name: name.map(Into::into),
            black_hole,
            trusted,
            ..InfrastructureSpecPatch::default()
        }
    }

    #[test]
    fn a_new_name_is_trimmed_and_an_empty_or_too_long_one_is_refused_in_words_for_its_kind() {
        let renamed = patch(Some("  Hall switch "), None, None).apply_to(&switch());
        assert_eq!(renamed.unwrap().name, "Hall switch");

        for name in ["", "  ", &"x".repeat(MAX_NAME + 1)] {
            let refusal = patch(Some(name), None, None).apply_to(&switch()).unwrap_err();
            assert_eq!(refusal.code(), "invalid_name");
            assert_eq!(refusal.message(), "A switch's name needs 1 to 64 characters.");
        }
        let access_point = InfrastructureSpec { kind: InfrastructureKind::AccessPoint, ..switch() };
        let refusal = patch(Some(""), None, None).apply_to(&access_point).unwrap_err();
        assert_eq!(refusal.message(), "An access point's name needs 1 to 64 characters.");
    }

    #[test]
    fn it_goes_to_the_black_hole_and_comes_out_of_it_as_trusted_as_it_was() {
        let trusted = InfrastructureSpec { trusted: true, ..switch() };

        let holed = patch(None, Some(true), None).apply_to(&trusted).unwrap();
        assert_eq!(holed, InfrastructureSpec { black_hole: true, ..trusted.clone() });

        let out = patch(None, Some(false), None).apply_to(&holed);
        assert_eq!(out.unwrap(), trusted);
    }

    #[test]
    fn a_change_naming_an_access_group_is_refused_since_a_switch_is_in_none() {
        let refused = serde_json::from_value::<InfrastructureSpecPatch>(serde_json::json!({ "group": "home" }));

        assert!(refused.is_err());
    }

    #[test]
    fn a_document_from_before_keeps_reading_without_the_black_hole() {
        let intent: InfrastructureIntent =
            serde_json::from_value(serde_json::json!({ "name": "Hall switch" })).unwrap();

        assert_eq!(
            intent,
            InfrastructureIntent {
                name: "Hall switch".into(),
                black_hole: false,
                trusted: false,
                untrusted: false,
                poe_off: Default::default(),
                unadopted: false,
            }
        );
        let written = serde_json::to_value(&intent).unwrap();
        assert_eq!(
            written,
            serde_json::json!({ "name": "Hall switch", "black_hole": false, "trusted": false }),
            "untrusted left out"
        );
    }

    #[test]
    fn it_is_trusted_with_no_check_first_and_stops_being_trusted_on_request() {
        let trust = patch(None, None, Some(true));

        let trusted = trust.apply_to(&switch()).unwrap();
        assert_eq!(trusted, InfrastructureSpec { trusted: true, ..switch() });
        assert_eq!(trust.apply_to(&trusted), Ok(trusted.clone()), "trusted already");
        assert_eq!(patch(None, None, Some(false)).apply_to(&trusted), Ok(switch()));
    }

    #[test]
    fn poe_is_turned_off_and_on_per_port_and_a_revision_says_on_which_ports() {
        let poe = |ports: &[(u32, bool)]| InfrastructureSpecPatch {
            poe: Some(ports.iter().copied().collect()),
            ..InfrastructureSpecPatch::default()
        };
        let off = poe(&[(3, false), (5, false), (7, false)]).apply_to(&switch()).unwrap();
        assert_eq!(off.poe_off, [3, 5, 7].into());
        assert_eq!(
            off.summary_since(&switch(), "Black hole"),
            "Turned PoE off for ports 3, 5 and 7 of switch \"hall-switch\""
        );
        let on = poe(&[(5, true), (6, true)]).apply_to(&off).unwrap();
        assert_eq!(on.poe_off, [3, 7].into(), "port 6 was on already");
        assert_eq!(on.summary_since(&off, "Black hole"), "Turned PoE on for port 5 of switch \"hall-switch\"");
        let both = poe(&[(3, true), (4, false)]).apply_to(&off).unwrap();
        assert_eq!(
            both.summary_since(&off, "Black hole"),
            "Turned PoE off for port 4 of switch \"hall-switch\" and turned PoE on for port 3"
        );

        let written = serde_json::to_value(off.intent()).unwrap();
        assert_eq!(written["poe_off"], serde_json::json!([3, 5, 7]));
        assert_eq!(serde_json::to_value(switch().intent()).unwrap().get("poe_off"), None, "left out while none");
    }

    #[test]
    fn it_is_un_adopted_and_adopted_again_and_a_revision_says_so() {
        let adopted =
            |adopted| InfrastructureSpecPatch { adopted: Some(adopted), ..InfrastructureSpecPatch::default() };

        let let_go = adopted(false).apply_to(&switch()).unwrap();
        assert_eq!(let_go, InfrastructureSpec { unadopted: true, ..switch() });
        assert_eq!(let_go.summary_since(&switch(), "Black hole"), "Un-adopted switch \"hall-switch\"");
        assert_eq!(serde_json::to_value(let_go.intent()).unwrap()["unadopted"], serde_json::json!(true));

        let again = adopted(true).apply_to(&let_go).unwrap();
        assert_eq!(again, switch());
        assert_eq!(again.summary_since(&let_go, "Black hole"), "Adopted switch \"hall-switch\" again");
        assert_eq!(serde_json::to_value(again.intent()).unwrap().get("unadopted"), None, "left out while it isn't");
    }

    #[test]
    fn a_revision_says_what_was_done_to_which_switch_or_access_point() {
        let item = switch();
        let renamed = InfrastructureSpec { name: "Hall switch".into(), ..item.clone() };
        let holed = InfrastructureSpec { black_hole: true, ..item.clone() };
        let trusted = InfrastructureSpec { trusted: true, ..item.clone() };
        let access_point = InfrastructureSpec { kind: InfrastructureKind::AccessPoint, ..item.clone() };

        assert_eq!(renamed.summary_since(&item, "Black hole"), "Renamed switch \"hall-switch\" to \"Hall switch\"");
        assert_eq!(holed.summary_since(&item, "Black hole"), "Moved switch \"hall-switch\" to Black hole");
        assert_eq!(item.summary_since(&holed, "Black hole"), "Took switch \"hall-switch\" out of Black hole");
        assert_eq!(trusted.summary_since(&item, "Black hole"), "Trusted switch \"hall-switch\"");
        assert_eq!(item.summary_since(&trusted, "Black hole"), "Untrusted switch \"hall-switch\"");
        assert_eq!(
            InfrastructureSpec { trusted: true, ..renamed.clone() }.summary_since(&item, "Black hole"),
            "Renamed switch \"hall-switch\" to \"Hall switch\" and trusted it"
        );
        assert_eq!(access_point.summary_since(&access_point, "Black hole"), "Named access point \"hall-switch\"");
    }
}
