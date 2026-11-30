//! Layered configuration of rexomp-next (architecture §12.3).
//!
//! Layers merge in order, later wins: defaults, the global file, its `[projects."<root>"]` tables,
//! the project dir file, the repo's `.rexomp.toml` and `.rexomp.local.toml`, then `REXOMP_*__*`
//! variables. Files are only read, never written. The global file is shared with rexomp 0.x, whose
//! own settings are ignored with a note.

mod load;
mod render;
mod schema;
mod tree;
mod views;

pub use load::{
    Files, LayerState, LayerStatus, Loaded, Loader, Project, RealFiles, Sources, build,
};
pub use render::render;
pub use schema::{Diagnostic, Severity};
pub use tree::{Layer, Node, Origin, Tree, Value, get};
pub use views::{Config, Location, Models, Placement, Timeouts, User, Zed};

#[cfg(test)]
mod tests;
