use rexomp_domain::expr::Expr;
use toml::Value;

use super::{
    ACTIONS, ActionSpec, BUILTINS, Button, Definition, Definitions, Node, PaneGroup, Panel,
    RowIcon, Segments, Size, StyleRule, WIDGETS, check_expr,
};
use crate::format::{Format, Template};
use crate::theme::Theme;

impl Definitions {
    /// Semantic checks: widgets, sources, expressions, templates, formats, styles, actions,
    /// and layouts and panes naming panels that exist.
    pub(super) fn check(def: &Definition) -> Vec<(&'static str, String, Option<String>, String)> {
        let mut out = Vec::new();
        Self::check_styles(def, &mut out);
        Self::check_panels(def, &mut out);
        Self::check_sources(def, &mut out);
        Self::check_views(def, &mut out);
        out
    }

    fn check_styles(
        def: &Definition,
        out: &mut Vec<(&'static str, String, Option<String>, String)>,
    ) {
        for (name, style) in &def.styles {
            if let Err(token) = crate::theme::Theme::style(style) {
                out.push((
                    "styles",
                    name.clone(),
                    None,
                    format!("styles.{name}: unknown style \"{token}\""),
                ));
            }
        }
    }

    fn check_panels(
        def: &Definition,
        out: &mut Vec<(&'static str, String, Option<String>, String)>,
    ) {
        for (id, panel) in &def.panels {
            let mut bad = |needle: &str, message: String| {
                out.push((
                    "panels",
                    id.clone(),
                    Some(needle.to_owned()),
                    format!("panels.{id}: {message}"),
                ));
            };
            Self::check_panel_widget(def, panel, &mut bad);
            Self::check_button_items(def, panel, &mut bad);
            Self::check_panel_texts(panel, &mut bad);
            Self::check_columns(panel, &mut bad);
            Self::check_panel_layout(panel, &mut bad);
            Self::check_buttons(panel, &mut bad);
            Self::check_panel_actions(def, panel, &mut bad);
        }
    }

    fn check_panel_widget(def: &Definition, panel: &Panel, bad: &mut dyn FnMut(&str, String)) {
        if !WIDGETS.contains(&panel.widget.as_str()) {
            bad(
                &panel.widget,
                format!(
                    "unknown widget \"{}\" (one of {})",
                    panel.widget,
                    WIDGETS.join(", ")
                ),
            );
        }
        match panel.source.as_deref() {
            None if !["buttons", "text", "sections"].contains(&panel.widget.as_str()) => {
                bad("widget", "needs a source".to_owned());
            }
            Some(source) => {
                if let Err(message) = Self::source_ok(def, source) {
                    bad(source, message);
                }
            }
            None => {}
        }
        for section in &panel.sections {
            if !def.panels.contains_key(section) {
                bad(section, format!("section \"{section}\" is not a panel"));
            }
        }
        if let Some(frame) = &panel.frame
            && !["rounded", "rule", "none"].contains(&frame.as_str())
        {
            bad(
                frame,
                format!("unknown frame \"{frame}\" (rounded, rule or none)"),
            );
        }
        if let Some(align) = &panel.buttons_align
            && align != "left"
            && align != "right"
        {
            bad(align, "buttons_align is left or right".to_owned());
        }
        for style in panel.border.iter().chain(panel.title_style.iter()) {
            if let Err(token) = crate::theme::Theme::style(style) {
                bad(style, format!("unknown style \"{token}\""));
            }
        }
    }

    fn check_button_items(def: &Definition, panel: &Panel, bad: &mut dyn FnMut(&str, String)) {
        if let Some(items) = &panel.button_items {
            if let Err(message) = Self::source_ok(def, &items.source) {
                bad(&items.source, message);
            }
            for text in [&items.key, &items.label]
                .into_iter()
                .chain(items.kind.iter())
            {
                if let Err(e) = Template::check(text) {
                    bad(text, e);
                }
            }
            if let Some(filter) = &items.filter
                && let Err(e) = check_expr(filter)
            {
                bad(filter, format!("filter: {e}"));
            }
            if let Err(message) = Self::action_ok(def, &items.spec()) {
                bad(&items.action, message);
            }
        }
    }

    fn check_panel_texts(panel: &Panel, bad: &mut dyn FnMut(&str, String)) {
        for (name, text) in [("filter", &panel.filter), ("keep", &panel.keep)] {
            if let Some(text) = text
                && let Err(e) = Expr::parse(text)
            {
                bad(name, format!("{name}: {e}"));
            }
        }
        if let Some(hide) = &panel.hide_when
            && !["empty", "source_missing", "never"].contains(&hide.as_str())
            && let Err(e) = Expr::parse(hide)
        {
            bad("hide_when", format!("hide_when: {e}"));
        }
        if let Some(message) =
            panel.title.parts().into_iter().find_map(|(text, rule)| {
                Template::check(text).err().or_else(|| Self::style_ok(rule))
            })
        {
            bad("title", format!("title: {message}"));
        }
        panel
            .title
            .kinds()
            .into_iter()
            .flatten()
            .filter_map(|kind| Self::kind_ok(kind).map(|message| (kind, message)))
            .for_each(|(kind, message)| bad(kind, format!("title: {message}")));
        for (name, text) in [
            ("header", panel.header.as_ref()),
            ("footer", panel.footer.as_ref()),
            ("hint", panel.hint.as_ref()),
            ("line", panel.line.as_ref()),
            ("overflow", Some(&panel.overflow)),
        ] {
            if let Some(text) = text
                && let Err(e) = Template::check(text)
            {
                bad(name, format!("{name}: {e}"));
            }
        }
    }

    fn check_columns(panel: &Panel, bad: &mut dyn FnMut(&str, String)) {
        for column in &panel.columns {
            if let Some(format) = &column.format
                && !Format::known(format)
            {
                bad(
                    format,
                    format!("column {}: unknown format \"{format}\"", column.field),
                );
            }
            if let Some(align) = &column.align
                && align != "left"
                && align != "right"
            {
                bad(
                    align,
                    format!("column {}: align is left or right", column.field),
                );
            }
            if let Some(Value::String(max)) = &column.max
                && max != "content"
            {
                bad(
                    max,
                    format!("column {}: max is a number or \"content\"", column.field),
                );
            }
            if let Some(message) = Self::style_ok(column.style.as_ref()) {
                bad("style", format!("column {}: {message}", column.field));
            }
            if let Some((text, message)) = column.parts.iter().find_map(|part| {
                Template::check(&part.text)
                    .err()
                    .or_else(|| Self::style_ok(part.style.as_ref()))
                    .or_else(|| {
                        part.action
                            .as_ref()
                            .map(|_| "a column part takes no action".to_owned())
                    })
                    .map(|message| (part.text.as_str(), message))
            }) {
                bad(text, format!("column {}: {message}", column.field));
            }
        }
    }

    fn check_panel_layout(panel: &Panel, bad: &mut dyn FnMut(&str, String)) {
        if let Some(message) = Self::style_ok(panel.style.as_ref()) {
            bad("style", message);
        }
        if let Some(max) = &panel.height.max {
            let ok = match max {
                Value::Integer(n) => *n >= 0,
                Value::String(s) => {
                    s == "rows"
                        || s.strip_prefix("rows+")
                            .is_some_and(|n| n.parse::<u16>().is_ok())
                }
                _ => false,
            };
            if !ok {
                bad(
                    "max",
                    "height.max is a number, \"rows\" or \"rows+N\"".to_owned(),
                );
            }
        }
        if let Some(keys) = &panel.row_keys
            && !["digits", "none"].contains(&keys.as_str())
            && crate::dashboard::Dashboard::key_letter(keys).is_none()
        {
            bad(
                keys,
                "row_keys is digits, none or a letter (d: d1-d9)".to_owned(),
            );
        }
    }

    fn kind_ok(kind: &str) -> Option<String> {
        (!kind.contains('{') && crate::theme::Theme::button_kind(kind).is_none()).then(|| {
            let known: Vec<&str> = crate::theme::BUTTON_KINDS.iter().map(|(n, _)| *n).collect();
            format!(
                "unknown button kind \"{kind}\" (one of {})",
                known.join(", ")
            )
        })
    }

    fn check_buttons(panel: &Panel, bad: &mut dyn FnMut(&str, String)) {
        for button in &panel.buttons {
            if let Some(kind) = button.kind.as_deref()
                && let Some(message) = Self::kind_ok(kind)
            {
                bad(kind, message);
            }
            if let Some(enabled) = &button.enabled
                && let Err(e) = check_expr(enabled)
            {
                bad(enabled, format!("enabled: {e}"));
            }
            if let Err(message) = Self::dropdown_ok(button) {
                bad(&button.action, message);
            }
        }
        for label in panel
            .row_icons
            .iter()
            .filter_map(|icon| icon.label.as_ref())
        {
            if let Err(e) = Template::check(label) {
                bad(label, e);
            }
        }
    }

    fn check_panel_actions(def: &Definition, panel: &Panel, bad: &mut dyn FnMut(&str, String)) {
        let buttons: Vec<ActionSpec> = panel.buttons.iter().map(Button::spec).collect();
        let icons: Vec<ActionSpec> = panel.row_icons.iter().map(RowIcon::spec).collect();
        let titles = panel.title.actions();
        let actions = panel
            .keys
            .values()
            .chain(titles.into_iter().flatten())
            .chain(panel.row_action.iter())
            .chain(buttons.iter())
            .chain(icons.iter());
        for action in actions {
            if let Err(message) = Self::action_ok(def, action) {
                bad(&action.action, message);
            }
        }
    }

    fn check_sources(
        def: &Definition,
        out: &mut Vec<(&'static str, String, Option<String>, String)>,
    ) {
        for (id, source) in &def.sources {
            let mut bad = |message: String| {
                out.push((
                    "sources",
                    id.clone(),
                    None,
                    format!("sources.{id}: {message}"),
                ))
            };
            if source.command.is_empty() {
                bad("command is empty".to_owned());
            }
            for (name, value) in [("every", &source.every), ("timeout", &source.timeout)] {
                if let Some(value) = value
                    && rexomp_domain::duration::parse(value).is_none()
                {
                    bad(format!("{name}: {value:?} is not a duration (10s, 2m, 1h)"));
                }
            }
            if let Some(shape) = &source.shape
                && shape != "lines"
            {
                bad(format!("shape {shape:?}: only lines"));
            }
            if let Some(cwd) = &source.cwd
                && !["root", "worktree", "config"].contains(&cwd.as_str())
            {
                bad(format!("cwd {cwd:?}: root, worktree or config"));
            }
        }
    }

    fn check_views(
        def: &Definition,
        out: &mut Vec<(&'static str, String, Option<String>, String)>,
    ) {
        for (name, view) in &def.views {
            let footer = view.footer.clone().unwrap_or_default();
            for (text, style) in [&view.header.left, &view.header.right, &footer]
                .into_iter()
                .flat_map(Segments::parts)
            {
                if let Some(message) = match style {
                    Some(StyleRule::By { .. }) => {
                        Some("a header or footer part has no row to style by".to_owned())
                    }
                    rule => Self::style_ok(rule),
                } {
                    out.push((
                        "views",
                        name.clone(),
                        None,
                        format!("views.{name}: {message}"),
                    ));
                }
                if let Err(e) = Template::check(text) {
                    out.push((
                        "views",
                        name.clone(),
                        None,
                        format!("views.{name}.header: {e}"),
                    ));
                }
            }
            if [&view.header.left, &view.header.right, &footer]
                .into_iter()
                .any(|segments| {
                    segments.actions().iter().any(Option::is_some)
                        || segments.kinds().iter().any(Option::is_some)
                })
            {
                out.push((
                    "views",
                    name.clone(),
                    None,
                    format!(
                        "views.{name}: a header or footer part takes no action or kind (only a panel title part does)"
                    ),
                ));
            }
            for (key, action) in &view.keys {
                if let Err(message) = Self::action_ok(def, action) {
                    out.push((
                        "views",
                        name.clone(),
                        Some(key.clone()),
                        format!("views.{name}.keys.{key}: {message}"),
                    ));
                }
            }
            if let Some(frame) = &view.frame
                && !["rounded", "rule"].contains(&frame.as_str())
            {
                out.push((
                    "views",
                    name.clone(),
                    None,
                    format!("views.{name}: unknown frame \"{frame}\" (rounded or rule)"),
                ));
            }
            for rule in &view.layouts {
                if let Err(e) = Expr::parse(&rule.when) {
                    out.push((
                        "views",
                        name.clone(),
                        Some(rule.when.clone()),
                        format!("views.{name}: when: {e}"),
                    ));
                }
                let mut ids = Vec::new();
                Self::panel_ids(&rule.root, &mut ids);
                for id in ids {
                    if !def.panels.contains_key(&id) {
                        out.push((
                            "views",
                            name.clone(),
                            Some(id.clone()),
                            format!(
                                "views.{name}: layout names panel \"{id}\", which does not exist"
                            ),
                        ));
                    }
                }
                Self::size_ok(&rule.root, name, out);
            }
            view.panes
                .iter()
                .flat_map(PaneGroup::panels)
                .filter(|id| !def.panels.contains_key(*id))
                .for_each(|id| {
                    out.push((
                        "views",
                        name.clone(),
                        Some(id.clone()),
                        format!("views.{name}: panes name panel \"{id}\", which does not exist"),
                    ))
                });
        }
    }

    fn size_ok(
        node: &Node,
        view: &str,
        out: &mut Vec<(&'static str, String, Option<String>, String)>,
    ) {
        if let Node::Row {
            row: children,
            size,
        }
        | Node::Col {
            col: children,
            size,
        } = node
        {
            match size {
                Some(Size::Fill(text)) if text != "fill" => out.push((
                    "views",
                    view.to_owned(),
                    Some(text.clone()),
                    format!("views.{view}: size {text:?}: \"fill\", a number or {{ pct = … }}"),
                )),
                Some(Size::Pct { fit: Some(fit), .. }) => {
                    if let Err(e) = Expr::parse(fit) {
                        out.push((
                            "views",
                            view.to_owned(),
                            Some(fit.clone()),
                            format!("views.{view}: fit: {e}"),
                        ));
                    }
                }
                _ => {}
            }
            for child in children {
                Self::size_ok(child, view, out);
            }
        }
    }

    pub fn panel_ids(node: &Node, out: &mut Vec<String>) {
        match node {
            Node::Panel(id) => out.push(id.clone()),
            Node::Row { row: children, .. } | Node::Col { col: children, .. } => {
                for child in children {
                    Self::panel_ids(child, out);
                }
            }
        }
    }

    fn source_ok(def: &Definition, source: &str) -> Result<(), String> {
        match source.split_once(':') {
            Some(("builtin", id)) if BUILTINS.contains(&id) => Ok(()),
            Some(("builtin", id)) => Err(format!(
                "unknown built-in source \"{id}\" (see `rexomp dashboard sources`)"
            )),
            Some(("command", id)) if def.sources.contains_key(id) => Ok(()),
            Some(("command", id)) => Err(format!("source command:{id} has no [sources.{id}]")),
            Some(("plugin", id))
                if id
                    .split_once('/')
                    .is_some_and(|(p, s)| !p.is_empty() && !s.is_empty()) =>
            {
                Ok(())
            }
            _ => Err(format!(
                "source \"{source}\": builtin:<id>, command:<id> or plugin:<plugin>/<id>"
            )),
        }
    }

    fn style_ok(rule: Option<&StyleRule>) -> Option<String> {
        let tokens: Vec<&String> = match rule? {
            StyleRule::Token(token) => vec![token],
            StyleRule::By { map, default, .. } => map.values().chain(default.iter()).collect(),
        };
        tokens
            .into_iter()
            .find_map(|spec| Theme::style(spec).err())
            .map(|token| {
                format!(
                    "unknown style \"{token}\" (one of {})",
                    Theme::TOKENS.join(", ")
                )
            })
    }

    fn dropdown_ok(button: &Button) -> Result<(), String> {
        match (button.action.as_str(), button.source.as_deref()) {
            ("dropdown", Some(_)) => Ok(()),
            ("dropdown", None) => Err("action dropdown needs a source".to_owned()),
            (_, Some(_)) => Err(format!(
                "source is only for action dropdown, not \"{}\"",
                button.action
            )),
            (_, None) => Ok(()),
        }
    }

    fn action_ok(def: &Definition, action: &ActionSpec) -> Result<(), String> {
        let name = action.action.split(':').next().unwrap_or_default();
        if name == "plugin" && !action.action.contains('/') {
            return Err(format!(
                "action \"{}\": plugin:<plugin>/<action>",
                action.action
            ));
        }
        if !ACTIONS.contains(&name) {
            return Err(format!(
                "unknown action \"{}\" (one of {})",
                action.action,
                ACTIONS.join(", ")
            ));
        }
        if name == "run" && action.command.is_empty() {
            return Err("action run needs a command".to_owned());
        }
        if action.quit
            && [
                "refresh",
                "quit",
                "dropdown",
                "toggle_filter",
                "start_filter",
                "select",
                "none",
            ]
            .contains(&name)
        {
            return Err(format!("quit = true does not apply to action {name}"));
        }
        if action.zoom && !(name == "run" && action.pane) {
            return Err("zoom = true needs action run with pane = true".to_owned());
        }
        if name == "toggle_filter" {
            let target = action.target.as_deref().unwrap_or_default();
            if !def.panels.contains_key(target) {
                return Err(format!("toggle_filter target \"{target}\" is not a panel"));
            }
        }
        for text in action
            .target
            .iter()
            .chain(action.text.iter())
            .chain(action.command.iter())
        {
            Template::check(text)?;
        }
        if let Some(when) = &action.when {
            check_expr(when).map_err(|e| format!("when: {e}"))?;
        }
        Ok(())
    }
}
