use std::collections::HashMap;
use std::path::PathBuf;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use toml_edit::{DocumentMut, Item, Table};

use crate::dashboard::Dashboard;
use crate::data::SourceData;
use crate::def::{DEFAULT, DefError, Definition, Definitions, LayerText};

pub struct PanelTemplate {
    pub name: &'static str,
    pub description: &'static str,
    pub toml: &'static str,
    pub panels: &'static [&'static str],
    pub since: &'static str,
    pub revision: u32,
    pub changes: &'static [(u32, &'static str)],
    pub overview: bool,
    sample: &'static str,
}

pub struct BuiltinPanel {
    pub id: &'static str,
    pub since: &'static str,
    pub revision: u32,
    pub changes: &'static [(u32, &'static str)],
}

pub const BUILTIN_PANELS: [BuiltinPanel; 18] = [
    BuiltinPanel {
        id: "status",
        since: "1.0.0-rc.1",
        revision: 2,
        changes: &[(
            2,
            "The status line shows `{ready|{ready} · }` (core.health field `ready`: \"ready worktree\" or \"preparing worktree\") before the active count",
        )],
    },
    BuiltinPanel {
        id: "version",
        since: "1.30.0",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "active",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "whats_new",
        since: "1.0.0-rc.2",
        revision: 4,
        changes: &[
            (
                2,
                "The table moved to the full-screen whats_new view (panel whats_new_full); this panel is now one `buttons` line, `n` \"✦ What's new · {meta.settings} settings · {meta.templates} templates\" running `rexomp whats-new --pane`, frame none, hide_when empty",
            ),
            (
                3,
                "The What's new button key is `f` instead of `n`, which the worktrees template's New worktree button uses",
            ),
            (
                4,
                "The What's new button hides while no setting or template is new (hide_when \"!meta.settings && !meta.templates\") and its label drops the leading ✦",
            ),
        ],
    },
    BuiltinPanel {
        id: "whats_new_full",
        since: "1.34.0",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "done",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "deploy",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "usage",
        since: "1.0.0-rc.1",
        revision: 2,
        changes: &[(
            2,
            "The panel shows every provider connected to omp: title \"³ usage\" instead of \"³ claude\", source \"plugin:usage/all\" instead of \"plugin:usage/claude\" (one card per provider account, 1 to 3 columns by width), and `header = \" {meta.account}\"` is removed (each card shows its account)",
        )],
    },
    BuiltinPanel {
        id: "work_buttons",
        since: "1.0.0-rc.1",
        revision: 5,
        changes: &[
            (
                2,
                "Without an editor, the `e` button Set editor.command is shown again and opens the onboarding's settings step (`rexomp onboard --pane --step settings --zoom`) instead of being hidden",
            ),
            (
                3,
                "The `v` Review button runs `rexomp review {slug} --diff both`, opening dinoculus on the Both diff",
            ),
            (
                4,
                "The `p` Open PR button (id `open_pr`) is removed: the PR section (panel pr_feedbacks) opens the PR from its title and its `p` key; the `p` Create PR button stays",
            ),
            (
                5,
                "An in-place rexompTab (`spawn.worktree = false`) has no Review or Rebase button: both get `'{source:rexomp_tab.task/meta.in_place}' != 'true'` in their `when` (Rebase's becomes `'{source:rexomp_tab.task/meta.in_place}' != 'true' && {source:git.commits/meta.behind} > 0`); Create PR and Address review already hide there since `rexomp_tab.pr` reports no PR",
            ),
        ],
    },
    BuiltinPanel {
        id: "children",
        since: "1.17.0",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "pr_feedbacks",
        since: "1.23.0",
        revision: 7,
        changes: &[
            (
                2,
                "The panel becomes the PR section: its title is styled parts `PR #{meta.number} · {meta.state} · {meta.feedbacks_total} feedbacks, {meta.feedbacks_open} open` with only the state colored by `meta.state` (open green, merged magenta, closed red); hide_when is \"meta.number == null\" with empty = \"\", so it shows whenever there is a PR, even with no feedback; a `w` Wrap button (same as work_buttons' wrap) shows when meta.state == 'merged'",
            ),
            (
                3,
                "The title says `1 feedback` instead of `1 feedbacks` (new source meta `feedbacks_plural`), and a PR with no feedback shows only the header, with no blank line under it",
            ),
            (
                4,
                "`PR #N` in the title opens the PR: the title's first part `{ text = \"PR #{meta.number} · \" }` becomes `{ text = \"PR #{meta.number}\", action = { action = \"open_url\", target = \"{meta.url}\" } }` then `{ text = \" · \" }`, and the panel gets `keys = { p = { action = \"open_url\", target = \"{meta.url}\" } }` (replacing work_buttons' Open PR button)",
            ),
            (
                5,
                "The title shows the PR's checks after its state: a part `{ text = \"{meta.checks_title| · {meta.checks_title}}\" }` is inserted after the state part, with new source meta `checks_title` (`checks ⏳ 3/7` while running, 3 of 7 passed; `checks ✅` when all passed; `checks ❌` when one failed; absent when the PR has no checks)",
            ),
            (
                6,
                "`PR #N` in the title is a compact `pr` button keyed `p`: the title's first part gets `kind = \"pr\"` and `key = \"p\"` (a title part with a kind and a text is drawn as a compact button of that kind, labeled with the text; its key is shown on the button and bound to its action), and the panel's `keys = { p = { action = \"open_url\", target = \"{meta.url}\" } }` is removed",
            ),
            (
                7,
                "The `z` row icon (open the file in the editor) is removed from feedback rows; `g` and `f` stay",
            ),
        ],
    },
    BuiltinPanel {
        id: "work",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "work_task",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "work_progress",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "work_screenshots",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "work_done",
        since: "1.0.0-rc.1",
        revision: 4,
        changes: &[
            (
                2,
                "The section shows the latest 10 commits and scrolls past them, with `… N more`",
            ),
            (
                3,
                "Commit rows show the short hash in light-green (local) or green (pushed, from the upstream's ahead count) and the subject in the default color, instead of all dark-gray: the section is a `table` with `hash` and `subject` columns, and the source `git.commits` gives `hash`, `subject` and `pushed` instead of `line`",
            ),
            (
                4,
                "The section hides for an in-place rexompTab (`spawn.worktree = false`), which has no branch: `hide_when = \"meta.in_place == true\"`, with `meta.in_place` from the source `git.commits`",
            ),
        ],
    },
    BuiltinPanel {
        id: "work_changes",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "work_tasks",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
    },
];

