//! Extension API of rexomp-next (architecture §16).
//!
//! Built-in modules and external plugins answer the same calls; only enabled plugins exist.

pub mod api;
pub mod builtin;
pub mod catalog;
pub mod external;
pub mod host;
pub mod manifest;
pub mod supervise;
