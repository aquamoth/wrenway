//! The routing rules. The HAL owns every rule but the kernel's three: its own are added when
//! missing, first, and every other one is deleted after, so moving the WAN's rule from one table to
//! another leaves no moment without a default route.

use std::collections::BTreeSet;

use crate::{
    readback::ip::{self, SeenRule},
    render::Rule,
    tools,
};

/// What to change in the rules.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    pub add: Vec<Rule>,
    pub delete: Vec<SeenRule>,
}

/// What to change so that `seen` becomes `ours` and the kernel's three.
pub fn plan(seen: &[SeenRule], ours: &BTreeSet<Rule>) -> Plan {
    let add = ours.iter().filter(|rule| !seen.iter().any(|s| s.plain().as_ref() == Some(*rule))).cloned().collect();
    let delete = seen
        .iter()
        .filter(|s| !s.is_the_kernels() && !s.plain().is_some_and(|rule| ours.contains(&rule)))
        .cloned()
        .collect();
    Plan { add, delete }
}

/// Brings the rules to `ours`.
pub async fn converge(ours: &BTreeSet<Rule>) -> Result<(), String> {
    let plan = plan(&ip::rules(&tools::run("ip", &["-j", "-N", "rule", "show"]).await?)?, ours);
    for rule in &plan.add {
        tracing::info!("adding rule {rule}");
        let mut args = args("add", rule.priority, rule.oif.as_deref(), Some(rule.table), rule.suppress_prefixlength);
        if let Some(mark) = rule.mark {
            args.extend(["fwmark".into(), format!("{mark:#x}/{mark:#x}")]);
        }
        tools::run("ip", &args).await?;
    }
    for rule in &plan.delete {
        tracing::info!("deleting rule {rule}");
        tools::run("ip", &args("del", rule.priority, None, rule.table, rule.suppress_prefixlength)).await?;
    }
    Ok(())
}

/// `ip rule ADD_OR_DEL priority P [oif I] [lookup T] [suppress_prefixlength N]`. A rule to delete
/// is named by what it has of those; the kernel deletes the first rule that matches.
fn args(verb: &str, priority: u32, oif: Option<&str>, table: Option<u32>, suppress: Option<u8>) -> Vec<String> {
    let mut args: Vec<String> = vec!["rule".into(), verb.into(), "priority".into(), priority.to_string()];
    if let Some(oif) = oif {
        args.extend(["oif".into(), oif.into()]);
    }
    if let Some(table) = table {
        args.extend(["lookup".into(), table.to_string()]);
    }
    if let Some(length) = suppress {
        args.extend(["suppress_prefixlength".into(), length.to_string()]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORDED: &str = include_str!("../../testdata/ip-rule.json");

    fn rule(priority: u32, table: u32) -> Rule {
        Rule::lookup(priority, table)
    }

    fn main_first() -> Rule {
        Rule { suppress_prefixlength: Some(0), ..rule(1000, 254) }
    }

    fn bound(port: u32) -> Rule {
        Rule { oif: Some(format!("wp{port}")), ..rule(1100 + port, 100 + port) }
    }

    #[test]
    fn the_same_rules_again_change_nothing() {
        let seen = ip::rules(RECORDED).unwrap();

        let plan = plan(&seen, &[main_first(), rule(1001, 101), bound(1), bound(3)].into());

        assert_eq!(plan, Plan::default());
    }

    #[test]
    fn moving_the_wan_adds_its_new_rule_and_deletes_the_old_one() {
        let seen = ip::rules(RECORDED).unwrap();

        let plan = plan(&seen, &[main_first(), rule(1001, 103), bound(1), bound(3)].into());

        assert_eq!(plan.add, [rule(1001, 103)]);
        assert_eq!(plan.delete.iter().map(SeenRule::plain).collect::<Vec<_>>(), [Some(rule(1001, 101))]);
    }

    #[test]
    fn a_rule_added_by_hand_is_deleted_and_the_kernels_three_stay() {
        let mut seen = ip::rules(RECORDED).unwrap();
        seen.extend(ip::rules(r#"[{"priority":500,"src":"all","fwmark":"0x1","table":"200"}]"#).unwrap());

        let plan = plan(&seen, &[main_first()].into());

        let deleted: Vec<u32> = plan.delete.iter().map(|r| r.priority).collect();
        assert_eq!(deleted, [1001, 1101, 1103, 500]);
        assert!(plan.add.is_empty());
    }

    #[test]
    fn the_rule_for_a_line_being_left_is_told_by_its_mark() {
        let leaving = Rule { mark: Some(0x4_0000), ..rule(999, 201) };
        let mut seen = ip::rules(RECORDED).unwrap();
        seen.extend(
            ip::rules(r#"[{"priority":999,"src":"all","fwmark":"0x40000","fwmask":"0x40000","table":"201"}]"#).unwrap(),
        );
        let others = [main_first(), rule(1001, 101), bound(1), bound(3)];

        let kept = plan(&seen, &others.iter().cloned().chain([leaving]).collect());
        let over = plan(&seen, &others.into());

        assert_eq!(kept, Plan::default());
        assert_eq!(over.delete.iter().map(|r| r.priority).collect::<Vec<_>>(), [999]);
    }

    #[test]
    fn a_rule_is_added_and_deleted_by_what_names_it() {
        assert_eq!(
            args("add", 1000, None, Some(254), Some(0)),
            ["rule", "add", "priority", "1000", "lookup", "254", "suppress_prefixlength", "0"]
        );
        assert_eq!(
            args("add", 1102, Some("wp2"), Some(102), None),
            ["rule", "add", "priority", "1102", "oif", "wp2", "lookup", "102"]
        );
        assert_eq!(args("del", 500, None, None, None), ["rule", "del", "priority", "500"]);
    }
}
