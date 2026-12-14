use serde::{Deserialize, Serialize};

use crate::state::AccountId;

/// A revision's number: 1 for the one Activate made, then one more for each revision after it.
/// Numbers are never used again. Clients see it as a string, as every resource's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, utoipa::ToSchema)]
#[schema(value_type = String, example = "1")]
pub struct RevisionId(pub u64);

impl Serialize for RevisionId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

/// Read as clients write it: a string, such as `"4"`.
impl<'de> Deserialize<'de> for RevisionId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map(RevisionId).map_err(|_| serde::de::Error::custom(format!("{text:?} is no revision's id")))
    }
}

/// How many revisions a list of them holds at most: the newest, and the page before a given one
/// after that. History grows with every change, and a phone needs only the latest of it at once.
pub const REVISIONS_PER_PAGE: usize = 100;

/// A revision: the appliance's whole state as anyone set it, saved when a change was applied, with
/// when, who and a summary. History starts at Activate, which makes revision 1. The state it holds
/// stays in the store (a rollback returns to it); clients see what happened.
///
/// It has no `spec`: nobody sets a revision, the appliance records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Revision {
    pub id: RevisionId,
    pub status: RevisionStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct RevisionStatus {
    /// When the change was applied, by the appliance's clock.
    pub made_at: jiff::Timestamp,
    /// Who made it; null when the appliance made it by itself, such as the revert of a change nobody
    /// confirmed.
    pub made_by: Option<Author>,
    /// What changed, in a few words, as the list of revisions shows it.
    #[schema(example = "Activated")]
    pub summary: String,
    /// Whether the appliance is set up now exactly as at this revision: everything anyone set is as
    /// it was then. Rolling back to it would change nothing, so it is refused. Always true of the
    /// newest, and of an older one whose state a later change brought back.
    pub same_as_now: bool,
}

/// Who made a change: the account, and the kind of client it came through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Author {
    pub account: AccountId,
    pub via: Via,
}

/// The kind of client a change came through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// A browser signed in with its session cookie: the web UI.
    Web,
    /// An AI agent, through the MCP server. (Agents link with map 2; none can yet.)
    Agent,
    /// The command line: with a bearer token (none can yet), or on the box itself, the debug image's
    /// reset of the admin password (ADR 0008).
    Cli,
}

impl Via {
    /// How the store writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Via::Web => "web",
            Via::Agent => "agent",
            Via::Cli => "cli",
        }
    }

    /// The kind the store wrote as `text`, if it is one.
    pub fn parse(text: &str) -> Option<Via> {
        [Via::Web, Via::Agent, Via::Cli].into_iter().find(|via| via.as_str() == text)
    }
}
