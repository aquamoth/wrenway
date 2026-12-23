use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
pub use wrenway_plugin_file::{PluginId, Version as PluginVersion};

use crate::refusal::Refusal;

/// A plugin the owner installed, as the state holds it. Which version runs isn't here: it is no
/// setting, so a rollback never changes it (`docs/design/plugins.md`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Plugin {
    /// What an owner changed, by the setting's name, as they gave it: a setting nobody changed isn't
    /// here, and one this version of the plugin doesn't know stays, for the version that does.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, Value>,
}

/// The settings of a plugin to change; any left out stay as they are.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PluginSpecPatch {
    /// Each setting by its name, with its new value, of the kind `status.settings` says: true or false
    /// (`switch`), a text (`text`), one option's `value` (`choice`), or a list of access groups' ids
    /// (`groups`). Null puts it back at its default.
    #[serde(default)]
    #[schema(value_type = Object, example = json!({ "greeting": "Hello", "sign_in": null }))]
    pub settings: BTreeMap<String, Option<Value>>,
}

/// No plugin `id` is installed, nor on offer.
pub(crate) fn no_plugin(id: &str) -> Refusal {
    Refusal::not_found("no_such_plugin", format!("There is no plugin {id}."))
}

/// The plugin id in `text`, as a path names it: what isn't one names no plugin.
pub fn plugin_id(text: &str) -> Result<PluginId, Refusal> {
    text.parse().map_err(|_| no_plugin(text))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::state::State;

    #[test]
    fn a_state_without_plugins_says_nothing_of_them_and_one_from_before_them_reads() {
        let written = serde_json::to_value(State::default()).unwrap();

        assert_eq!(written.get("plugins"), None);
        assert_eq!(serde_json::from_value::<State>(written).unwrap(), State::default());
    }

    #[test]
    fn a_plugin_is_kept_by_its_id_with_only_what_was_changed() {
        let mut state = State::default();
        state.plugins.insert("example".parse().unwrap(), Plugin::default());
        assert_eq!(serde_json::to_value(&state).unwrap()["plugins"], json!({ "example": {} }));

        let settings = BTreeMap::from([("greeting".to_owned(), json!("Hi"))]);
        state.plugins.insert("example".parse().unwrap(), Plugin { settings });
        let written = serde_json::to_value(&state).unwrap();
        assert_eq!(written["plugins"], json!({ "example": { "settings": { "greeting": "Hi" } } }));
        assert_eq!(serde_json::from_value::<State>(written).unwrap(), state);
    }

    #[test]
    fn what_isnt_a_plugins_id_names_no_plugin() {
        assert_eq!(plugin_id("example").unwrap().as_str(), "example");
        for text in ["", "../example", "Example", "a"] {
            assert_eq!(plugin_id(text).unwrap_err().code(), "no_such_plugin", "{text:?}");
        }
    }
}
