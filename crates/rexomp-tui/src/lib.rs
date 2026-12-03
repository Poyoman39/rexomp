//! Terminal UI of rexomp (architecture §17, §18): one app shell for the dashboard and the
//! Work pane, generic widgets over data sources, and the definition engine that makes both
//! user-editable without recompiling.

pub mod button;
pub mod dashboard;
pub mod data;
pub mod def;
pub mod dropdown;
pub mod format;
pub mod migrate;
pub mod onboarding;
pub mod shell;
pub mod templates;
pub mod text;
pub mod theme;

/// Pistache, from rexomp 0.x (§17.5): an overlay after idle minutes.
#[cfg(feature = "screensaver")]
pub mod screensaver;
