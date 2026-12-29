use std::path::PathBuf;

use super::{DEFAULT, Definitions, LayerText};

fn layer(name: &str, text: &str) -> LayerText {
    LayerText {
        file: Some(PathBuf::from(format!("/c/{name}"))),
        text: text.to_owned(),
    }
}

fn default() -> LayerText {
    LayerText {
        file: None,
        text: DEFAULT.to_owned(),
    }
}

#[test]
fn the_default_definition_is_valid() {
    let def = Definitions::load(&[default()]).unwrap();
    assert!(def.panels.contains_key("active"));
    assert!(def.views.contains_key("master") && def.views.contains_key("rexomp_tab"));
}

#[test]
fn a_builtins_table_is_accepted() {
    let builtins = layer("dashboard.toml", "[builtins]\nwork_buttons = 2\n");
    Definitions::load(&[default(), builtins]).unwrap();
}

#[test]
fn a_missing_layer_is_skipped_and_an_unreadable_one_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("missing.toml");
    assert_eq!(Definitions::layers(&[missing]).unwrap().len(), 1);
    let errors = Definitions::layers(&[tmp.path().to_owned()]).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].file.as_deref(), Some(tmp.path()));
}

#[test]
fn a_disabled_plugin_takes_its_panels_out_of_layouts() {
    let mut def = Definitions::load(&[default()]).unwrap();
    def.retain_plugins(&["usage".to_owned()]);
    assert!(!def.panels.contains_key("deploy") && def.panels.contains_key("usage"));
    let mut ids = Vec::new();
    for layout in &def.views["master"].layouts {
        Definitions::panel_ids(&layout.root, &mut ids);
    }
    assert!(!ids.contains(&"deploy".to_owned()) && ids.contains(&"usage".to_owned()));
    assert!(
        Definitions::check(&def).is_empty(),
        "{:?}",
        Definitions::check(&def)
    );
    def.retain_plugins(&[]);
    assert!(!def.panels.contains_key("usage"));
}

#[test]
fn layers_merge_by_id_remove_entries_and_replace_layouts() {
    let user = layer(
        "dashboard.toml",
        r#"
[panels.usage]
remove = true

[panels.active]
title = "running"

[panels.mine]
title = "mine"
widget = "list"
source = "command:mine"
line = "{title}"

[sources.mine]
command = ["sh", "-c", "echo []"]
every = "5m"

[[views.master.layouts]]
when = "true"
root = { col = ["active", "mine"] }
"#,
    );
    let def = Definitions::load(&[default(), user]).unwrap();
    assert!(!def.panels.contains_key("usage"));
    assert_eq!(
        def.panels["active"].title,
        crate::def::Segments::Text("running".to_owned())
    );
    assert_eq!(def.panels["active"].widget, "table");
    assert_eq!(def.views["master"].layouts.len(), 1);
    assert!(def.views["master"].panes.is_empty());
    let unknown = layer(
        "dashboard.toml",
        "[views.master]\npanes = [[\"active\", \"nope\"], \"done\"]\n",
    );
    let errors = Definitions::load(&[default(), unknown]).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|e| e.message.contains("panes name panel \"nope\"")),
        "{errors:?}"
    );
    assert!(def.sources.contains_key("mine"));
}

#[test]
fn an_inherited_marker_keeps_the_lower_buttons_and_appends_after_them() {
    let inherited = Definitions::load(&[default()]).unwrap().panels["work_buttons"]
        .buttons
        .clone();
    let custom = layer(
        "app.toml",
        "[panels.work_buttons]\nbuttons = [\"...\", { key = \"t\", label = \"Run e2e\", action = \"send_to_agent\", target = \"{source:rexomp_tab.task/meta.block}\", text = \"Run the e2e tests\" }]\n",
    );
    let def = Definitions::load(&[default(), custom]).unwrap();
    let buttons = &def.panels["work_buttons"].buttons;
    assert_eq!(buttons[..inherited.len()], inherited[..]);
    assert_eq!(
        buttons[inherited.len()..]
            .iter()
            .map(|button| button.label.as_str())
            .collect::<Vec<_>>(),
        ["Run e2e"]
    );
}

#[test]
fn a_button_with_an_inherited_id_overrides_it_in_place() {
    let inherited = Definitions::load(&[default()]).unwrap().panels["work_buttons"]
        .buttons
        .clone();
    let custom = layer(
        "app.toml",
        "[panels.work_buttons]\nbuttons = [\"...\", { id = \"create_pr\", text = \"x\" }]\n",
    );
    let def = Definitions::load(&[default(), custom]).unwrap();
    let buttons = &def.panels["work_buttons"].buttons;
    let at = inherited
        .iter()
        .position(|button| button.id.as_deref() == Some("create_pr"))
        .unwrap();
    assert_eq!(buttons.len(), inherited.len());
    assert_eq!(buttons[at].text.as_deref(), Some("x"));
    assert_eq!(
        (&buttons[at].key, &buttons[at].label, &buttons[at].when),
        (
            &inherited[at].key,
            &inherited[at].label,
            &inherited[at].when
        )
    );
    assert!(def.warnings.is_empty(), "{:?}", def.warnings);
}