pub const TEMPLATES: [PanelTemplate; 4] = [
    PanelTemplate {
        name: "issues",
        description: "Your issues from the built-in issues plugin: a section per Notion source, the repo's GitHub issues and the PRs awaiting your review",
        toml: include_str!("templates/issues.toml"),
        panels: &["issues"],
        since: "1.0.0",
        revision: 5,
        changes: &[
            (
                2,
                "Each row shows how many days the issue or PR has been open (a `days` column, `{}d`)",
            ),
            (
                3,
                "The `w` row button is labeled Create tab instead of Start work",
            ),
            (
                4,
                "Each section shows at most 10 rows and scrolls past them, with `… N more`",
            ),
            (
                5,
                "A `v` row button after `w` reviews a review request in Dinoculus, only on review rows: `{ key = \"v\", label = \"Review\", kind = \"review\", row = true, action = \"run\", command = [\"rexomp\", \"review\", \"{url}\"], when = \"pr != null\" }`",
            ),
        ],
        overview: false,
        sample: include_str!("templates/issues.json"),
    },
    PanelTemplate {
        name: "worktrees",
        description: "RexompTabs grouped by state: branch, current task, diffstat, tokens and cost, commits behind main",
        toml: include_str!("templates/worktrees.toml"),
        panels: &["worktrees"],
        since: "1.0.0-rc.1",
        revision: 4,
        changes: &[
            (
                2,
                "A child rexompTab shows `↳ ` before its branch (`{parent|↳ }`), and rows are no longer sorted by `created_at`, so children follow their parent",
            ),
            (
                3,
                "Each row shows its PR after the branch (`{pr|  \u{f408} }{pr}`), colored by `pr_state`: OPEN green, MERGED magenta, CLOSED red",
            ),
            (
                4,
                "An in-place rexompTab (`spawn.worktree = false`) has no branch: its row shows its name instead (`{branch|{parent|↳ }{branch}|{name}}`), and the Remove buttons name it (`Wrap {branch|{branch}|{name}} as cancelled?`, `{slug}{branch| (branch {branch})}`)",
            ),
        ],
        overview: false,
        sample: include_str!("templates/worktrees.json"),
    },
    PanelTemplate {
        name: "actions",
        description: "A buttons bar for the top of the master dashboard: Settings (the onboarding's settings step), Ask (/rx-ask) and Edit dashboards (the dashboard agent)",
        toml: include_str!("templates/actions.toml"),
        panels: &["actions"],
        since: "1.0.0-rc.2",
        revision: 5,
        changes: &[
            (
                2,
                "The Customize button is removed, and the Settings button runs `rexomp onboard --pane --step settings` instead of sending /rx-config",
            ),
            (
                3,
                "The Settings button opens the onboarding pane zoomed (`--zoom`)",
            ),
            (
                4,
                "The `Edit dashboard via omp` button (`e`, `edit_dashboard`) is back between Ask and Settings; a copy still holding the old Customize button gets it relabeled `Edit dashboard via omp`",
            ),
            (
                5,
                "The Settings button comes first, before Ask, and the `Edit dashboard via omp` button is relabeled `Edit dashboards`; a copy still holding `Edit dashboard via omp` gets it relabeled",
            ),
        ],
        overview: true,
        sample: include_str!("templates/actions.json"),
    },
    PanelTemplate {
        name: "triggers",
        description: "Your triggers: id → action, next run countdown, events fired this session and the last error, and the files that do not load",
        toml: include_str!("templates/triggers.toml"),
        panels: &["triggers"],
        since: "1.6.0",
        revision: 11,
        changes: &[
            (
                2,
                "Each row shows the next run countdown and the fired count, and `→ {action}` replaces `{source} → {action}`",
            ),
            (
                3,
                "The last run and seen columns are removed, leaving next run and fired as the only droppable columns",
            ),
            (
                4,
                "Each trigger lists the events it fired under it: time → master · event title",
            ),
            (
                5,
                "A fired event shows its target (`event_target`) instead of always master",
            ),
            (6, "The empty hint has no leading space"),
            (
                7,
                "The list shows at most 10 rows and scrolls past them, with `… N more`",
            ),
            (
                8,
                "A `Create trigger` button opens the setup agent to create a temporary trigger, replacing the empty hint",
            ),
            (
                9,
                "The `Create trigger` button bar is replaced by a clickable `+` after the Triggers title; `c` still creates a trigger",
            ),
            (
                10,
                "The `+` after the Triggers title is an icon button (`kind = \"new\"` on the title part) instead of underlined text",
            ),
            (
                11,
                "The `+` after the Triggers title is violet like the title (`kind = \"trigger\"`) instead of teal",
            ),
        ],
        overview: true,
        sample: include_str!("templates/triggers.json"),
    },
];

