use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;
use toml::{Table, Value};

use super::{CommandSource, DefError, Definition, Definitions, EMBEDDED, LayerText, Panel, View};

type ErrorAt<'a> = dyn FnMut(&str, &str, Option<&str>, String) + 'a;

impl Definitions {
    /// The default, then each layer that exists; a missing file is no layer, an unreadable one
    /// is an error.
    pub fn layers(files: &[PathBuf]) -> Result<Vec<LayerText>, Vec<DefError>> {
        let mut layers = vec![LayerText {
            file: None,
            text: EMBEDDED.to_owned(),
        }];
        let mut errors = Vec::new();
        for file in files {
            match std::fs::read_to_string(file) {
                Ok(text) => layers.push(LayerText {
                    file: Some(file.clone()),
                    text,
                }),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => errors.push(DefError {
                    file: Some(file.clone()),
                    line: None,
                    message: format!("cannot read: {error}"),
                }),
            }
        }
        if errors.is_empty() {
            Ok(layers)
        } else {
            Err(errors)
        }
    }

    /// Merges and validates; every problem is reported, none is applied.
    pub fn load(layers: &[LayerText]) -> Result<Definition, Vec<DefError>> {
        let parsed = Self::parse_layers(layers)?;
        let (merged, mut errors, warnings) = Self::merge_layers(&parsed);
        // Where each entry was last set, to locate errors.
        let locate =
            |section: &str, id: &str, needle: Option<&str>| -> (Option<PathBuf>, Option<usize>) {
                for (layer, table) in parsed.iter().rev() {
                    if table
                        .get(section)
                        .and_then(Value::as_table)
                        .is_some_and(|t| t.contains_key(id))
                    {
                        return (
                            layer.file.clone(),
                            find_line(&layer.text, section, id, needle),
                        );
                    }
                }
                (None, None)
            };
        let mut error = |section: &str, id: &str, needle: Option<&str>, message: String| {
            let (file, line) = locate(section, id, needle);
            errors.push(DefError {
                file,
                line,
                message,
            });
        };
        let panels = Self::load_panels(&merged, &mut error);
        let sources = Self::load_sources(&merged, &mut error);
        let views = Self::load_views(&merged, &mut error);
        let styles = Self::load_styles(&merged, &mut error);
        Self::unknown_keys(&merged, &mut error);
        let definition = Definition {
            views,
            panels,
            sources,
            styles,
            warnings,
        };
        for (section, id, needle, message) in Self::check(&definition) {
            error(section, &id, needle.as_deref(), message);
        }
        if errors.is_empty() {
            Ok(definition)
        } else {
            Err(errors)
        }
    }

