use std::fs;

use rexomp_config::SubagentView;
use rexomp_core::session::Session;
use rexomp_tui::data::SourceData;
use rexomp_tui::def::{self, BUILTINS, Definitions};
use serde_json::Value;

use super::{Files, subagents};

pub(super) fn sample(data: &SourceData) -> String {
    data.items
        .first()
        .map(|row| format!(", first: {}", Value::Object(row.clone())))
        .unwrap_or_default()
}

/// The built-in sources, the subagents' only where their panel is on.
fn builtins(session: &Session) -> impl Iterator<Item = String> {
    let panel = session.config.subagent_view() == SubagentView::Panel;
    BUILTINS
        .iter()
        .filter(move |id| panel || **id != subagents::SOURCE)
        .map(|id| format!("builtin:{id}"))
}

/// The catalog the dashboard agent works from (§18.6).
pub(super) fn schema(session: &Session) -> String {
    format!(
        "Dashboard definition, version 1 (TOML). Files: ~/.config/rexomp/dashboard/dashboard.toml (global) and \
dashboard/projects/<project>.toml; they merge over the built-in default by id; `remove = true` deletes a panel or \
source; a view's `layouts` replace the default's whole, and so do `panes` (`layouts` without `panes` drop the default's `panes`), and every other array; \
\"...\" in an array stands for the default's array at that key, in place (`buttons = [\"...\", {{ key = \"t\", … }}]` adds a button after the inherited ones; an added key an inherited button uses is an error; an item whose `id` matches an inherited one overrides it field by field in place: `buttons = [\"...\", {{ id = \"create_pr\", text = \"/commit-push-pr\" }}]`; an unknown id is added with a warning). Scripts for command sources go in ~/.config/rexomp/sources/.\n\n\
[views.master|rexomp_tab] (master: the dashboard panes of the master's Rex tab; rexomp_tab: the Work pane of each rexompTab's Rex tab) header = {{ left, right }}, \
footer: a template or styled parts [{{ text, style }}] (`{{keys}}` = the focused zone's keys); frame = rounded|rule; \
keys = {{ q = {{ action = \"quit\" }} }}; [[views.<v>.layouts]] when = \"<expr over width, height>\", \
root = {{ row|col = [panel ids or nested {{ row|col = …, size }}] }}; size = \"fill\" | N columns | {{ pct, min, max, fit = \"width - need\" }}.\n\
[views.master] panes = [\"<panel id>\" | [\"<panel id>\", …], …]: the Rex panes stacked on top of the master tab's right column, top to bottom. \
A string is one panel alone, drawn without its title or frame (the Rex pane header shows its title), sharing the height \
left (unless its height.max is a number); an array stacks panels in one pane labeled \"Overview\" (each under its title, no frame), as high as \
their rows unless one has height.fill. Without `panes`, each \
panel of the layout is its own pane. The master view's header and footer are not drawn there; changes to `panes` apply at the next master start.\n\n\
[panels.<id>] title, widget, source, filter (expr), sort = [{{field, order = asc|desc}}], height = {{ min, max = N|\"rows\"|\"rows+N\", priority }}, \
number_rows, row_keys = digits|d|none, row_action (one action, or a list: the first whose `when` holds), \
row_icons = [{{ key, kind, action, target, text, command, pane, confirm, when, quit }}] (clickable kind glyphs after a row's text, when over the row; keys while it is focused), \
keys = {{ <key> = action }}, empty, hide_when = empty|source_missing|never|<expr>, \
overflow, header, footer, hint (templates), group_by + groups, group_rule = true (no heading for the first group, `N <group> ───` for the others), \
frame = rounded|rule|none, border, title_style (styles), \
icon (Nerd Font glyph before the title, dropped when ui.icons = false), height.fill = true (takes the room left), \
filterable = true (`/` fuzzy-filters rows; `{{filter}}`), keep = <expr> (rows always shown, past the `/` filter and a section's height.max row cap), buttons = [{{ id, key, label, kind, action, target, text, command, pane, confirm, when, enabled, row, quit }}] \
(label, kind, when and enabled are templates over the panel's source; row = true: the button acts on the focused row, its templates and \
when see that row's fields, a false `when` hides it (two buttons may share a key with exclusive `when`s), and it is hidden while no row of the panel is focused; kinds: editor, vscode, ticket, browser, pr, tab, new, trigger, remove, task, \
start, rebase, finish, close, review, action), button_items = {{ source, filter, key, label, kind, action, … }} (one button per row).\n\
Widgets: {widgets}.\n  table: columns = [{{ field, format, style, flex, max = N|\"content\", min, width, protect, drop, hide_below, align = left|right, icons, \
parts = [{{ text = \"<template over the row>\", style }}] (one cell of differently styled parts, e.g. \"{{task|· }}\" then \"{{task}}\") }}]\n  \
list: line = \"<template per item>\", style\n  kv: items {{key, value, format?}} or meta\n  meter: items {{label, pct, resets_at?, text?, provider?, card?, account?, status? = ok|warning|error|unavailable}} (items with provider render as responsive multi-column provider cards)\n  \
sparkline: field, window\n  text: source text (markdown: # headings, - lists, `code`)\n  log: items {{line}}, window, highlight\n  badges: items {{label}}, style\n  buttons: buttons only (ui.button_style draws them)\n  \
sections: sections = [panel ids] drawn one under the other inside this panel, each under its icon and title, styled by that panel's title_style (the Work pane); a section's height.max = N caps its rows, the rest behind … N more, reached by the selection\n\n\
Templates: {{path}}, {{path|format}}, {{flag|text if set}}, {{flag|then|else}}, {{meta.x}}, {{source:<id>|count}}, {{source:<id>/meta.x}}, {{project}}, {{now|time}}, \
{{fetched_at|ago}}, {{stale| · stale}}, {{refreshing|…}}.\nFormats: {formats}, trunc:N, join:SEP, \"#{{}}\" patterns.\nStyles: {styles}; \
style = \"bold green\" or {{ by = \"<field>\", map = {{ value = \"style\" }}, default }}; \
colors also as #rrggbb, backgrounds as bg:<color>. [styles] selected (the focused row), selected_inactive, hovered (the row with an action under the mouse).\n\
Expressions: comparisons, &&, ||, !, in [..], + -, field paths (row fields, meta.x, width, height, need).\n\
Actions: {actions}. jump target \"{{rexomp_tab}}\"; open_url target; run command = [argv] (pane = true for a service pane, zoom = true to open it zoomed); \
send_to_master text; send_to_agent target (a block) + text; copy text; open_editor target (a path, editor.command); \
select (row_action: the row can be selected, for its buttons, and does nothing itself); \
quit; confirm = \"question\"; quit = true (any action that runs something: run it, then quit the view, which closes its pane; an error keeps it open). `when` may hold templates: \"{{source:git.commits/meta.behind}} > 0\".\n\n\
[sources.<id>] command = [argv] (no shell unless `sh -c`), cwd = root|worktree|config, every = \"2m\", timeout = \"10s\" (max 60 s), \
env = [allowed vars], shape = lines. The command prints JSON: {{\"items\": [..], \"meta\": {{..}}}}, a bare array, \
or {{\"text\": \"..\"}}; it gets REXOMP_PROJECT, REXOMP_ROOT_PATH and REXOMP_STATE. Exit ≠ 0 or bad JSON → the panel keeps its last \
data, marked stale.\n\nBuilt-in sources: {builtins}.",
        widgets = def::WIDGETS.join(", "),
        formats = rexomp_tui::format::Format::NAMES.join(", "),
        styles = rexomp_tui::theme::Theme::TOKENS.join(", "),
        actions = def::ACTIONS.join(", "),
        builtins = builtins(session).collect::<Vec<_>>().join(", "),
    )
}

