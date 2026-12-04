//! Inbox messages: create-only files in an inbox's `new/`, never intents (§6.4).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    Wrap,
    Item,
    Proposal,
    Plugin,
    /// A child rexompTab's `rexomp report` to its parent.
    Report,
    /// A parent's `rexomp tell` to one of its children.
    Tell,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct InboxMessage {
    pub id: String,
    pub kind: MessageKind,
    /// The sender: a slug, `dashboard`, a plugin, or `parent:<slug>` for a tell.
    pub from: String,
    pub text: String,
    /// For a wrap ping, `summaries/<slug>.md`.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}
