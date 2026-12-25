//! The plugin interface, `org.wrenway.Plugin1`: Varlink over the plugin's socket, where the plugin
//! listens and the core calls (`docs/design/plugins.md`).
//!
//! - **A plugin's program** implements [`Plugin`] and hands it to [`run`], which is all its `main`
//!   does:
//!
//!   ```no_run
//!   use wrenway_plugin::{Configuration, Info, Plugin, Status, async_trait};
//!
//!   struct Hello;
//!
//!   #[async_trait]
//!   impl Plugin for Hello {
//!       fn info(&self) -> Info {
//!           Info { id: "hello".into(), version: env!("CARGO_PKG_VERSION").into() }
//!       }
//!       async fn configure(&self, _: Configuration) -> Result<(), String> {
//!           Ok(())
//!       }
//!       async fn status(&self) -> Status {
//!           Status::well("Hello")
//!       }
//!   }
//!
//!   #[tokio::main]
//!   async fn main() -> std::process::ExitCode {
//!       wrenway_plugin::run(Hello).await
//!   }
//!   ```
//!
//! - **The core** calls it through a [`Client`], which believes nothing: each call has a time limit,
//!   each answer a size limit, and what a person will read is cleaned first.
//!
//! The interface has one version, [`INTERFACE`], which says what may be added within it.
//!
//! The fields of the types that cross the socket are commented with `//`, not `///`, as in the HAL
//! contract (`crates/hal`): zlink 0.9 puts field doc comments where `varlinkctl introspect` can't
//! parse the interface description.

mod client;
mod server;
mod shown;

use std::collections::BTreeMap;

pub use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use client::{CALL_TIME_LIMIT, CallError, Client, MOST_ANSWER};
pub use server::{Plugin, listen, run, serve};
pub use shown::{MOST_HOW, MOST_LISTS, MOST_STEPS, MOST_TEXT, MOST_URL};
pub use wrenway_varlink::{Endpoint, Listener};

/// The version of the interface a plugin built with this crate speaks, as its manifest says it.
///
/// Within a version there are only additions that an older core, or an older plugin, passes over: a new
/// field that may be left out, in what crosses the socket or in the manifest, and a new call. Anything
/// else raises it, for an older core could read none of what the plugin says: a new [`Health`], and in
/// the manifest a new kind of setting. The index then keeps the plugin from a router that is too old for
/// it, instead of the router refusing its file.
///
/// Version 2 is version 1 whose manifest says what the plugin needs of the router
/// (`wrenway_plugin_file::Needs`), which a router of version 1 would pass over.
///
/// Version 3 is version 2 whose status says what names to refuse ([`Status::filter`]), which a router of
/// version 2 would pass over, and so refuse none. Only a plugin that filters names needs to say it speaks 3.
pub const INTERFACE: u32 = 3;

/// The versions of the interface this core calls: a plugin that speaks another isn't offered.
pub const INTERFACES: &[u32] = &[1, 2, INTERFACE];

/// The interface's name on the socket.
const NAME: &str = "org.wrenway.Plugin1";

/// Which plugin answers, and which version of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Info {
    // The plugin's id, as its manifest says it: `tailscale`.
    pub id: String,
    // Its version, as its manifest says it: `1.2.0`.
    pub version: String,
}

/// What a plugin runs with: every setting its manifest declares, at what the owner set or at its
/// default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Configuration {
    // Each switch, text and choice by its name: `true`, a text, or the chosen option's value.
    #[serde(default)]
    pub settings: BTreeMap<String, Value>,
    // Each set of access groups by its setting's name: the groups the owner chose, as they are now.
    #[serde(default)]
    pub groups: BTreeMap<String, Vec<Group>>,
}

impl Configuration {
    /// Whether the switch `name` is on; off for one that isn't there.
    pub fn switch(&self, name: &str) -> bool {
        self.settings.get(name).and_then(Value::as_bool).unwrap_or_default()
    }

    /// The text `name`, or the value of the option chosen for the choice `name`; empty for one that
    /// isn't there.
    pub fn text(&self, name: &str) -> &str {
        self.settings.get(name).and_then(Value::as_str).unwrap_or_default()
    }

    /// The access groups chosen for the setting `name`; none for one that isn't there.
    pub fn groups(&self, name: &str) -> &[Group] {
        self.groups.get(name).map_or(&[], Vec::as_slice)
    }
}

/// An access group the owner chose for a plugin: the core tells it of no other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Group {
    // The group's id, the same however it is renamed: `home`.
    pub id: String,
    // Its name, as the owner reads it.
    pub name: String,
    // Its devices' subnets now, as in `192.0.2.0/24`. The router has the first address of each.
    pub subnets: Vec<String>,
}