pub(super) fn sources(session: &Session, files: &Files) -> String {
    let cache = session.dir.path().join("cache").join("sources");
    let def = Definitions::layers(&files.live())
        .and_then(|layers| Definitions::load(&layers))
        .ok();
    let ids: Vec<String> = builtins(session)
        .chain(
            def.iter()
                .flat_map(|d| d.sources.keys().map(|k| format!("command:{k}"))),
        )
        .collect();
    let mut out = String::new();
    for id in ids {
        let sample = ["master", "rexomp_tab"]
            .iter()
            .find_map(|view| {
                fs::read_to_string(
                    cache
                        .join(view)
                        .join(format!("{}.json", id.replace([':', '/'], "_"))),
                )
                .ok()
            })
            .and_then(|text| serde_json::from_str::<SourceData>(&text).ok())
            .map(|data| {
                let meta = if data.meta.is_empty() {
                    String::new()
                } else {
                    format!(" meta {}", Value::Object(data.meta.clone()))
                };
                format!("{}{}", sample(&data).trim_start_matches(", "), meta)
            })
            .unwrap_or_else(|| "(no cached sample yet)".to_owned());
        out.push_str(&format!("{id}: {}\n", rexomp_tui::text::cut(&sample, 400)));
    }
    out
}

/// The prompt's appendix for the dashboard agent: catalog, sources and current files.
pub(crate) fn agent_context(session: &Session) -> String {
    let files = Files::new(session);
    let mut out = format!(
        "\n## Schema\n\n{}\n\n## Sources (one cached sample each)\n\n{}\n## Staged files (edit these)\n",
        schema(session),
        sources(session, &files)
    );
    for path in files.staged() {
        let text = fs::read_to_string(&path).unwrap_or_else(|_| "(does not exist yet)".to_owned());
        out.push_str(&format!("\n### {}\n```toml\n{text}\n```\n", path.display()));
    }
    out.push_str(&format!(
        "\n## Built-in default (read only; override by id)\n```toml\n{}\n```\n",
        def::DEFAULT
    ));
    out
}
