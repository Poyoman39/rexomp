//! Client of the rexomp core (architecture §5, §12.7).
//!
//! It never depends on the core crate: writes are queue-only, so it performs worktree and Rex
//! effects itself and queues them as intents, whether or not the core is up.

/// Core lifecycle seen from a client: running check, autostart, stop.
pub mod core;
/// Worker lifecycle: spawn, wrap, respawn, rename, ls, init and sync-main (§7–§9).
pub mod lifecycle;
/// `rexomp memory`: overlay reads, queued writes, client-side merge (§6.5).
pub mod memory;

/// Connection, handshake, kick and subscriptions.
pub mod rpc;

/// The core as seen from a client: live over the socket, or from disk.
pub mod health;

/// Layout fast path and its in-client fallback (§13.5).
pub mod layout {}

/// Effects run by the client: worktrees, Rex and hooks (§7.4).
pub mod effects {}