const PREVIEW_VIEW: &str = "preview";

pub fn get_template(name: &str) -> Option<&'static PanelTemplate> {
    TEMPLATES.iter().find(|template| template.name == name)
}

pub fn get_outdated(
    installed: &[String],
    recorded: &HashMap<String, u32>,
) -> Vec<&'static PanelTemplate> {
    TEMPLATES
        .iter()
        .filter(|template| installed.iter().any(|name| name == template.name))
        .filter(|template| recorded.get(template.name).copied().unwrap_or(0) < template.revision)
        .collect()
}

impl PanelTemplate {
    pub fn load(&self) -> Result<Definition, Vec<DefError>> {
        let preview = format!(
            "[views.{PREVIEW_VIEW}]\nframe = \"rounded\"\nheader = {{ left = \" template {name} · sample data\" }}\n\n[[views.{PREVIEW_VIEW}.layouts]]\nwhen = \"true\"\nroot = {{ col = [{panels}] }}\n",
            name = self.name,
            panels = self
                .panels
                .iter()
                .map(|id| format!("\"{id}\""))
                .collect::<Vec<_>>()
                .join(", "),
        );
        Definitions::load(&[
            LayerText {
                file: None,
                text: DEFAULT.to_owned(),
            },
            LayerText {
                file: Some(PathBuf::from(format!("templates/{}.toml", self.name))),
                text: self.toml.to_owned(),
            },
            LayerText {
                file: None,
                text: preview,
            },
        ])
    }

    fn get_samples(&self) -> HashMap<String, SourceData> {
        serde_json::from_str(self.sample).unwrap_or_default()
    }

    pub fn build_preview(
        &self,
        width: u16,
        height: u16,
        now: u64,
    ) -> Result<Dashboard, Vec<DefError>> {
        let mut dash = Dashboard::new(self.load()?, PREVIEW_VIEW, "preview");
        let samples = self.get_samples();
        dash.sources(width, height).iter().for_each(|id| {
            dash.set_data(
                id,
                SourceData {
                    fetched_at: Some(now),
                    ..samples.get(id).cloned().unwrap_or_default()
                },
            )
        });
        let area = Rect::new(0, 0, width, height);
        dash.render(area, &mut Buffer::empty(area), now);
        dash.key("Tab");
        Ok(dash)
    }

