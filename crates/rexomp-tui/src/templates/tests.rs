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
fn review_with_dinoculus_runs_rexomp_review_on_review_rows_only() {
    let mut dash = build_preview("issues");
    render_screen(&mut dash);
    dash.key("Tab");
    let requests: Vec<Request> = (0..10)
        .filter_map(|_| {
            render_screen(&mut dash);
            let request = dash.key("v");
            dash.key("Down");
            request
        })
        .collect();
    let review = |pr: &str| Request::Run {
        argv: [
            "rexomp",
            "review",
            &format!("https://github.com/lempire/app/pull/{pr}"),
        ]
        .map(str::to_owned)
        .to_vec(),
        pane: false,
        zoom: false,
        label: None,
    };
    assert_eq!(requests, [review("20198"), review("20231")]);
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
    assert!(
        row("Copy tweaks").contains("  [Chore] Copy tweaks · Reword"),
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
fn the_actions_bar_asks_edits_the_dashboard_and_opens_the_settings_step() {
    let text = plain(
        &get_template("actions")
            .unwrap()
            .render_preview(100, 20, NOW)
            .unwrap(),
    );
    ["Ask a", "Edit dashboards e", "Settings s"]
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
    assert_eq!(dash.key("e"), Some(Request::EditDashboard));
    assert!(matches!(
        dash.key("s"),
        Some(Request::Run { argv, pane: false, .. })
            if argv == ["rexomp", "onboard", "--pane", "--step", "settings", "--zoom"]
    ));
}

#[test]
fn the_triggers_preview_shows_rows_and_load_errors_and_offers_create_trigger_when_empty() {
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
    assert!(!screen.contains("Triggers +"), "{screen}");
    assert!(!screen.contains("Create trigger"), "{screen}");
    let (y, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("Triggers"))
        .unwrap();
    let chip = width(&line[..line.find("Triggers").unwrap() + "Triggers".len()]) + 2;
    assert!(matches!(
        dash.click(u16::try_from(chip).unwrap(), u16::try_from(y).unwrap(), NOW),
        Some(Request::Run { argv, .. })
            if argv[..3] == ["rexomp", "setup", "--"] && argv[3].contains("rexomp trigger set <id> --temp")
    ));
    assert!(matches!(
        dash.key("c"),
        Some(Request::Run { argv, .. })
            if argv[..3] == ["rexomp", "setup", "--"] && argv[3].contains("rexomp trigger set <id> --temp")
    ));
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
    (0..6).for_each(|_| {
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
fn a_narrow_worktrees_panel_shows_every_button_as_an_icon() {
    let mut dash = build_preview("worktrees");
    let area = Rect::new(0, 0, 22, 40);
    let render = |dash: &mut Dashboard| {
        let mut buf = Buffer::empty(area);
        dash.render(area, &mut buf, NOW);
        plain(&buf)
    };
    render(&mut dash);
    dash.key("Tab");
    let screen = render(&mut dash);
    assert!(!screen.contains("Open tab"), "{screen}");
    assert!(dash.key("e").is_some(), "{screen}");
    assert!(dash.key("n").is_some(), "{screen}");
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
    assert_eq!(names(&[("issues", 0), ("worktrees", 4)]), ["issues"]);
    assert_eq!(names(&[("issues", 5)]), ["worktrees"]);
    assert!(names(&[("issues", 5), ("worktrees", 4), ("actions", 0)]).is_empty());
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
    let staged = stage_templates("[views.master]\nframe = \"rounded\"\n", &[worktrees]).unwrap();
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
    let staged = stage_templates("[panels.issues]\ntitle = \"Mine\"\n", &[issues, issues]).unwrap();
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
