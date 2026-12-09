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

pub const BUILTIN_PANELS: [BuiltinPanel; 17] = [
    BuiltinPanel {
        id: "status",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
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
        revision: 1,
        changes: &[],
    },
    BuiltinPanel {
        id: "work_buttons",
        since: "1.0.0-rc.1",
        revision: 1,
        changes: &[],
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
        revision: 1,
        changes: &[],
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
        revision: 1,
        changes: &[],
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
        revision: 3,
        changes: &[
            (
                2,
                "Each row shows how many days the issue or PR has been open (a `days` column, `{}d`)",
            ),
            (
                3,
                "The `w` row button is labeled Create tab instead of Start work",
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
        revision: 3,
        changes: &[
            (
                2,
                "A child rexompTab shows `↳ ` before its branch (`{parent|↳ }`), and rows are no longer sorted by `created_at`, so children follow their parent",
            ),
            (
                3,
                "Each row shows its PR after the branch (`{pr|  \u{f408} }{pr}`), colored by `pr_state`: OPEN green, MERGED magenta, CLOSED red",
            ),
        ],
        overview: false,
        sample: include_str!("templates/worktrees.json"),
    },
    PanelTemplate {
        name: "actions",
        description: "A buttons bar for the top of the master dashboard: Ask (/rx-ask) and Settings (the onboarding's settings step)",
        toml: include_str!("templates/actions.toml"),
        panels: &["actions"],
        since: "1.0.0-rc.2",
        revision: 3,
        changes: &[
            (
                2,
                "The Customize button is removed, and the Settings button runs `rexomp onboard --pane --step settings` instead of sending /rx-config",
            ),
            (
                3,
                "The Settings button opens the onboarding pane zoomed (`--zoom`)",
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
        revision: 6,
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
mod tests {
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Color;

    use std::collections::HashMap;
    use toml_edit::{DocumentMut, Item};

    use super::{PREVIEW_VIEW, TEMPLATES, get_outdated, get_template, stage_templates};
    use crate::dashboard::{Dashboard, Request};
    use crate::def::{DEFAULT, Definitions, LayerText};
    use crate::text::{plain, width};

    const NOW: u64 = 1_764_590_400_000;

    #[test]
    fn every_template_validates_over_the_default() {
        TEMPLATES.iter().for_each(|template| {
            let def = template
                .load()
                .unwrap_or_else(|e| panic!("{}: {e:?}", template.name));
            assert!(
                template
                    .panels
                    .iter()
                    .all(|id| def.panels.contains_key(*id))
            );
        });
    }

    #[test]
    fn every_preview_fits_narrow_and_wide() {
        TEMPLATES.iter().for_each(|template| {
            [80u16, 130].into_iter().for_each(|columns| {
                let text = plain(&template.render_preview(columns, 60, NOW).unwrap());
                assert!(
                    text.lines().all(|line| width(line) <= usize::from(columns)),
                    "{}:\n{text}",
                    template.name
                );
                assert!(text.lines().count() > 3, "{}:\n{text}", template.name);
            })
        });
    }

    #[test]
    fn the_issues_preview_shows_every_section_and_indented_rows() {
        let text = plain(
            &get_template("issues")
                .unwrap()
                .render_preview(100, 60, NOW)
                .unwrap(),
        );
        [
            "│Stories",
            "│Feature feedback",
            "│GitHub · lempire/app",
            "│Review requests",
        ]
        .iter()
        .for_each(|heading| assert!(text.contains(heading), "{text}"));
        [
            "│  STORY-128 intercom#4821 Sequence stuck",
            "│  V2 resources: page mode for campaigns",
            "│  Export to CRM drops the custom fields",
            "│  #4312 Campaign stats double count replies",
            "│  #20198 V2 framework · @camille-ingouf",
        ]
        .iter()
        .for_each(|row| assert!(text.contains(row), "{text}"));
    }

    #[test]
    fn an_issues_source_turned_off_hides_its_section() {
        let mut dash = build_preview("issues");
        dash.set_data(
            "plugin:issues/github",
            serde_json::from_str(r#"{ "items": [], "meta": { "off": true } }"#).unwrap(),
        );
        let screen = render_screen(&mut dash);
        assert!(!screen.contains("GitHub"), "{screen}");
        assert!(screen.contains("Review requests"), "{screen}");
    }

    #[test]
    fn start_work_spawns_a_ticket_rexomp_tab_for_notion_and_github_rows_and_a_review_for_prs() {
        let mut dash = build_preview("issues");
        render_screen(&mut dash);
        dash.key("Tab");
        let mut requests = (0..10).map(|_| {
            render_screen(&mut dash);
            let request = dash.key("w");
            dash.key("Down");
            request
        });
        let spawn = |title: &str, branch: &str, url: &str| {
            Some(Request::SendToMaster(format!(
                "Spawn a rexompTab for \"{title}\" on the branch <type>/{branch}<slug>, picking the type and a short slug from the title, with the link {url} in its brief"
            )))
        };
        assert_eq!(
            requests.next().unwrap(),
            spawn(
                "intercom#4821 Sequence stuck in pending after CSV import",
                "story-128-",
                "https://www.notion.so/lempire/4821"
            )
        );
        assert_eq!(
            requests.next().unwrap(),
            spawn(
                "V2 resources: page mode for campaigns",
                "",
                "https://www.notion.so/lempire/v2-page-mode"
            )
        );
        let rest: Vec<Option<Request>> = requests.collect();
        assert!(rest.contains(&spawn(
            "Campaign stats double count replies",
            "4312-",
            "https://github.com/lempire/app/issues/4312"
        )));
        assert!(rest.contains(&Some(Request::SendToMaster(
            "Start a rexompTab on the review of PR #20198: V2 framework (https://github.com/lempire/app/pull/20198)".to_owned()
        ))));
    }

    #[test]
    fn the_worktrees_preview_groups_rows_and_shows_the_task_and_diffstat() {
        let text = plain(
            &get_template("worktrees")
                .unwrap()
                .render_preview(130, 60, NOW)
                .unwrap(),
        );
        ["Working", "Finished", "Open", "No tab"]
            .iter()
            .for_each(|group| assert!(text.contains(group), "{text}"));
        let row = |branch: &str| {
            text.lines()
                .find(|line| line.contains(branch))
                .unwrap_or_default()
                .to_owned()
        };
        assert!(
            row("fix/login-redirect").contains("· Run the e2e login tests"),
            "{text}"
        );
        assert!(
            row("fix/login-redirect").contains("4 files +120 -18"),
            "{text}"
        );
        assert!(
            row("fix/login-cookie").contains("  ↳ fix/login-cookie"),
            "{text}"
        );
        assert!(
            row("fix/login-redirect").contains("fix/login-redirect  \u{f408} #12 · Run"),
            "{text}"
        );
        assert!(
            row("feat/csv-import").contains("feat/csv-import · Map"),
            "{text}"
        );
    }

    #[test]
    fn the_worktrees_pr_number_is_colored_by_its_state() {
        let buf = get_template("worktrees")
            .unwrap()
            .render_preview(130, 60, NOW)
            .unwrap();
        let text = plain(&buf);
        let fg = |branch: &str, pr: &str| {
            let (y, line) = text
                .lines()
                .enumerate()
                .find(|(_, line)| line.contains(branch))
                .unwrap();
            let x = line[..line.find(pr).unwrap()].chars().count() as u16;
            buf[(x, y as u16)].fg
        };
        assert_eq!(fg("fix/login-redirect", "#12"), Color::Green);
        assert_eq!(fg("feat/v2-page-mode", "#9"), Color::Magenta);
    }

    fn build_preview(name: &str) -> Dashboard {
        let template = get_template(name).unwrap();
        let mut dash = Dashboard::new(template.load().unwrap(), PREVIEW_VIEW, "demo");
        template
            .get_samples()
            .into_iter()
            .for_each(|(id, sample)| dash.set_data(&id, sample));
        dash
    }

    fn render_screen(dash: &mut Dashboard) -> String {
        let area = Rect::new(0, 0, 130, 40);
        let mut buf = Buffer::empty(area);
        dash.render(area, &mut buf, NOW);
        plain(&buf)
    }

    #[test]
    fn the_actions_bar_sends_ask_to_the_master_and_opens_the_settings_step() {
        let text = plain(
            &get_template("actions")
                .unwrap()
                .render_preview(100, 20, NOW)
                .unwrap(),
        );
        ["Ask a", "Settings s"]
            .iter()
            .for_each(|label| assert!(text.contains(label), "{label}\n{text}"));
        let mut dash = build_preview("actions");
        render_screen(&mut dash);
        assert_eq!(
            dash.key("a"),
            Some(Request::SendToAgent {
                block: "b-1".to_owned(),
                text: "/rx-ask".to_owned(),
            })
        );
        assert!(matches!(
            dash.key("s"),
            Some(Request::Run { argv, pane: false, .. })
                if argv == ["rexomp", "onboard", "--pane", "--step", "settings", "--zoom"]
        ));
    }

    #[test]
    fn the_triggers_preview_shows_rows_and_load_errors_and_explains_the_feature_when_empty() {
        let text = plain(
            &get_template("triggers")
                .unwrap()
                .render_preview(130, 20, NOW)
                .unwrap(),
        );
        let row = |id: &str| {
            text.lines()
                .find(|line| line.contains(id))
                .unwrap_or_default()
                .to_owned()
        };
        assert!(row("pr-reviews").contains("pr-reviews → spawn"), "{text}");
        assert!(!row("pr-reviews").contains("builtin:"), "{text}");
        assert!(row("pr-reviews").contains("next in 1m"), "{text}");
        assert!(row("pr-reviews").contains("· 3 fired"), "{text}");
        assert!(!row("pr-reviews").contains("seen"), "{text}");
        assert!(
            row("Fix login redirect").contains("→ review-pr-22360 · Fix login redirect"),
            "{text}"
        );
        assert!(
            row("Typo in README").contains("→ master · Typo in README"),
            "{text}"
        );
        assert!(!row("notion-tickets").contains("fired"), "{text}");
        assert!(
            row("notion-tickets").contains("notion: 401 unauthorized"),
            "{text}"
        );
        assert!(
            row("slack").contains("unknown source builtin:slack.mentions"),
            "{text}"
        );
        let mut dash = build_preview("triggers");
        dash.set_data(
            "builtin:triggers",
            serde_json::from_str(r#"{ "items": [] }"#).unwrap(),
        );
        let screen = render_screen(&mut dash);
        assert!(screen.contains("rexomp trigger set <id>"), "{screen}");
    }

    #[test]
    fn a_worktree_without_a_tab_offers_respawn_instead_of_open_tab_on_t_and_enter() {
        let mut dash = build_preview("worktrees");
        render_screen(&mut dash);
        dash.key("Tab");
        let screen = render_screen(&mut dash);
        assert!(screen.contains("Open tab t"), "{screen}");
        assert!(!screen.contains("Respawn"), "{screen}");
        assert_eq!(dash.key("t"), Some(Request::Jump("rexomp|2".to_owned())));
        (0..5).for_each(|_| {
            dash.key("Down");
            render_screen(&mut dash);
        });
        let screen = render_screen(&mut dash);
        assert!(screen.contains("Respawn t"), "{screen}");
        assert!(!screen.contains("Open tab"), "{screen}");
        assert!(matches!(
            dash.key("t"),
            Some(Request::Run { argv, pane: false, .. }) if argv == ["rexomp", "respawn", "v2-page-mode"]
        ));
        assert!(matches!(
            dash.key("Enter"),
            Some(Request::Run { argv, pane: false, .. }) if argv == ["rexomp", "respawn", "v2-page-mode"]
        ));
    }

    #[test]
    fn every_preview_redrawn_over_itself_draws_button_edges_over_the_default_background() {
        TEMPLATES.iter().for_each(|template| {
            let area = Rect::new(0, 0, 77, 60);
            let mut preview = Buffer::empty(area);
            let mut dash = template.build_preview(77, 60, NOW).unwrap();
            dash.render(area, &mut preview, NOW);
            dash.render(area, &mut preview, NOW);
            let stray: Vec<(u16, u16)> = preview
                .content
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.symbol() == "█" && cell.bg != Color::Reset)
                .map(|(index, _)| preview.pos_of(index))
                .collect();
            assert!(stray.is_empty(), "{}: {stray:?}", template.name);
        });
    }

    #[test]
    fn an_installed_template_is_outdated_below_its_revision_or_without_one() {
        let installed = vec!["issues".to_owned(), "worktrees".to_owned()];
        let names = |recorded: &[(&str, u32)]| {
            let recorded = recorded
                .iter()
                .map(|(name, revision)| ((*name).to_owned(), *revision))
                .collect::<HashMap<_, _>>();
            get_outdated(&installed, &recorded)
                .iter()
                .map(|template| template.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&[("issues", 0), ("worktrees", 3)]), ["issues"]);
        assert_eq!(names(&[("issues", 3)]), ["worktrees"]);
        assert!(names(&[("issues", 3), ("worktrees", 3), ("actions", 0)]).is_empty());
    }

    fn get_ids(value: &toml_edit::Value) -> Vec<String> {
        match value {
            toml_edit::Value::Array(array) => array
                .iter()
                .flat_map(|item| {
                    item.as_str()
                        .map_or_else(|| get_ids(item), |id| vec![id.to_owned()])
                })
                .collect(),
            toml_edit::Value::InlineTable(table) => {
                table.iter().flat_map(|(_, item)| get_ids(item)).collect()
            }
            _ => Vec::new(),
        }
    }

    fn get_layout_ids(text: &str) -> Vec<Vec<String>> {
        let doc = text.parse::<DocumentMut>().unwrap();
        doc["views"]["master"]["layouts"]
            .as_array_of_tables()
            .into_iter()
            .flat_map(|tables| tables.iter())
            .map(|table| {
                table
                    .get("root")
                    .and_then(Item::as_value)
                    .map(get_ids)
                    .unwrap_or_default()
            })
            .collect()
    }

    #[test]
    fn a_staged_file_without_layouts_gets_the_default_ones_with_the_template_after_active() {
        let worktrees = get_template("worktrees").unwrap();
        let staged =
            stage_templates("[views.master]\nframe = \"rounded\"\n", &[worktrees]).unwrap();
        let expected = get_layout_ids(DEFAULT)
            .into_iter()
            .map(|ids| {
                ids.into_iter()
                    .flat_map(|id| {
                        let after = (id == "active").then(|| "worktrees".to_owned());
                        std::iter::once(id).chain(after)
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert!(
            expected
                .iter()
                .all(|ids| ids.contains(&"worktrees".to_owned()))
        );
        assert_eq!(get_layout_ids(&staged), expected);
        assert_eq!(
            get_ids(
                staged.parse::<DocumentMut>().unwrap()["views"]["master"]["panes"]
                    .as_value()
                    .unwrap()
            ),
            [
                "status",
                "version",
                "whats_new",
                "deploy",
                "usage",
                "active",
                "worktrees",
                "done"
            ]
        );
        let def = Definitions::load(&[
            LayerText {
                file: None,
                text: DEFAULT.to_owned(),
            },
            LayerText {
                file: None,
                text: staged,
            },
        ])
        .unwrap();
        assert!(def.panels.contains_key("worktrees"));
        assert_eq!(
            def.views["master"].layouts.len(),
            get_layout_ids(DEFAULT).len()
        );
    }

    #[test]
    fn actions_and_triggers_join_the_first_overview_pane() {
        let picked = [
            get_template("actions").unwrap(),
            get_template("triggers").unwrap(),
        ];
        let staged = stage_templates("", &picked).unwrap();
        assert_eq!(
            staged.parse::<DocumentMut>().unwrap()["views"]["master"]["panes"]
                .as_value()
                .unwrap()
                .to_string()
                .trim(),
            r#"[["status", "version", "whats_new", "deploy", "usage", "actions", "triggers"], "active", "done"]"#
        );
    }

    #[test]
    fn existing_layouts_only_get_the_template_ids() {
        let worktrees = get_template("worktrees").unwrap();
        let staged = stage_templates(
            "[[views.master.layouts]]\nwhen = \"width >= 100\"\nroot = { row = [{ col = [\"done\", \"active\"] }, { col = [\"usage\"] }] }\n\n[[views.master.layouts]]\nwhen = \"true\"\nroot = { row = [{ col = [\"done\"] }, { col = [\"usage\", \"worktrees\"] }] }\n",
            &[worktrees],
        )
        .unwrap();
        assert_eq!(
            get_layout_ids(&staged),
            [
                vec!["done", "active", "worktrees", "usage"],
                vec!["done", "usage", "worktrees"],
            ]
        );
        let staged = stage_templates(
            "[[views.master.layouts]]\nwhen = \"true\"\nroot = { row = [{ col = [\"done\"] }, { col = [\"usage\"] }] }\n",
            &[worktrees],
        )
        .unwrap();
        assert_eq!(
            get_layout_ids(&staged),
            [vec!["done", "worktrees", "usage"]]
        );
    }

    #[test]
    fn an_installed_panel_keeps_its_staged_table_and_gets_the_missing_ones() {
        let issues = get_template("issues").unwrap();
        let staged =
            stage_templates("[panels.issues]\ntitle = \"Mine\"\n", &[issues, issues]).unwrap();
        let doc = staged.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["panels"]["issues"]["title"].as_str(), Some("Mine"));
        assert!(doc["panels"]["issues"].get("widget").is_none());
        assert_eq!(
            doc["panels"]["issues_stories"]["source"].as_str(),
            Some("plugin:issues/notion.stories")
        );
    }

    #[test]
    fn installing_a_template_records_its_revision() {
        let issues = get_template("issues").unwrap();
        let staged = stage_templates("[templates]\nworktrees = 1\n", &[issues]).unwrap();
        let doc = staged.parse::<DocumentMut>().unwrap();
        assert_eq!(
            doc["templates"]["issues"].as_integer(),
            Some(i64::from(issues.revision))
        );
        assert_eq!(doc["templates"]["worktrees"].as_integer(), Some(1));
    }
}