    pub fn render_preview(
        &self,
        width: u16,
        height: u16,
        now: u64,
    ) -> Result<Buffer, Vec<DefError>> {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        self.build_preview(width, height, now)?
            .render(area, &mut buf, now);
        let used = (0..height)
            .rev()
            .find(|y| (0..width).any(|x| buf.cell((x, *y)).is_some_and(|c| c.symbol() != " ")))
            .map_or(0, |y| y + 1);
        let cells = usize::from(width) * usize::from(used);
        Ok(Buffer {
            area: Rect::new(0, 0, width, used),
            content: buf.content[..cells].to_vec(),
        })
    }
}

pub fn stage_templates(staged: &str, picked: &[&PanelTemplate]) -> Result<String, String> {
    let templates = picked
        .iter()
        .map(|template| {
            template
                .toml
                .parse::<DocumentMut>()
                .map_err(|e| format!("the {} template: {e}", template.name))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut doc = templates.iter().flat_map(get_entries).try_fold(
        staged
            .parse::<DocumentMut>()
            .map_err(|e| format!("the staged dashboard.toml: {e}"))?,
        add_missing,
    )?;
    let ids = picked
        .iter()
        .flat_map(|template| template.panels.iter().copied())
        .collect::<Vec<_>>();
    let master = doc
        .entry("views")
        .or_insert_with(get_implicit_table)
        .as_table_mut()
        .and_then(|views| {
            views
                .entry("master")
                .or_insert_with(get_implicit_table)
                .as_table_mut()
        })
        .ok_or("`views.master` is not a table in the staged dashboard.toml")?;
    let without_layouts = !master.contains_key("layouts");
    let layouts = match master.get_mut("layouts") {
        Some(layouts) => layouts,
        None => master
            .entry("layouts")
            .or_insert(get_default_master("layouts")?),
    };
    get_roots(layouts).into_iter().for_each(|root| {
        add_panels(root, &ids);
    });
    if without_layouts && !master.contains_key("panes") {
        master.insert("panes", get_default_master("panes")?);
    }
    if let Some(panes) = master.get_mut("panes").and_then(Item::as_value_mut) {
        add_panes(panes, picked);
    }
    let recorded = doc
        .entry("templates")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_mut()
        .ok_or("`templates` is not a table in the staged dashboard.toml")?;
    recorded.extend(
        picked
            .iter()
            .map(|template| (template.name, i64::from(template.revision))),
    );
    Ok(doc.to_string())
}

pub fn get_recorded(text: &str, table: &str) -> HashMap<String, u32> {
    text.parse::<DocumentMut>()
        .ok()
        .and_then(|doc| {
            doc.get(table)?.as_table().map(|table| {
                table
                    .iter()
                    .filter_map(|(name, item)| {
                        Some((name.to_owned(), u32::try_from(item.as_integer()?).ok()?))
                    })
                    .collect()
            })
        })
        .unwrap_or_default()
}

pub fn get_upgraded(before: &str, after: &str) -> Vec<String> {
    let old = get_recorded(before, "templates");
    let new = get_recorded(after, "templates");
    let panels = before
        .parse::<DocumentMut>()
        .ok()
        .and_then(|doc| {
            doc.get("panels")?
                .as_table()
                .map(|table| table.iter().map(|(id, _)| id.to_owned()).collect())
        })
        .unwrap_or_else(Vec::new);
    TEMPLATES
        .iter()
        .filter(|template| {
            new.get(template.name).copied().unwrap_or(0)
                > old.get(template.name).copied().unwrap_or(0)
        })
        .filter(|template| {
            old.contains_key(template.name)
                || template
                    .panels
                    .iter()
                    .all(|id| panels.iter().any(|panel| panel == id))
        })
        .map(|template| template.name.to_owned())
        .collect()
}

fn get_entries(doc: &DocumentMut) -> impl Iterator<Item = (&str, &str, &Item)> {
    doc.iter()
        .filter_map(|(group, item)| Some((group, item.as_table()?)))
        .flat_map(|(group, table)| table.iter().map(move |(key, item)| (group, key, item)))
}

fn add_missing(
    mut doc: DocumentMut,
    (group, key, item): (&str, &str, &Item),
) -> Result<DocumentMut, String> {
    doc.entry(group)
        .or_insert_with(get_implicit_table)
        .as_table_mut()
        .ok_or_else(|| format!("`{group}` is not a table in the staged dashboard.toml"))?
        .entry(key)
        .or_insert_with(|| to_appended(item));
    Ok(doc)
}

fn to_appended(item: &Item) -> Item {
    item.as_table().map_or_else(
        || item.clone(),
        |table| {
            let mut copy = table.clone();
            copy.set_position(None);
            copy.decor_mut().clear();
            Item::Table(copy)
        },
    )
}

fn get_implicit_table() -> Item {
    let mut table = Table::new();
    table.set_implicit(true);
    Item::Table(table)
}

fn get_default_master(key: &str) -> Result<Item, String> {
    DEFAULT
        .parse::<DocumentMut>()
        .map_err(|e| e.to_string())?
        .get("views")
        .and_then(|views| views.get("master"))
        .and_then(|master| master.get(key))
        .cloned()
        .ok_or_else(|| format!("the default dashboard has no master {key}"))
}

fn get_roots(layouts: &mut Item) -> Vec<&mut toml_edit::Value> {
    match layouts {
        Item::ArrayOfTables(tables) => tables
            .iter_mut()
            .filter_map(|table| table.get_mut("root").and_then(Item::as_value_mut))
            .collect(),
        Item::Value(toml_edit::Value::Array(array)) => array
            .iter_mut()
            .filter_map(|layout| layout.as_inline_table_mut()?.get_mut("root"))
            .collect(),
        _ => Vec::new(),
    }
}

fn add_panels(root: &mut toml_edit::Value, ids: &[&str]) -> bool {
    let missing = ids
        .iter()
        .copied()
        .filter(|id| !has_panel(root, id))
        .collect::<Vec<_>>();
    !missing.is_empty() && (add_after_active(root, &missing) || add_to_first_col(root, &missing))
}

fn add_panes(panes: &mut toml_edit::Value, picked: &[&PanelTemplate]) {
    let missing = picked
        .iter()
        .flat_map(|template| template.panels.iter().map(|id| (template.overview, *id)))
        .filter(|(_, id)| !has_panel(panes, id))
        .collect::<Vec<_>>();
    let group = match panes {
        toml_edit::Value::Array(array) => array.iter_mut().find_map(toml_edit::Value::as_array_mut),
        _ => None,
    };
    let grouped = group.is_some();
    if let Some(group) = group {
        group.extend(
            missing
                .iter()
                .filter(|(overview, _)| *overview)
                .map(|(_, id)| *id),
        );
    }
    let rest = missing
        .iter()
        .filter(|(overview, _)| !(grouped && *overview))
        .map(|(_, id)| *id)
        .collect::<Vec<_>>();
    if !rest.is_empty()
        && !add_after_active(panes, &rest)
        && let toml_edit::Value::Array(array) = panes
    {
        array.extend(rest.iter().copied());
    }
}

fn has_panel(value: &toml_edit::Value, id: &str) -> bool {
    match value {
        toml_edit::Value::Array(array) => array
            .iter()
            .any(|item| item.as_str() == Some(id) || has_panel(item, id)),
        toml_edit::Value::InlineTable(table) => table.iter().any(|(_, item)| has_panel(item, id)),
        _ => false,
    }
}

fn add_after_active(value: &mut toml_edit::Value, ids: &[&str]) -> bool {
    match value {
        toml_edit::Value::Array(array)
            if array.iter().any(|item| item.as_str() == Some("active")) =>
        {
            *array = array
                .iter()
                .flat_map(|item| {
                    let after = if item.as_str() == Some("active") {
                        ids
                    } else {
                        &[]
                    };
                    std::iter::once(item.clone())
                        .chain(after.iter().map(|id| toml_edit::Value::from(*id)))
                })
                .collect();
            true
        }
        toml_edit::Value::Array(array) => array.iter_mut().any(|item| add_after_active(item, ids)),
        toml_edit::Value::InlineTable(table) => table
            .iter_mut()
            .any(|(_, item)| add_after_active(item, ids)),
        _ => false,
    }
}

fn add_to_first_col(value: &mut toml_edit::Value, ids: &[&str]) -> bool {
    match value {
        toml_edit::Value::InlineTable(table) => match table.get_mut("col") {
            Some(toml_edit::Value::Array(col)) => {
                *col = col
                    .iter()
                    .cloned()
                    .chain(ids.iter().map(|id| toml_edit::Value::from(*id)))
                    .collect();
                true
            }
            _ => table
                .iter_mut()
                .any(|(_, item)| add_to_first_col(item, ids)),
        },
        toml_edit::Value::Array(array) => array.iter_mut().any(|item| add_to_first_col(item, ids)),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