    fn parse_layers(layers: &[LayerText]) -> Result<Vec<(&LayerText, Table)>, Vec<DefError>> {
        let mut errors = Vec::new();
        let mut parsed = Vec::new();
        for layer in layers {
            let upgraded = layer
                .file
                .as_ref()
                .and_then(|_| crate::migrate::upgrade(&layer.text));
            match upgraded.as_deref().unwrap_or(&layer.text).parse::<Table>() {
                Ok(table) => parsed.push((layer, table)),
                Err(error) => errors.push(DefError {
                    file: layer.file.clone(),
                    line: error.span().map(|span| line_of(&layer.text, span.start)),
                    message: format!("invalid TOML: {}", error.message().trim()),
                }),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(parsed)
    }

    fn merge_layers(parsed: &[(&LayerText, Table)]) -> (Table, Vec<DefError>, Vec<String>) {
        let mut merged = Table::new();
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        for (layer, table) in parsed {
            let located = |id: &str, needle: String, message: String| DefError {
                file: layer.file.clone(),
                line: find_line(&layer.text, "panels", id, Some(&needle)),
                message,
            };
            errors.extend(
                Self::find_inherited_clashes(&merged, table)
                    .into_iter()
                    .map(|(id, key)| {
                        located(
                            &id,
                            format!("key = \"{key}\""),
                            format!(
                                "panels.{id}: key \"{key}\" is already used by an inherited button"
                            ),
                        )
                    }),
            );
            warnings.extend(
                Self::find_unknown_ids(&merged, table)
                    .into_iter()
                    .map(|(id, button)| {
                        located(
                            &id,
                            format!("id = \"{button}\""),
                            format!(
                                "panels.{id}: id \"{button}\" matches no inherited button; added as a new button"
                            ),
                        )
                        .to_string()
                    }),
            );
            Self::merge(&mut merged, table.clone());
        }
        (merged, errors, warnings)
    }

    fn load_panels(merged: &Table, error: &mut ErrorAt<'_>) -> BTreeMap<String, Panel> {
        let mut panels = BTreeMap::new();
        for (id, value) in merged
            .get("panels")
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default()
        {
            match Panel::deserialize(value) {
                Ok(panel) => {
                    panels.insert(id, panel);
                }
                Err(e) => {
                    let message = e.to_string();
                    let needle = message.split('`').nth(1).map(str::to_owned);
                    error(
                        "panels",
                        &id,
                        needle.as_deref(),
                        format!("panels.{id}: {}", first_line(&message)),
                    );
                }
            }
        }
        panels
    }

    fn load_sources(merged: &Table, error: &mut ErrorAt<'_>) -> BTreeMap<String, CommandSource> {
        let mut sources = BTreeMap::new();
        for (id, value) in merged
            .get("sources")
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default()
        {
            match CommandSource::deserialize(value) {
                Ok(source) => {
                    sources.insert(id, source);
                }
                Err(e) => {
                    let message = e.to_string();
                    error(
                        "sources",
                        &id,
                        None,
                        format!("sources.{id}: {}", first_line(&message)),
                    );
                }
            }
        }
        sources
    }

    fn load_views(merged: &Table, error: &mut ErrorAt<'_>) -> BTreeMap<String, View> {
        let mut views = BTreeMap::new();
        for (id, value) in merged
            .get("views")
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default()
        {
            match View::deserialize(value) {
                Ok(view) => {
                    views.insert(id, view);
                }
                Err(e) => error(
                    "views",
                    &id,
                    None,
                    format!("views.{id}: {}", first_line(&e.to_string())),
                ),
            }
        }
        views
    }

    fn load_styles(merged: &Table, error: &mut ErrorAt<'_>) -> BTreeMap<String, String> {
        let mut styles = BTreeMap::new();
        for (name, value) in merged
            .get("styles")
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default()
        {
            match value.as_str() {
                Some(style) => {
                    styles.insert(name, style.to_owned());
                }
                None => error(
                    "styles",
                    &name,
                    None,
                    format!("styles.{name}: expected a style string like \"bold bg:#282c38\""),
                ),
            }
        }
        styles
    }

    fn unknown_keys(merged: &Table, error: &mut ErrorAt<'_>) {
        for key in merged.keys().filter(|k| {
            ![
                "v",
                "views",
                "panels",
                "sources",
                "styles",
                "templates",
                "builtins",
            ]
            .contains(&k.as_str())
        }) {
            error(
                "",
                "",
                Some(key),
                format!(
                    "unknown key `{key}` (expected v, views, panels, sources, styles, templates, builtins)"
                ),
            );
        }
    }

    /// Tables merge by key; `remove = true` deletes a panel or source; `layouts` replace whole,
    /// and so drop the `panes` below them unless they come with their own.
    fn merge(base: &mut Table, over: Table) {
        for (key, value) in over {
            match (base.get_mut(&key), value) {
                (Some(Value::Table(base_table)), Value::Table(over_table)) => {
                    if over_table.get("remove").and_then(Value::as_bool) == Some(true) {
                        base.remove(&key);
                        continue;
                    }
                    if over_table.contains_key("layouts") && !over_table.contains_key("panes") {
                        base_table.remove("panes");
                    }
                    Self::merge(base_table, over_table);
                }
                (_, Value::Table(over_table))
                    if over_table.get("remove").and_then(Value::as_bool) == Some(true) =>
                {
                    base.remove(&key);
                }
                (_, Value::Table(over_table)) => {
                    let mut fresh = Table::new();
                    Self::merge(&mut fresh, over_table);
                    base.insert(key, Value::Table(fresh));
                }
                (below, Value::Array(items)) if items.iter().any(is_inherited_marker) => {
                    let mut inherited = below
                        .and_then(Value::as_array_mut)
                        .map(std::mem::take)
                        .unwrap_or_default();
                    let items: Vec<Value> = items
                        .into_iter()
                        .filter_map(|item| {
                            let target = item_id(&item)
                                .and_then(|id| {
                                    inherited.iter_mut().find(|i| item_id(i) == Some(id))
                                })
                                .and_then(Value::as_table_mut);
                            match (target, item) {
                                (Some(target), Value::Table(over)) => {
                                    target.extend(over);
                                    None
                                }
                                (_, item) => Some(item),
                            }
                        })
                        .collect();
                    let expanded = items
                        .into_iter()
                        .flat_map(|item| {
                            if is_inherited_marker(&item) {
                                inherited.clone()
                            } else {
                                vec![item]
                            }
                        })
                        .collect();
                    base.insert(key, Value::Array(expanded));
                }
                (_, value) => {
                    base.insert(key, value);
                }
            }
        }
    }

    fn find_inherited_clashes(base: &Table, over: &Table) -> Vec<(String, String)> {
        marked_buttons(base, over)
            .flat_map(|(id, inherited, buttons)| {
                let keys: Vec<&str> = list_button_keys(inherited).collect();
                buttons
                    .iter()
                    .filter(|button| !overrides(inherited, button))
                    .filter_map(|button| button.get("key")?.as_str())
                    .filter(|key| keys.contains(key))
                    .map(|key| (id.clone(), key.to_owned()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn find_unknown_ids(base: &Table, over: &Table) -> Vec<(String, String)> {
        marked_buttons(base, over)
            .flat_map(|(id, inherited, buttons)| {
                buttons
                    .iter()
                    .filter(|button| !overrides(inherited, button))
                    .filter_map(item_id)
                    .map(|button| (id.clone(), button.to_owned()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

fn marked_buttons<'a>(
    base: &'a Table,
    over: &'a Table,
) -> impl Iterator<Item = (&'a String, &'a [Value], &'a [Value])> {
    over.get("panels")
        .and_then(Value::as_table)
        .into_iter()
        .flatten()
        .filter_map(|(id, panel)| Some((id, panel.get("buttons")?.as_array()?)))
        .filter(|(_, buttons)| buttons.iter().any(is_inherited_marker))
        .map(|(id, buttons)| {
            let inherited = base
                .get("panels")
                .and_then(|panels| panels.get(id))
                .and_then(|panel| panel.get("buttons"))
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            (id, inherited, buttons.as_slice())
        })
}

fn item_id(value: &Value) -> Option<&str> {
    value.get("id")?.as_str()
}

fn overrides(inherited: &[Value], button: &Value) -> bool {
    item_id(button).is_some_and(|id| inherited.iter().any(|i| item_id(i) == Some(id)))
}

fn is_inherited_marker(value: &Value) -> bool {
    value.as_str() == Some("...")
}

fn list_button_keys(buttons: &[Value]) -> impl Iterator<Item = &str> {
    buttons
        .iter()
        .filter_map(|button| button.get("key")?.as_str())
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or(text).trim()
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

/// The line of `[section.id]` (or `section.id` keys), then of `needle` after it when given.
fn find_line(text: &str, section: &str, id: &str, needle: Option<&str>) -> Option<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let header = if section.is_empty() {
        None
    } else {
        lines.iter().position(|line| {
            let line = line.trim();
            line.starts_with('[')
                && (line.contains(&format!("{section}.{id}]"))
                    || line.contains(&format!("{section}.{id}.")))
                || line.starts_with(&format!("{section}.{id}"))
        })
    };
    let start = header.unwrap_or(0);
    if let Some(needle) = needle.filter(|n| !n.is_empty()) {
        let end = lines
            .iter()
            .enumerate()
            .skip(start + 1)
            .find(|(_, line)| {
                line.trim_start().starts_with('[') && !line.trim_start().starts_with("[[")
            })
            .map_or(lines.len(), |(i, _)| i);
        if let Some(i) = (start..end).find(|i| lines[*i].contains(needle)) {
            return Some(i + 1);
        }
    }
    header.map(|i| i + 1)
}
