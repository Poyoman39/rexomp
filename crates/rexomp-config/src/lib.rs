//! Layered configuration of rexomp (architecture §12.3).
//!
//! Layers merge in order, later wins: defaults, the repo's `.rexomp/config.toml`, the global file,
//! its `[projects."<root>"]` tables, the project dir file, then `REXOMP_*__*` variables. The loader
//! only reads; `config set` and `project script set` write the user's own files through [`edit`]
//! and [`scripts`], keeping history. The global file is shared with rexomp 0.x, whose own settings are ignored with a note and kept by every edit.

pub mod edit;
pub mod history;
mod load;
pub mod migrate;
mod render;
mod roles;
mod schema;
pub mod scripts;
mod setup;
mod subagents;
mod tree;
pub mod triggers;
pub mod version;
mod views;

pub use load::{
    Files, LayerState, LayerStatus, Loaded, Loader, Project, RealFiles, Sources, build,
};
pub use render::{render, render_defaults};
pub use roles::SETTINGS_ROLES;
pub use schema::{COLOR_THEMES, Choice, Diagnostic, KeyInfo, PANEL_COLORS, Severity, keys};
pub use setup::SetupProgress;
pub use subagents::{SubagentDef, SubagentUse, Subagents};
pub use tree::{Layer, Node, Origin, Tree, Value, get};
pub use views::{
    AgentSetting, Config, Location, Models, Placement, SubagentView, Timeouts, User, Wrap, Zed,
};

#[cfg(test)]
mod tests;