/// How a plugin is, for the owner to see.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Status {
    // Whether it is well.
    pub health: Health,
    // What to show, in a few words: `Connected`. The core shows one line of at most 100 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    // Where the owner goes to do what the plugin needs: `Sign in`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
    // What the owner does to set it up, in order, those done included; none for a plugin that needs
    // nothing done. The first that isn't done is the next one, and `link` is its button.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    // The names the router is to refuse some access groups; none for a plugin that filters none. The
    // router goes by it until the plugin says another or is removed, also while it doesn't run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Filter>,
}

impl Status {
    /// All is well, and `text` says how.
    pub fn well(text: impl Into<String>) -> Self {
        Status { health: Health::Well, text: Some(text.into()), link: None, steps: vec![], filter: None }
    }

    /// The owner has something to do, and `text` says what.
    pub fn attention(text: impl Into<String>) -> Self {
        Status { health: Health::Attention, ..Status::well(text) }
    }

    /// Something is wrong, and `text` says what.
    pub fn problem(text: impl Into<String>) -> Self {
        Status { health: Health::Problem, ..Status::well(text) }
    }

    /// The same, with a link the owner follows.
    pub fn with_link(self, label: impl Into<String>, url: impl Into<String>) -> Self {
        Status { link: Some(Link { label: label.into(), url: url.into() }), ..self }
    }

    /// The same, with the steps to set it up.
    pub fn with_steps(self, steps: Vec<Step>) -> Self {
        Status { steps, ..self }
    }

    /// The same, with the names to refuse.
    pub fn with_filter(self, filter: Filter) -> Self {
        Status { filter: Some(filter), ..self }
    }
}

/// Which names the router refuses some access groups, and how it answers them otherwise. A plugin
/// only says it: the router fetches the lists by itself, every day, keeps the last ones it could use, and
/// has its own resolver go by them. Each name stands for every name under it too, and the nearest entry
/// to a name decides. What isn't a name, an address or an `https` URL is passed over.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Filter {
    // The setting, a set of access groups, that says which groups it is for. The router goes by the
    // setting itself, so a group the owner takes out is out at once.
    pub groups: String,
    // The lists of names to refuse, together at most a million names.
    #[serde(default)]
    pub lists: Vec<NameList>,
    // More names to refuse.
    #[serde(default)]
    pub refused: Vec<String>,
    // The names never refused for being on a list.
    #[serde(default)]
    pub allowed: Vec<String>,
    // The names answered as another.
    #[serde(default)]
    pub instead: Vec<Instead>,
    // The public IPv4 addresses the groups can't reach, such as resolvers that go by their address.
    #[serde(default)]
    pub unreachable: Vec<String>,
}

/// A list of names on the web: a text of one name a line, where a line that starts with `#` says nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct NameList {
    // Where it is, over HTTPS: the same list at each, and the next is tried when one doesn't answer.
    pub urls: Vec<String>,
}

/// Names that are answered as another is, as a search engine's are to keep its safe search on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Instead {
    pub names: Vec<String>,
    // The name they are answered as.
    pub by: String,
}

/// One step of setting a plugin up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Step {
    // What to do, or once it is done what came of it: `Approve Home in Tailscale`. One line, as the
    // status's text.
    pub text: String,
    pub done: bool,
    // How it is done, a line for each thing to press or choose: shown while it is the next one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub how: Vec<String>,
    // Where the owner sees that it works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
}

impl Step {
    /// The owner has `text` to do, `how` says.
    pub fn to_do<H: Into<String>>(text: impl Into<String>, how: impl IntoIterator<Item = H>) -> Self {
        Step { text: text.into(), done: false, how: how.into_iter().map(Into::into).collect(), link: None }
    }

    /// It is done, and `text` says what came of it.
    pub fn done(text: impl Into<String>) -> Self {
        Step { text: text.into(), done: true, how: vec![], link: None }
    }

    /// The same, with a link the owner tries it with.
    pub fn with_link(self, label: impl Into<String>, url: impl Into<String>) -> Self {
        Step { link: Some(Link { label: label.into(), url: url.into() }), ..self }
    }
}

/// Whether a plugin is well. One more here raises the interface's version ([`INTERFACE`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum Health {
    // It does what it should.
    Well,
    // It waits for the owner to do something.
    Attention,
    // Something is wrong.
    Problem,
}

/// A link for the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Link {
    // What the owner presses: `Sign in`.
    pub label: String,
    // Where it leads, over HTTPS: the core drops any other, and one over 2 KiB.
    pub url: String,
}