#[test]
fn an_unknown_id_after_the_marker_warns_and_adds_the_button() {
    let custom = layer(
        "app.toml",
        "[panels.work_buttons]\nbuttons = [\n  \"...\",\n  { id = \"ship\", key = \"t\", label = \"Ship\", action = \"quit\" },\n]\n",
    );
    let def = Definitions::load(&[default(), custom]).unwrap();
    assert_eq!(
        def.warnings,
        [
            "app.toml:4: panels.work_buttons: id \"ship\" matches no inherited button; added as a new button"
        ]
    );
    assert_eq!(
        def.panels["work_buttons"]
            .buttons
            .last()
            .map(|b| b.label.as_str()),
        Some("Ship")
    );
}

#[test]
fn a_button_added_after_the_marker_cannot_reuse_an_inherited_key() {
    let clash = layer(
        "app.toml",
        "[panels.work_buttons]\nbuttons = [\n  \"...\",\n  { key = \"w\", label = \"Ship\", action = \"quit\" },\n]\n",
    );
    let text: Vec<String> = Definitions::load(&[default(), clash])
        .unwrap_err()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        text,
        ["app.toml:4: panels.work_buttons: key \"w\" is already used by an inherited button"]
    );
}

#[test]
fn errors_name_the_file_line_and_problem() {
    let broken = layer(
        "dashboard.toml",
        "[panels.prs]\ntitle = \"PRs\"\nwidget = \"tabel\"\nsource = \"command:prs\"\n\n[panels.x]\nwidget = \"list\"\nsource = \"builtin:rexomp_tabs.active\"\nfilter = \"status ==\"\ncolor = \"red\"\n",
    );
    let errors = Definitions::load(&[default(), broken]).unwrap_err();
    let text: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert!(text.contains(&"dashboard.toml:10: panels.x: unknown field `color`, expected one of `title`, `widget`, `source`, `filter`, `sort`, `height`, `number_rows`, `empty`, `hide_when`, `overflow`, `header`, `footer`, `frame`, `border`, `title_style`, `icon`, `sections`, `filterable`, `keep`, `button_items`, `hint`, `header_row`, `columns`, `line`, `style`, `keys`, `row_action`, `row_icons`, `row_keys`, `group_by`, `groups`, `group_rule`, `buttons`, `buttons_align`, `field`, `window`, `highlight`, `remove`".to_owned()), "{text:#?}");
    assert!(
        text.iter()
            .any(|e| e.starts_with("dashboard.toml:3: panels.prs: unknown widget \"tabel\"")),
        "{text:#?}"
    );
    assert!(
        text.iter().any(|e| e
            .starts_with("dashboard.toml:4: panels.prs: source command:prs has no [sources.prs]")),
        "{text:#?}"
    );
    let syntax =
        Definitions::load(&[default(), layer("dashboard.toml", "[panels.a\n")]).unwrap_err();
    assert_eq!(syntax[0].line, Some(1));
    let layout = Definitions::load(&[
        default(),
        layer(
            "dashboard.toml",
            "[[views.master.layouts]]\nwhen = \"width >\"\nroot = { col = [\"nope\"] }\n",
        ),
    ])
    .unwrap_err();
    let text: Vec<String> = layout.iter().map(ToString::to_string).collect();
    assert!(
        text.iter()
            .any(|e| e.contains("when: expression ends too early")),
        "{text:#?}"
    );
    assert!(
        text.iter()
            .any(|e| e.contains("layout names panel \"nope\"")),
        "{text:#?}"
    );
}

#[test]
fn a_dropdown_button_takes_any_source_and_other_actions_none() {
    let buttons = layer(
        "dashboard.toml",
        "[panels.b]\nwidget = \"buttons\"\nbuttons = [\n  { key = \"t\", label = \"T\", action = \"dropdown\", source = \"plugin:zed/x\" },\n  { key = \"u\", label = \"U\", action = \"quit\", source = \"plugin:zed/tasks\" },\n]\n",
    );
    let errors = Definitions::load(&[default(), buttons]).unwrap_err();
    let text: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert!(
        !text.iter().any(|e| e.contains("plugin:zed/x")),
        "{text:#?}"
    );
    assert!(
        text.iter()
            .any(|e| e.contains("source is only for action dropdown, not \"quit\"")),
        "{text:#?}"
    );
}

#[test]
fn zoom_needs_a_run_action_in_a_pane() {
    let buttons = layer(
        "dashboard.toml",
        "[panels.b]\nwidget = \"buttons\"\nbuttons = [\n  { key = \"z\", label = \"Z\", action = \"run\", command = [\"true\"], zoom = true },\n]\n",
    );
    let errors = Definitions::load(&[default(), buttons]).unwrap_err();
    let text: Vec<String> = errors.iter().map(ToString::to_string).collect();
    assert!(
        text.iter()
            .any(|e| e.contains("zoom = true needs action run with pane = true")),
        "{text:#?}"
    );
}

#[test]
fn a_toggle_filter_action_targets_an_existing_panel() {
    let buttons = layer(
        "dashboard.toml",
        "[panels.b]\nwidget = \"buttons\"\nbuttons = [\n  { key = \"h\", label = \"H\", action = \"toggle_filter\", target = \"active\" },\n  { key = \"n\", label = \"N\", action = \"toggle_filter\", target = \"nope\" },\n]\n",
    );
    let errors = Definitions::load(&[default(), buttons]).unwrap_err();
    let text: Vec<String> = errors.iter().map(ToString::to_string).collect();
    let targets: Vec<&String> = text
        .iter()
        .filter(|e| e.contains("toggle_filter target"))
        .collect();
    assert!(
        targets.len() == 1 && targets[0].ends_with("toggle_filter target \"nope\" is not a panel"),
        "{text:#?}"
    );
}
