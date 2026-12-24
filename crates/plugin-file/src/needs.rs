//! What a plugin needs of the router: its manifest and the index both say it, so that a router offers only
//! what it can run, and says what is missing for the rest.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The first version of the plugin interface whose plugins may need anything: a router that speaks only an
/// older one passes over what they need, so it must pass over them.
const SINCE: u32 = 2;

/// What a plugin needs. Whatever a later Wrenway adds has a name of its own here: this one takes a need it
/// doesn't know for one that isn't met ([`Needs::are_known`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Needs {
    /// None of a plugin older than needs: [`Needs::memory`] says what it counts for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    memory: Option<Memory>,
    /// The hardware it is for, any one of these: `raspberry-pi`. None: any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hardware: Vec<String>,
    /// The needs this version doesn't know.
    #[serde(flatten)]
    unknown: BTreeMap<String, Value>,
}

/// The memory a plugin takes, all its programs together, in MiB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    /// In ordinary use: the router sets this much aside for it.
    pub usual_mib: u32,
    /// The most it may use: it is ended when it takes more.
    pub most_mib: u32,
}

impl Memory {
    /// What a plugin that doesn't say counts for.
    const UNSAID: Memory = Memory { usual_mib: 256, most_mib: 256 };
}

impl From<Memory> for Needs {
    fn from(memory: Memory) -> Self {
        Needs { memory: Some(memory), ..Needs::default() }
    }
}

impl Needs {
    /// Whether it needs nothing, and so says nothing.
    pub(crate) fn are_none(&self) -> bool {
        *self == Needs::default()
    }

    /// The memory it takes.
    pub fn memory(&self) -> Memory {
        self.memory.unwrap_or(Memory::UNSAID)
    }

    /// Whether this version of Wrenway knows all it needs.
    pub fn are_known(&self) -> bool {
        self.unknown.is_empty()
    }

    /// Whether it is for a box that is `hardware`.
    pub fn is_for(&self, hardware: &[String]) -> bool {
        self.hardware.is_empty() || self.hardware.iter().any(|kind| hardware.contains(kind))
    }

    /// Whether a plugin of the interface `interface` may say these, and why not.
    pub(crate) fn check(&self, interface: u32) -> Result<(), String> {
        if interface < SINCE && !self.are_none() {
            return Err(format!("only a plugin of interface {SINCE} or later says what it needs"));
        }
        let Memory { usual_mib, most_mib } = self.memory();
        if usual_mib == 0 || usual_mib > most_mib {
            return Err(format!("it can't need {usual_mib} MiB of memory in ordinary use and {most_mib} at most"));
        }
        Ok(())
    }

    /// Whether a plugin's source may say these: it says how much memory it takes, and nothing misspelt.
    pub(crate) fn check_source(&self, interface: u32) -> Result<(), String> {
        if let Some(unknown) = self.unknown.keys().next() {
            return Err(format!("there is no need {unknown:?}"));
        }
        if interface >= SINCE && self.memory.is_none() {
            return Err("it doesn't say how much memory it needs".into());
        }
        self.check(interface)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn needs(json: Value) -> Needs {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_plugin_that_doesnt_say_counts_for_the_memory_each_had_before() {
        assert_eq!(needs(json!({})).memory(), Memory { usual_mib: 256, most_mib: 256 });
        assert_eq!(needs(json!({ "memory": { "usual_mib": 20, "most_mib": 80 } })).memory().usual_mib, 20);
    }

    #[test]
    fn it_is_for_any_one_of_the_hardware_it_names() {
        let pi = ["raspberry-pi".to_string()];
        assert!(needs(json!({})).is_for(&[]));
        assert!(needs(json!({ "hardware": ["raspberry-pi", "another"] })).is_for(&pi));
        assert!(!needs(json!({ "hardware": ["another"] })).is_for(&pi));
        assert!(!needs(json!({ "hardware": ["raspberry-pi"] })).is_for(&[]));
    }

    #[test]
    fn a_need_of_a_later_wrenway_is_kept_and_not_known() {
        let later = needs(json!({ "graphics": true }));
        assert!(!later.are_known());
        assert_eq!(serde_json::to_value(&later).unwrap(), json!({ "graphics": true }));
        assert_eq!(later.check(3), Ok(()), "a router reads it");
        assert!(later.check_source(3).unwrap_err().contains("graphics"), "and nobody writes it");
    }

    #[test]
    fn needs_that_make_no_sense_or_that_an_old_router_would_pass_over_are_refused() {
        let memory = |usual_mib, most_mib| Needs::from(Memory { usual_mib, most_mib });
        assert_eq!(memory(20, 80).check_source(2), Ok(()));
        assert_eq!(memory(80, 80).check_source(2), Ok(()));
        assert!(memory(0, 80).check(2).is_err());
        assert!(memory(81, 80).check(2).is_err());
        assert!(memory(20, 80).check(1).unwrap_err().contains("interface 2"));
        assert_eq!(Needs::default().check_source(1), Ok(()));
        assert!(Needs::default().check_source(2).unwrap_err().contains("how much memory"));
    }
}
