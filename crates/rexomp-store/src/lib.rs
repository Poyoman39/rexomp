//! State dir of rexomp-next (architecture §12.4–§12.6).
//!
//! Clients only append intents and read the overlay; the core is the only committer.

pub mod apply;
pub mod atomic;
pub mod clock;
pub mod error;
pub mod files;
pub mod intents;
pub mod journal;
pub mod memory;
pub mod migrate;
pub mod overlay;
pub mod paths;
pub mod status;

/// Imports from eclips and rexomp 0.9 (§12.6).
pub mod import {}

pub use error::{Result, StoreError};
