use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use wrenway_plugin_file::settings::{Choice, Kind, Setting};

use crate::{plugins::Offers, state::PluginId};

/// A plugin: one the owner installed, or one on offer (`docs/design/plugins.md`). What to show of it is
/// `status.stage`, with the fields that go with it: a client works out nothing by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Plugin {
    #[schema(value_type = String, example = "example")]
    pub id: PluginId,
    pub spec: PluginSpec,
    pub status: PluginStatus,
}

/// Whether the router has the list of the plugins on offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginOffers {
    pub offers: Offers,
}

/// What owners set of a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginSpec {
    /// Whether it is installed: `POST /plugins/{id}/install` installs it, and `DELETE /plugins/{id}`
    /// removes it.
    pub installed: bool,
    /// The settings an owner changed, by name, as given; `status.settings` has them all.
    #[schema(example = json!({ "greeting": "Hello" }))]
    pub settings: BTreeMap<String, Value>,
}

/// What the appliance knows of a plugin. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginStatus {
    /// Its name, as people read it: its id while the router knows no other.
    #[schema(example = "Example")]
    pub name: String,
    /// What it does, in one line; empty while the router doesn't know.
    #[schema(example = "Says hello, and counts how many times it has started.")]
    pub summary: String,
    pub stage: PluginStage,
    /// What it waits for, when nothing goes on until that changes: always with `waiting`, and with
    /// `updating` and `starting` when they are held up.
    #[schema(required = true)]
    pub waits_for: Option<PluginWait>,
    /// The version that runs, or that will once it can; null while the router has none.
    #[schema(required = true, example = "1.1.0")]
    pub version: Option<String>,
    /// The version on its way: being installed, or updated to and on trial. Of one on offer, the version
    /// that installing it brings. Null otherwise.
    #[schema(required = true)]
    pub to: Option<String>,
    /// How far installing or updating has come, 0 to 100, its trial included. Null at every other stage.
    #[schema(required = true)]
    pub percent: Option<u32>,
    /// The newer version `POST /plugins/{id}/update` brings, for the button; null when there is none.
    #[schema(required = true, example = "1.2.0")]
    pub update: Option<String>,
    /// The version whose update didn't work, so that `version` runs again: until a newer one has.
    #[schema(required = true)]
    pub failed: Option<String>,
    /// The last update that ended before its version ever ran: `version` runs on, and `update` offers that
    /// one still. Null once it is asked for again, or the router restarts.
    #[schema(required = true)]
    pub undone: Option<PluginUndone>,
    /// Why the plugin can't be installed or updated just now, in the words it would be refused with, or, at
    /// `needs_memory`, why it doesn't run; null while it can, or there is nothing to install or update to.
    #[schema(required = true, example = "Needs 40 MB more memory.")]
    pub ruled_out: Option<String>,
    /// What the plugin says of itself, at the stage `running`; null at every other.
    #[schema(required = true)]
    pub says: Option<PluginSays>,
    /// What it has the router refuse some access groups; null for a plugin that filters no names. It holds
    /// at every stage of an installed plugin.
    #[schema(required = true)]
    pub filter: Option<PluginFilter>,
    /// Whether it is installed and no longer on offer: it runs on, but is no longer updated. Told only
    /// from an index the router reached since it started.
    pub withdrawn: bool,
    /// Whether the version here was taken back by its makers: a newer one, once there is one, takes its
    /// place. Told only from an index the router reached since it started.
    pub version_withdrawn: bool,
    /// The plugin that took its place, when it is no longer on offer and has one.
    #[schema(required = true)]
    pub successor: Option<PluginSuccessor>,
    /// Every setting of the version here, in the order to show them: none while the router has no
    /// version of it.
    pub settings: Vec<PluginSetting>,
}

/// How a plugin is, for the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginStage {
    /// Not installed: it may be.
    OnOffer,
    /// Being fetched and unpacked, `percent` of it done.
    Installing,
    /// A newer version, `to`, is being fetched, or is on trial; `version` runs until then.
    Updating,
    /// It starts, or hasn't said yet how it is.
    Starting,
    /// It runs, and `says` is what it says.
    Running,
    /// It keeps stopping, or doesn't answer. It is started again and again.
    NotWorking,
    /// Its files aren't here, as after a restore, and `waits_for` is what they wait for.
    Waiting,
    /// Its files aren't here, and it is no longer on offer.
    Withdrawn,
    /// Its files aren't here, and every version of it is for other hardware than this router's.
    OtherHardware,
    /// No version of it fits this Wrenway: it needs a newer one.
    NeedsNewerWrenway,
    /// The only version there is couldn't be used: its file isn't what it should be. `POST
    /// /plugins/{id}/install` tries it again.
    Refused,
    /// There isn't room for it: it is stopped, or not installed, until there is.
    DiskFull,
    /// It doesn't fit in the router's memory beside the other plugins, as after a restore: it neither runs nor
    /// is fetched until it does. `ruled_out` says how much it lacks.
    NeedsMemory,
}

