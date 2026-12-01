//! State dir of rexomp-next (architecture §12.4–§12.6).
//!
//! Clients only append intents and read the overlay; the core is the only committer.

pub mod apply;
pub mod atomic;
pub mod clock;
pub mod error;
pub mod files;
pub mod import;
pub mod inbox;
pub mod intents;
pub mod journal;
pub mod memory;
pub mod migrate;
pub mod overlay;
pub mod paths;
pub mod status;
pub use error::{Result, StoreError};
