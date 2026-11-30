//! Terminal UI of rexomp-next (architecture §17, §18).

/// App shell, input and rendering loop.
pub mod shell {}

/// Generic widgets bound to data sources.
pub mod widgets {}

/// Dashboard definition engine: schema, merge, layout, hot reload (§18).
pub mod dashboard {}

/// Theme and button styles.
pub mod theme {}

/// Screensaver (§17.5).
pub mod screensaver {}
