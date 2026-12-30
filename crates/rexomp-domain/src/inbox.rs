//! Inbox messages: create-only files in an inbox's `new/`, never intents (§6.4).

use std::path::{Component, Path, PathBuf};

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
    /// A parent's `rexomp tell` to one of its children, or a caller's `rexomp sub send` to its sub.
    Tell,
    /// A sub's end or question, to its caller: `from` is its [`label`](crate::state::Sub::label).
    Sub,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct InboxMessage {
    pub id: String,
    pub kind: MessageKind,
    /// The sender: a slug, `dashboard`, a plugin, or `parent:<slug>` or [`Self::CALLER`] for a tell.
    pub from: String,
    pub text: String,
    /// For a wrap ping, `summaries/<slug>.md`.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

impl MessageKind {
    pub fn name(self) -> &'static str {
        match self {
            MessageKind::Wrap => "wrap",
            MessageKind::Item => "item",
            MessageKind::Proposal => "proposal",
            MessageKind::Plugin => "plugin",
            MessageKind::Report => "report",
            MessageKind::Tell => "tell",
            MessageKind::Sub => "sub",
        }
    }
}

impl InboxMessage {
    /// `from` of what a caller sends to its sub.
    pub const CALLER: &str = "caller";

    pub fn ping_text(&self, memory: &Path, tab: bool) -> String {
        let reference = self
            .reference
            .as_deref()
            .filter(|reference| !reference.is_empty())
            .map(|reference| {
                if Self::is_url(reference) {
                    format!(" ({reference})")
                } else {
                    format!(
                        " ({})",
                        Self::joined(&memory.join(reference.trim_start_matches('/'))).display()
                    )
                }
            })
            .unwrap_or_default();
        let from = self.from.as_str();
        let parent = from
            .strip_prefix("parent:")
            .filter(|parent| !parent.is_empty());
        let trigger = from.strip_prefix("trigger:");
        let sender = if self.kind == MessageKind::Sub {
            format!(" from your subagent {from}")
        } else if self.kind == MessageKind::Tell && from == Self::CALLER {
            " from your caller".to_owned()
        } else if tab {
            match (parent, trigger) {
                (Some(parent), _) => format!(" from your parent tab {parent}"),
                _ if from == "master" => " from the master".to_owned(),
                (None, Some(trigger)) => format!(" from trigger {trigger}"),
                (None, None) => format!(" from your child tab {from}"),
            }
        } else {
            let trigger_agent = match self.kind {
                MessageKind::Report if from == "trigger" => Some(""),
                MessageKind::Report => trigger,
                _ => None,
            };
            let ask = if from == "ask" {
                Some("")
            } else {
                from.strip_prefix("ask:")
            };
            match (trigger_agent, ask) {
                (Some(""), _) => " from trigger agent".to_owned(),
                (Some(agent), _) => format!(" from trigger agent {agent}"),
                (None, None) => String::new(),
                (None, Some("")) => " from ask".to_owned(),
                (None, Some(ask)) => format!(
                    " from ask {ask} (its request: {})",
                    Self::joined(
                        &memory
                            .parent()
                            .unwrap_or(memory)
                            .join("asks")
                            .join(format!("{ask}.md").trim_start_matches('/'))
                    )
                    .display()
                ),
            }
        };
        format!(
            "REXOMP-PING {} {}{sender}: {}{reference}",
            self.id,
            self.kind.name(),
            self.text
        )
    }

    fn joined(path: &Path) -> PathBuf {
        path.components()
            .fold(PathBuf::new(), |mut joined, component| {
                match component {
                    Component::ParentDir => {
                        joined.pop();
                    }
                    Component::CurDir => {}
                    other => joined.push(other),
                }
                joined
            })
    }