/// What a plugin waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginWait {
    /// The internet, or whatever else keeps its file or the list from being fetched. It is tried again by
    /// itself.
    Internet,
    /// Room on the disk.
    Room,
    /// The end of Wrenway's own trial, after an upgrade.
    WrenwayTrial,
    /// The router's hardware, which the appliance can't reach just now.
    Hardware,
}

/// An update that ended before its version ever ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginUndone {
    #[schema(example = "1.2.0")]
    pub version: String,
    pub why: PluginUndoneWhy,
}

/// Why an update ended before its version ever ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginUndoneWhy {
    /// Its file couldn't be fetched.
    NotFetched,
    /// There wasn't room for it on the disk.
    NoRoom,
    /// Its file isn't what it should be, or the box couldn't run it.
    NotUsable,
}

/// What a plugin says of itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginSays {
    pub health: PluginHealth,
    /// In a few words: one line of at most 100 characters, the plugin's own. Text, never markup.
    #[schema(required = true, example = "Connected")]
    pub text: Option<String>,
    /// Where the owner goes to do what it asks for: the next of `steps`, where it has any.
    #[schema(required = true)]
    pub link: Option<PluginLink>,
    /// What the owner does to set it up, in order, at most 20: the first that isn't `done` is the next
    /// one. Empty for a plugin that has none.
    pub steps: Vec<PluginStep>,
}

/// The names a plugin has the router refuse some access groups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginFilter {
    pub stage: PluginFilterStage,
    /// The ids of the access groups whose devices are refused them.
    #[schema(example = json!(["children"]))]
    pub groups: Vec<String>,
    /// How many names are on the lists that hold now.
    #[schema(example = 316000)]
    pub names: usize,
    /// When the oldest of those lists was fetched; null while the router has none.
    #[schema(required = true, value_type = Option<String>, format = DateTime, example = "2030-01-07T03:00:00Z")]
    pub fetched: Option<jiff::Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginFilterStage {
    /// No access group is chosen, so nothing is refused.
    Off,
    /// A list the router doesn't have is being fetched. The rest holds, and so do the lists it had in its
    /// place.
    Fetching,
    /// A list the router doesn't have couldn't be fetched, and is tried again. What holds is as while it is
    /// fetched.
    NotFetched,
    /// The router has all of it and is changing over to it: what held before does still.
    TakingEffect,
    /// All of it holds.
    On,
    /// The router couldn't take it: what held before does still. It is tried again.
    NotTaken,
}

/// One step of setting a plugin up, in the plugin's own words. Text, never markup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginStep {
    /// What to do, or once it is done what came of it: one line of at most 100 characters.
    #[schema(example = "Approve Home in Tailscale")]
    pub text: String,
    pub done: bool,
    /// How it is done, at most 5 such lines: to show while it is the next one.
    pub how: Vec<String>,
    /// Where the owner sees that it works.
    #[schema(required = true)]
    pub link: Option<PluginLink>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginHealth {
    /// It does what it should.
    Well,
    /// The owner has something to do.
    Attention,
    /// Something is wrong.
    Problem,
}

/// A link a plugin gives, always `https`. Show `host` beside it: where it leads is the plugin's word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginLink {
    #[schema(example = "Sign in")]
    pub label: String,
    #[schema(example = "https://example.com/sign-in")]
    pub url: String,
    #[schema(example = "example.com")]
    pub host: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginSuccessor {
    #[schema(value_type = String)]
    pub id: PluginId,
    pub name: String,
}

/// One setting of a plugin, as its version here declares it, with its value now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PluginSetting {
    #[schema(example = "greeting")]
    pub name: String,
    #[schema(example = "Greeting")]
    pub label: String,
    pub kind: PluginSettingKind,
    /// What a `choice` is one of; empty for every other kind.
    pub options: Vec<PluginOption>,
    /// Its value until an owner changes it: of its kind, as `value` is.
    pub default: Value,
    /// Its value now: what an owner set, or the default. Of a set of access groups, those there still
    /// are.
    pub value: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginSettingKind {
    /// On or off: true or false.
    Switch,
    /// One line of text.
    Text,
    /// One of `options`, by its `value`.
    Choice,
    /// A set of access groups: a list of their ids.
    Groups,
}

/// One option of a choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PluginOption {
    pub value: String,
    pub label: String,
}

impl PluginSetting {
    /// `setting`, at `value`.
    pub(crate) fn at(setting: &Setting, value: Value) -> Self {
        let (kind, options) = match &setting.kind {
            Kind::Switch => (PluginSettingKind::Switch, &[][..]),
            Kind::Text => (PluginSettingKind::Text, &[][..]),
            Kind::Choice { options } => (PluginSettingKind::Choice, options.as_slice()),
            Kind::Groups => (PluginSettingKind::Groups, &[][..]),
        };
        let option = |o: &Choice| PluginOption { value: o.value.clone(), label: o.label.clone() };
        PluginSetting {
            name: setting.name.clone(),
            label: setting.label.clone(),
            kind,
            options: options.iter().map(option).collect(),
            default: setting.default.clone(),
            value,
        }
    }
}
