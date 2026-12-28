use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use rexomp_agent::AgentKind;
use rexomp_client::lifecycle::TabFiles;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::ports::WorktreeEntry;
use rexomp_domain::state::{RexompTab, RexompTabStatus, State};
use rexomp_proto::rpc::{AgentReport, AgentStatus};
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_tui::data::SourceData;
use serde_json::{Value, json};

use super::host::DashHost;
use crate::cli::shared::Shared;

/// What `rexomp_tabs.active` shows of a rexompTab's agent.
struct TabActivity {
    status: &'static str,
    group: &'static str,
    activity: String,
    closed: bool,
}

impl DashHost {
    pub(super) fn rexomp_tabs_active(&self) -> Result<SourceData, String> {
        let state = self.state()?;
        let items = self
            .active_rows(&state)
            .into_iter()
            .map(|(_, row)| row)
            .collect();
        Ok(Self::records(items))
    }

    /// The active rexompTabs by creation, each child right after its parent, each with its
    /// `rexomp_tabs.active` row.
    fn active_rows<'s>(&self, state: &'s State) -> Vec<(&'s RexompTab, Value)> {
        let prs = self.prs();
        let worktrees = self.worktree_entries();
        let agents = self.agent_status();
        let now = SystemClock.millis();
        let mut rows: Vec<(&RexompTab, Value)> = state
            .rexomp_tabs
            .iter()
            .filter(|w| w.status != RexompTabStatus::Wrapped)
            .map(|w| {
                let block = w.block.clone().unwrap_or_default();
                let report = agents.report(&block);
                let TabActivity { status, group, activity, closed } = self.activity(w, &agents);
                let branch = Self::own_branch(w, &worktrees);
                (w, json!({
                    "slug": w.slug, "name": Self::listed_name(w), "type": w.kind, "title": w.title, "branch": branch,
                    "parent": w.parent, "status": status, "group": group, "dot": "●",
                    "pr": Self::get_pr_number(&prs, branch),
                    "pr_state": Self::pr_state(&prs, branch),
                    "tab": if closed { "closed" } else { "open" },
                    "age": now.saturating_sub(w.created_at) / 1000,
                    "model": w.model.clone().or_else(|| {
                        report.and_then(|r| r.transcript.as_deref()).or(w.session_file.as_deref()).and_then(|path| self.transcript_model(AgentKind::recorded(w.agent.as_deref()).ok()?, path))
                    }),
                    "activity": activity,
                    "rexomp_tab": Self::jump_target(w),
                    "block": block,
                    "created_at": w.created_at,
                }))
            })
            .collect();
        rows.sort_by_key(|(w, _)| w.created_at);
        Self::nest(rows)
    }

    /// What an agent says it does. An idle one may still name its last tool: agy reports nothing
    /// when it is interrupted.
    pub(super) fn reported_activity<'a>(status: &str, report: Option<&'a AgentReport>) -> &'a str {
        let idle = report.is_some_and(|r| r.state.as_deref() == Some("idle"));
        report
            .and_then(|r| r.activity.as_deref())
            .filter(|a| !a.is_empty() && !(idle && status == "idle"))
            .unwrap_or(if idle { "Idle" } else { "" })
    }

    /// A rexompTab's status, its group on the master dashboard and what its agent does.
    fn activity(&self, w: &RexompTab, agents: &AgentStatus) -> TabActivity {
        let block = w.block.as_deref().unwrap_or_default();
        let report = agents.report(block);
        let agent = report.and_then(|r| r.state.as_deref()).unwrap_or_default();
        let removing = w.wrap.is_some();
        let closed = Self::tab_closed(w);
        let status = if removing {
            "removing"
        } else if let Some(init) = self.read_init_state(&w.slug) {
            init
        } else {
            agents.get_state(block)
        };
        // rexomp 0.15's groups: Working, Waiting, Finished, Open, No tab, Removing.
        let group = if removing {
            "Removing"
        } else if closed {
            "No tab"
        } else if status == "waiting" {
            "Waiting"
        } else if status == "working" || status == "init" {
            "Working"
        } else if agent == "idle" {
            "Finished"
        } else {
            "Open"
        };
        let activity = if removing {
            "removing…".to_owned()
        } else if status == "waiting" {
            "Waits for your answer".to_owned()
        } else {
            Self::reported_activity(status, report).to_owned()
        };
        TabActivity {
            status,
            group,
            activity,
            closed,
        }
    }

    /// Each child row right after its parent's when the list holds the parent, in the parent's
    /// group so grouping keeps them together; the other rows keep their order.
    pub(super) fn nest(rows: Vec<(&RexompTab, Value)>) -> Vec<(&RexompTab, Value)> {
        let listed: std::collections::HashSet<&str> =
            rows.iter().map(|(w, _)| w.slug.as_str()).collect();
        let (mut children, top): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(w, _)| {
            w.parent
                .as_deref()
                .is_some_and(|parent| listed.contains(parent))
        });
        let mut nested = Vec::with_capacity(top.len() + children.len());
        for (parent, row) in top {
            let group = row.get("group").cloned();
            nested.push((parent, row));
            for (child, mut row) in children.extract_if(.., |(w, _)| {
                w.parent.as_deref() == Some(parent.slug.as_str())
            }) {
                if let (Some(group), Some(fields)) = (&group, row.as_object_mut()) {
                    fields.insert("group".to_owned(), group.clone());
                }
                nested.push((child, row));
            }
        }
        nested
    }

    /// The `session|window` a row's jump selects.
    fn jump_target(w: &RexompTab) -> String {
        format!(
            "{}|{}",
            w.rex_session.as_deref().unwrap_or_default(),
            w.window.as_deref().unwrap_or_default()
        )
    }

    fn tab_closed(w: &RexompTab) -> bool {
        w.tab_closed() || w.block.is_none()
    }

    /// The branch checked out in the rexompTab's worktree; none in place, where the main
    /// checkout's branch (and its PR) is not the tab's.
    pub(super) fn own_branch<'a>(w: &'a RexompTab, worktrees: &'a [WorktreeEntry]) -> &'a str {
        if w.in_place {
            ""
        } else {
            w.current_branch(worktrees)
        }
    }

    pub(super) fn rexomp_tabs_worktrees(&self) -> Result<SourceData, String> {
        let state = self.state()?;
        let status = self.agent_status();
        let items = self
            .active_rows(&state)
            .into_iter()
            .map(|(w, mut row)| {
                let report = status.report(w.block.as_deref().unwrap_or_default());
                if let (Value::Object(extra), Some(row)) =
                    (self.worktree_stats(w, report, &row), row.as_object_mut())
                {
                    row.extend(extra);
                }
                row
            })
            .collect();
        Ok(Self::records(items))
    }

    fn worktree_stats(
        &self,
        rexomp_tab: &RexompTab,
        report: Option<&AgentReport>,
        row: &Value,
    ) -> Value {
        let cwd = Path::new(&rexomp_tab.worktree);
        let base = &rexomp_tab.base;
        let (stat, behind) = if rexomp_tab.in_place {
            (String::new(), None)
        } else {
            self.git
                .rev_parse(cwd, &["HEAD", base])
                .and_then(|heads| {
                    self.stats
                        .get(cwd.to_owned(), format!("{base}\n{heads}"), || {
                            let stat = self
                                .git
                                .merge_base(cwd, "HEAD", base)
                                .and_then(|fork| self.git.shortstat(cwd, &fork))
                                .unwrap_or_default();
                            Ok(Arc::new((stat, self.behind(cwd, base))))
                        })
                })
                .map_or_else(
                    |_| (String::new(), Some(0)),
                    |stats| (stats.0.clone(), Some(stats.1)),
                )
        };
        let usage = report
            .and_then(|r| r.transcript.as_deref())
            .or(rexomp_tab.session_file.as_deref())
            .and_then(|path| {
                self.usage_of(
                    AgentKind::recorded(rexomp_tab.agent.as_deref()).ok()?,
                    Path::new(path),
                )
            })
            .map(|(tokens, cost)| Self::usage_text(tokens, cost));
        let task = (row.get("status").and_then(Value::as_str) == Some("working"))
            .then(|| {
                let mut todo = Vec::new();
                let todo_list = report.and_then(|r| r.todo.as_ref()).unwrap_or(&Value::Null);
                Self::tasks(todo_list, None, &mut todo);
                todo.into_iter()
                    .find(|item| matches!(item["status"].as_str(), Some("in_progress" | "current")))
                    .and_then(|item| item["content"].as_str().map(str::to_owned))
            })
            .flatten();
        let parts: Vec<(&str, &str)> = stat
            .trim()
            .split(", ")
            .filter_map(|part| part.split_once(' '))
            .collect();
        let count = |kind: &str| {
            parts
                .iter()
                .find(|(_, label)| label.starts_with(kind))
                .and_then(|(n, _)| n.parse::<u64>().ok())
                .unwrap_or(0)
        };
        let files = parts
            .first()
            .map(|(n, label)| format!("{n} {}", label.split(' ').next().unwrap_or("files")));
        json!({
            "task": task, "usage": usage, "behind": behind,
            "files": files, "added": files.as_ref().map(|_| count("insertion")),
            "deleted": files.as_ref().map(|_| count("deletion")),
            "worktree": rexomp_tab.worktree, "base": rexomp_tab.base,
        })
    }

    pub(super) fn rexomp_tabs_done(&self) -> Result<SourceData, String> {
        let state = self.state()?;
        let prs = self.prs();
        let worktrees = self.worktree_entries();
        let monday = Self::week_start();
        let mut rows: Vec<(&RexompTab, Value)> = state
            .rexomp_tabs
            .iter()
            .filter(|w| w.status == RexompTabStatus::Wrapped && w.wrapped_at.is_some_and(|at| at >= monday))
            .map(|w| {
                let wrapped = w.wrapped_at.unwrap_or(w.created_at);
                let branch = Self::own_branch(w, &worktrees);
                (w, json!({
                    "slug": w.slug, "name": Self::listed_name(w), "type": w.kind, "title": w.title, "branch": branch,
                    "parent": w.parent, "status": "wrapped", "dot": "●", "pr": Self::get_pr_number(&prs, branch), "pr_state": Self::pr_state(&prs, branch),
                    // Wrap closes the tab.
                    "tab": "closed",
                    "result": w.result.clone(),
                    "age": wrapped.saturating_sub(w.created_at) / 1000,
                    "model": w.model.clone().or_else(|| w.session_file.as_deref().and_then(|path| self.transcript_model(AgentKind::recorded(w.agent.as_deref()).ok()?, path))),
                    "wrapped_at": wrapped,
                    "rexomp_tab": Self::jump_target(w),
                }))
            })
            .collect();
        rows.sort_by_key(|(w, _)| std::cmp::Reverse(w.wrapped_at));
        let items = Self::nest(rows).into_iter().map(|(_, row)| row).collect();
        Ok(Self::records(items))
    }

    /// `[Type] Title`, else the slug.
    fn name(rexomp_tab: &RexompTab) -> String {
        if rexomp_tab.kind.is_empty() {
            rexomp_tab.slug.clone()
        } else {
            format!("[{}] {}", rexomp_tab.kind, rexomp_tab.title)
        }
    }

    /// The name in the master's lists: a child's is `↳ [Type] Title`.
    pub(super) fn listed_name(rexomp_tab: &RexompTab) -> String {
        match rexomp_tab.parent {
            Some(_) => format!("↳ {}", Self::name(rexomp_tab)),
            None => Self::name(rexomp_tab),
        }
    }

    /// The rexompTab's children, active and wrapped this week, with their last report.
    pub(super) fn rexomp_tab_children(&self) -> Result<SourceData, String> {
        let slug = self
            .slug
            .as_deref()
            .ok_or("no rexompTab: run the Work pane with --slug")?;
        let state = self.state()?;
        let monday = Self::week_start();
        let children: Vec<&RexompTab> = state
            .children(slug)
            .filter(|w| {
                w.status != RexompTabStatus::Wrapped || w.wrapped_at.is_some_and(|at| at >= monday)
            })
            .collect();
        if children.is_empty() {
            return Ok(SourceData::default());
        }
        let prs = self.prs();
        let worktrees = self.worktree_entries();
        let agents = self.agent_status();
        let slugs: Vec<&str> = children.iter().map(|w| w.slug.as_str()).collect();
        let mut reports = Inbox::newest_in(&self.dir, &InboxTarget::Tab(slug.to_owned()))
            .map(|messages| Self::last_reports(messages, &slugs))
            .unwrap_or_default();
        let items = children
            .iter()
            .map(|w| {
                let (status, closed) = if w.status == RexompTabStatus::Wrapped {
                    ("wrapped", true)
                } else {
                    let activity = self.activity(w, &agents);
                    (activity.status, activity.closed)
                };
                let branch = Self::own_branch(w, &worktrees);
                json!({
                    "slug": w.slug, "name": Self::name(w), "branch": branch,
                    "pr": Self::get_pr_number(&prs, branch),
                    "pr_state": Self::pr_state(&prs, branch),
                    "status": status, "dot": "●", "report": reports.remove(&w.slug),
                    "tab": if closed { "closed" } else { "open" },
                    "rexomp_tab": Self::jump_target(w),
                    "created_at": w.created_at,
                })
            })
            .collect();
        Ok(Self::records(items))
    }

    /// Inbox messages read at most per fetch to find the children's last reports.
    const REPORT_SCAN: usize = 200;

    /// The newest `report` of each child in its parent's inbox (`new`, `claimed`, `held`, `done`),
    /// on one line: the newest messages first, until every child has one.
    pub(super) fn last_reports(
        messages: impl Iterator<Item = InboxMessage>,
        children: &[&str],
    ) -> HashMap<String, String> {
        let mut reports = HashMap::new();
        for message in messages.take(Self::REPORT_SCAN) {
            if reports.len() == children.len() {
                break;
            }
            if message.kind == MessageKind::Report && children.contains(&message.from.as_str()) {
                reports
                    .entry(message.from)
                    .or_insert_with(|| Shared::collapse_whitespace(&message.text));
            }
        }
        reports
    }

    /// Monday 00:00 local, in Unix milliseconds.
    fn week_start() -> u64 {
        let now = jiff::ZonedDateTime::now();
        let days = i64::from(now.weekday().to_monday_zero_offset());
        now.start_of_day()
            .ok()
            .and_then(|start| start.checked_sub(jiff::Span::new().days(days)).ok())
            .map_or(0, |monday| {
                u64::try_from(monday.timestamp().as_millisecond()).unwrap_or(0)
            })
    }

    /// The rexompTab's task (its brief, one line), and what the Work pane's buttons need.
    pub(super) fn rexomp_tab_task(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let brief = self
            .full_state()?
            .memory
            .get(&TabFiles::brief(&rexomp_tab))
            .cloned()
            .unwrap_or_default();
        let task = brief
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect::<Vec<_>>()
            .join(" ");
        let (editor_label, editor_kind, editor_ready) = match &self.editor {
            Ok(editor) => (
                format!("Open in {}", editor.name),
                editor.kind.clone(),
                true,
            ),
            Err(_) => ("Set editor.command".to_owned(), "editor".to_owned(), false),
        };
        let mut data = Self::meta(json!({
            "kind": format!("[{}]", rexomp_tab.kind), "title": rexomp_tab.title,
            "branch": Self::own_branch(&rexomp_tab, &self.worktree_entries()), "in_place": rexomp_tab.in_place,
            "slug": rexomp_tab.slug, "block": rexomp_tab.block, "worktree": rexomp_tab.worktree,
            "base": rexomp_tab.base, "editor_label": editor_label, "editor_kind": editor_kind,
            "review_kind": if crate::cli::review::find_dinoculus().is_some() { "review" } else { editor_kind.as_str() },
            "editor_ready": editor_ready, "editor_problem": self.editor.as_ref().err(),
            "init_failed": self.read_init_state(&rexomp_tab.slug) == Some("init_failed"),
            "issue_url": rexomp_tab.links.first().map(|link| &link.url),
        }));
        if !task.is_empty() {
            data.items.push(
                json!({"line": task})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        Ok(data)
    }
}
