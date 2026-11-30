//! Extension API of rexomp-next (architecture §16).
//!
//! Built-in modules and external plugins implement the same traits.

/// Extension point traits (§16.3).
pub mod traits {}

/// Registry of enabled plugins (§16.5).
pub mod registry {}

/// `plugin.toml` manifest (§16.2).
pub mod manifest {}

/// External plugin host over stdio JSON-RPC, with supervision (§16.6).
pub mod external {}

/// Built-in scripts plugin: `init.sh`, `init-cleanup.sh`, `deploy.sh`.
pub mod scripts {}
