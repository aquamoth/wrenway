//! The settings a plugin declares in its manifest. The core draws them, checks what the owner sets
//! and keeps it; the plugin gets the outcome ([`effective`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::one_line;

/// The longest text a setting takes, in characters.
pub const MOST_TEXT: usize = 1000;

/// One setting: `{"name": "greeting", "label": "Greeting", "kind": "text", "default": "Hello"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    /// Its name in the settings: 1 to 32 of `a-z`, `0-9`, `_` and `-`, starting with a letter. A
    /// setting that keeps its name keeps its value from version to version.
    pub name: String,
    /// What the owner reads beside it.
    pub label: String,
    #[serde(flatten)]
    pub kind: Kind,
    /// Its value until the owner sets it: one of its kind.
    pub default: Value,
}

/// What a setting is, and so what its value is in JSON. One more kind raises the plugin interface's
/// version (`wrenway_plugin::INTERFACE`): a router that doesn't know it can't read the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Kind {
    /// On or off: `true` or `false`.
    Switch,
    /// One line of text, which may be empty.
    Text,
    /// One of `options`: its `value`.
    Choice { options: Vec<Choice> },
    /// A set of access groups: an array of their ids. Which groups there are is the core's to
    /// check.
    Groups,
}

/// One option of a choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

impl Setting {
    /// Whether `value` is one of this setting's, and why not.
    pub fn check(&self, value: &Value) -> Result<(), String> {
        let is = |ok: bool, what: &str| if ok { Ok(()) } else { Err(format!("{} takes {what}", self.name)) };
        match &self.kind {
            Kind::Switch => is(value.is_boolean(), "true or false"),
            Kind::Text => is(
                value.as_str().is_some_and(|t| t.chars().count() <= MOST_TEXT && !t.chars().any(char::is_control)),
                &format!("one line of text, of at most {MOST_TEXT} characters"),
            ),
            Kind::Choice { options } => {
                is(options.iter().any(|o| Some(o.value.as_str()) == value.as_str()), "one of its options")
            }
            Kind::Groups => {
                let ids: Option<Vec<&str>> = value.as_array().and_then(|ids| ids.iter().map(Value::as_str).collect());
                let different = |ids: &[&str]| ids.iter().collect::<BTreeSet<_>>().len() == ids.len();
                is(ids.is_some_and(|ids| different(&ids)), "access groups, each once")
            }
        }
    }

    /// Whether a manifest may declare it.
    fn check_itself(&self) -> Result<(), String> {
        let Setting { name, label, kind, default } = self;
        let plain = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-');
        if !(1..=32).contains(&name.len())
            || !name.starts_with(|c: char| c.is_ascii_lowercase())
            || !name.bytes().all(plain)
        {
            return Err(format!("{name:?} is no setting's name: 1 to 32 of a-z, 0-9, _ and -, starting with a letter"));
        }
        if !one_line(label, 60) {
            return Err(format!("the setting {name} has no label of one line and at most 60 characters"));
        }
        if let Kind::Choice { options } = kind {
            let values: BTreeSet<_> = options.iter().map(|o| &o.value).collect();
            if options.is_empty() || values.len() != options.len() {
                return Err(format!("the setting {name} has no options, or one twice"));
            }
            if !options.iter().all(|o| one_line(&o.label, 60) && one_line(&o.value, 60)) {
                return Err(format!("an option of the setting {name} isn't one line of at most 60 characters"));
            }
        }
        self.check(default).map_err(|e| format!("a default that isn't its setting's: {e}"))
    }
}

/// Whether a manifest may declare `settings`, and why not.
pub fn check(settings: &[Setting]) -> Result<(), String> {
    let mut names = BTreeSet::new();
    settings.iter().try_for_each(|setting| {
        setting.check_itself()?;
        names.insert(&setting.name).then_some(()).ok_or(format!("two settings are named {}", setting.name))
    })
}

/// `settings` as the HAL tells them to the core, each as the manifest has it.
pub fn to_json(settings: &[Setting]) -> Vec<Value> {
    settings.iter().map(|s| serde_json::to_value(s).expect("a setting always serializes")).collect()
}

/// The settings the HAL told ([`to_json`]), checked.
pub fn from_json(settings: &[Value]) -> Result<Vec<Setting>, String> {
    let settings: Result<Vec<Setting>, _> = settings.iter().cloned().map(serde_json::from_value).collect();
    let settings = settings.map_err(|e| e.to_string())?;
    check(&settings)?;
    Ok(settings)
}

/// What a plugin runs with ([`effective`]), in the two parts it is sent as.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effective {
    /// Each switch, text and choice by its name.
    pub settings: BTreeMap<String, Value>,
    /// Each set of access groups by its setting's name: the groups' ids. The plugin is sent the groups
    /// themselves, which the core knows.
    pub groups: BTreeMap<String, Vec<String>>,
}

