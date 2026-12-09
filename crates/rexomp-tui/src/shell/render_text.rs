use std::collections::HashMap;
use std::thread;

use super::{CommandRunner, Host, now_ms};
use crate::dashboard::Dashboard;
use crate::data::SourceData;
use crate::def::Definition;

/// Source results by id, as `render_text` fetches them.
pub type Fetched = HashMap<String, Result<SourceData, String>>;

fn text_dashboard(mut def: Definition, view: &str, project: &str, host: &dyn Host) -> Dashboard {
    def.retain_plugins(&host.plugins());
    let mut dash = Dashboard::new(def, view, project);
    (dash.look, dash.warning) = host.look();
    dash
}

/// The source ids a view shows at any of these sizes.
pub fn text_sources(
    def: Definition,
    view: &str,
    project: &str,
    host: &dyn Host,
    sizes: &[(u16, u16)],
) -> Vec<String> {
    let dash = text_dashboard(def, view, project, host);
    let mut ids = Vec::new();
    for &(width, height) in sizes {
        for id in dash.sources(width, height) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

/// Fetches sources synchronously, all at once.
pub fn fetch(def: &Definition, ids: &[String], host: &dyn Host) -> Fetched {
    let fetch_one = |id: &str| {
        let result = match id.strip_prefix("command:") {
            Some(name) => match def.sources.get(name) {
                Some(source) => CommandRunner::run(source, host),
                None => Err("no such source".to_owned()),
            },
            None => host.builtin(id.strip_prefix("builtin:").unwrap_or(id)),
        };
        result.map(|mut data| {
            data.fetched_at = Some(now_ms());
            data
        })
    };
    thread::scope(|scope| {
        let handles: Vec<_> = ids
            .iter()
            .map(|id| (id, scope.spawn(|| fetch_one(id))))
            .collect();
        handles
            .into_iter()
            .map(|(id, handle)| {
                let result = handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                (id.clone(), result)
            })
            .collect()
    })
}

/// Renders a view once to plain text from fetched sources.
pub fn render_fetched(
    def: Definition,
    view: &str,
    project: &str,
    host: &dyn Host,
    fetched: &Fetched,
    width: u16,
    height: u16,
) -> String {
    draw_text(
        text_dashboard(def, view, project, host),
        fetched,
        width,
        height,
    )
}

/// Renders a view once to plain text, sources fetched synchronously: `dashboard render` uses it.
pub fn render_text(
    def: Definition,
    view: &str,
    project: &str,
    host: &dyn Host,
    width: u16,
    height: u16,
) -> String {
    let dash = text_dashboard(def, view, project, host);
    let fetched = fetch(dash.definition(), &dash.sources(width, height), host);
    draw_text(dash, &fetched, width, height)
}

fn draw_text(mut dash: Dashboard, fetched: &Fetched, width: u16, height: u16) -> String {
    for id in dash.sources(width, height) {
        let Some(result) = fetched.get(&id) else {
            continue;
        };
        let data = match result {
            Ok(data) => data.clone(),
            Err(error) => SourceData {
                stale: true,
                error: Some(error.clone()),
                ..SourceData::default()
            },
        };
        dash.set_data(&id, data);
    }
    let area = ratatui::layout::Rect::new(0, 0, width, height);
    let mut buf = ratatui::buffer::Buffer::empty(area);
    dash.render(area, &mut buf, now_ms());
    crate::text::plain(&buf)
}