    fn is_url(reference: &str) -> bool {
        reference.split_once("://").is_some_and(|(scheme, _)| {
            !scheme.is_empty() && scheme.bytes().all(|byte| byte.is_ascii_lowercase())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{InboxMessage, MessageKind};
    use crate::state::Sub;

    fn message(
        id: &str,
        kind: MessageKind,
        from: &str,
        text: &str,
        reference: Option<&str>,
    ) -> InboxMessage {
        InboxMessage {
            id: id.to_owned(),
            kind,
            from: from.to_owned(),
            text: text.to_owned(),
            reference: reference.map(str::to_owned),
        }
    }

    #[test]
    fn a_ping_starts_with_the_marker_and_joins_its_ref_to_memory() {
        let wrap = message(
            "01ABC",
            MessageKind::Wrap,
            "w",
            "w wrapped",
            Some("summaries/w.md"),
        );
        assert_eq!(
            wrap.ping_text(Path::new("/m"), false),
            "REXOMP-PING 01ABC wrap: w wrapped (/m/summaries/w.md)"
        );
    }

    #[test]
    fn a_url_ref_is_kept_as_is() {
        let item = message(
            "01ABD",
            MessageKind::Item,
            "trigger:t",
            "trigger t notify: x",
            Some("https://x/pull/1"),
        );
        assert_eq!(
            item.ping_text(Path::new("/m"), false),
            "REXOMP-PING 01ABD item: trigger t notify: x (https://x/pull/1)"
        );
    }

    #[test]
    fn in_a_tab_inbox_a_ping_names_the_child_or_the_parent() {
        let report = message("01R", MessageKind::Report, "c1", "PR merged", None);
        let memory = Path::new("/m");
        assert_eq!(
            report.ping_text(memory, true),
            "REXOMP-PING 01R report from your child tab c1: PR merged"
        );
        assert_eq!(
            message("01T", MessageKind::Tell, "parent:w1", "stop", None).ping_text(memory, true),
            "REXOMP-PING 01T tell from your parent tab w1: stop"
        );
        assert_eq!(
            message("01M", MessageKind::Tell, "master", "merge", None).ping_text(memory, true),
            "REXOMP-PING 01M tell from the master: merge"
        );
        assert_eq!(
            report.ping_text(memory, false),
            "REXOMP-PING 01R report: PR merged"
        );
    }

    #[test]
    fn in_the_masters_inbox_an_ask_report_names_the_ask_and_its_request() {
        let memory = Path::new("/s/memory");
        assert_eq!(
            message("01A", MessageKind::Report, "ask:01X", "spawn it", None)
                .ping_text(memory, false),
            "REXOMP-PING 01A report from ask 01X (its request: /s/asks/01X.md): spawn it"
        );
        assert_eq!(
            message("01B", MessageKind::Report, "ask", "spawn it", None).ping_text(memory, false),
            "REXOMP-PING 01B report from ask: spawn it"
        );
    }

    #[test]
    fn a_trigger_message_names_the_trigger() {
        assert_eq!(
            message("01G", MessageKind::Report, "trigger:x", "fix ready", None)
                .ping_text(Path::new("/s/memory"), false),
            "REXOMP-PING 01G report from trigger agent x: fix ready"
        );
        assert_eq!(
            message(
                "01H",
                MessageKind::Item,
                "trigger:x",
                "new review",
                Some("https://x/pull/1")
            )
            .ping_text(Path::new("/m"), true),
            "REXOMP-PING 01H item from trigger x: new review (https://x/pull/1)"
        );
    }

    #[test]
    fn a_sub_and_its_caller_are_named_the_same_in_every_inbox() {
        for tab in [false, true] {
            let ping = |kind, from, text| {
                message("01S", kind, from, text, None).ping_text(Path::new("/m"), tab)
            };
            assert_eq!(
                ping(
                    MessageKind::Sub,
                    "coder (k3x)",
                    "Fixed (/s/a.md). 1 still running."
                ),
                "REXOMP-PING 01S sub from your subagent coder (k3x): Fixed (/s/a.md). 1 still running."
            );
            assert_eq!(
                ping(MessageKind::Tell, InboxMessage::CALLER, "and the docs"),
                "REXOMP-PING 01S tell from your caller: and the docs"
            );
        }
    }

    #[test]
    fn a_sub_s_ping_quotes_its_title_and_an_old_record_has_none() {
        let ping = |title: Option<&str>| {
            let mut record = serde_json::json!({
                "id": "k3x", "name": "task", "caller": {"block": "b", "role": "master"},
                "agent": "omp", "write": true, "cwd": "/", "rex_session": "s",
                "status": "done", "started_at": 1,
            });
            if let Some(title) = title {
                record["title"] = title.into();
            }
            let sub: Sub = serde_json::from_value(record.clone()).unwrap();
            assert_eq!(serde_json::to_value(&sub).unwrap(), record);
            message("01S", MessageKind::Sub, &sub.label(), "Done.", None)
                .ping_text(Path::new("/m"), false)
        };
        assert_eq!(
            ping(Some("Fix \"parser\" tests")),
            "REXOMP-PING 01S sub from your subagent task \"Fix 'parser' tests\" (k3x): Done."
        );
        assert_eq!(
            ping(None),
            "REXOMP-PING 01S sub from your subagent task (k3x): Done."
        );
    }

    #[test]
    fn an_empty_ref_is_dropped_and_a_non_url_ref_is_normalized_under_memory() {
        let memory = Path::new("/m");
        assert_eq!(
            message("01E", MessageKind::Item, "x", "t", Some("")).ping_text(memory, false),
            "REXOMP-PING 01E item: t"
        );
        assert_eq!(
            message("01F", MessageKind::Item, "x", "t", Some("HTTP://x")).ping_text(memory, false),
            "REXOMP-PING 01F item: t (/m/HTTP:/x)"
        );
    }
}