/// What a plugin that declares `settings` runs with, when the owner has set `stored`: each setting it
/// declares, at what the owner set, or at its default where they set nothing or something this
/// version doesn't take. What another version declared is left out, and stays in `stored` untouched.
pub fn effective(settings: &[Setting], stored: &BTreeMap<String, Value>) -> Effective {
    let mut effective = Effective::default();
    for setting in settings {
        let set = stored.get(&setting.name).filter(|value| setting.check(value).is_ok());
        let (name, value) = (setting.name.clone(), set.unwrap_or(&setting.default));
        if setting.kind == Kind::Groups {
            let ids = value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned);
            effective.groups.insert(name, ids.collect());
        } else {
            effective.settings.insert(name, value.clone());
        }
    }
    effective
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn setting(json: Value) -> Setting {
        serde_json::from_value(json).unwrap()
    }

    fn all() -> Vec<Setting> {
        vec![
            setting(json!({ "name": "greeting", "label": "Greeting", "kind": "text", "default": "Hello" })),
            setting(json!({ "name": "loud", "label": "Loud", "kind": "switch", "default": false })),
            setting(json!({
                "name": "end", "label": "Ends with", "kind": "choice", "default": "dot",
                "options": [{ "value": "dot", "label": "A full stop" }, { "value": "mark", "label": "An exclamation mark" }],
            })),
            setting(json!({ "name": "greeted", "label": "Greets", "kind": "groups", "default": [] })),
        ]
    }

    #[test]
    fn each_kind_reads_from_the_manifest_and_is_written_back_the_same() {
        assert_eq!(check(&all()), Ok(()));
        assert!(matches!(&all()[2].kind, Kind::Choice { options } if options.len() == 2));
        let written = serde_json::to_value(&all()[2]).unwrap();
        assert_eq!(setting(written.clone()), all()[2]);
        assert_eq!(written["kind"], "choice");
        assert!(
            serde_json::from_value::<Setting>(json!({ "name": "a", "label": "A", "kind": "date", "default": 1 }))
                .is_err()
        );
    }

    #[test]
    fn a_value_must_be_of_its_settings_kind() {
        let [text, switch, choice, groups] = <[Setting; 4]>::try_from(all()).unwrap();
        for (setting, good, bad) in [
            (
                &text,
                vec![json!("Hi"), json!(""), json!("å".repeat(MOST_TEXT))],
                vec![json!(1), json!(null), json!("two\nlines"), json!("a\u{0}"), json!("a".repeat(MOST_TEXT + 1))],
            ),
            (&switch, vec![json!(true), json!(false)], vec![json!("true"), json!(1), json!(null)]),
            (&choice, vec![json!("dot"), json!("mark")], vec![json!("other"), json!(""), json!(null), json!(["dot"])]),
            (
                &groups,
                vec![json!([]), json!(["home", "visitors"])],
                vec![json!("home"), json!([1]), json!(["home", "home"]), json!({})],
            ),
        ] {
            for value in good {
                assert_eq!(setting.check(&value), Ok(()), "{} = {value}", setting.name);
            }
            for value in bad {
                assert!(setting.check(&value).is_err(), "{} = {value}", setting.name);
            }
        }
    }

    #[test]
    fn a_manifest_may_not_declare_a_setting_that_breaks_the_rules() {
        let refused = |change: &dyn Fn(&mut Setting)| {
            let mut settings = all();
            change(&mut settings[0]);
            check(&settings).unwrap_err()
        };
        assert!(refused(&|s| s.name = "loud".into()).contains("two settings are named loud"));
        assert!(refused(&|s| s.name = "Greeting".into()).contains("no setting's name"));
        assert!(refused(&|s| s.name = "a".repeat(33)).contains("no setting's name"));
        assert!(refused(&|s| s.label = " ".into()).contains("no label"));
        assert!(refused(&|s| s.default = json!(1)).contains("default"));
        assert!(refused(&|s| s.kind = Kind::Choice { options: vec![] }).contains("no options"));
        let twice = Choice { value: "Hello".into(), label: "Hello".into() };
        assert!(
            refused(&|s| s.kind = Kind::Choice { options: vec![twice.clone(), twice.clone()] }).contains("one twice")
        );
    }

    #[test]
    fn the_settings_the_hal_tells_are_the_manifests() {
        assert_eq!(from_json(&to_json(&all())), Ok(all()));
        assert!(from_json(&[json!({ "name": "a" })]).is_err());
        assert!(from_json(&[to_json(&all()), to_json(&all())].concat()).unwrap_err().contains("two settings"));
    }

    #[test]
    fn a_plugin_gets_what_the_owner_set_and_the_default_of_the_rest() {
        let stored = BTreeMap::from([("loud".to_owned(), json!(true)), ("end".to_owned(), json!("mark"))]);
        let effective = effective(&all(), &stored);
        assert_eq!(json!(effective.settings), json!({ "greeting": "Hello", "loud": true, "end": "mark" }));
        assert_eq!(json!(effective.groups), json!({ "greeted": [] }));
    }

    #[test]
    fn a_set_of_access_groups_is_never_among_the_other_settings() {
        let stored = BTreeMap::from([("greeted".to_owned(), json!(["home", "visitors"]))]);
        let effective = effective(&all(), &stored);
        assert_eq!(effective.groups["greeted"], ["home", "visitors"]);
        assert!(!effective.settings.contains_key("greeted"));
    }

    #[test]
    fn a_plugin_never_gets_what_its_version_doesnt_know() {
        let stored = BTreeMap::from([
            ("of_another_version".to_owned(), json!("kept")),
            ("end".to_owned(), json!("an option that is gone")),
        ]);
        let effective = effective(&all(), &stored);
        assert!(!effective.settings.contains_key("of_another_version"));
        assert_eq!(effective.settings["end"], json!("dot"));
    }
}
