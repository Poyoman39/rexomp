//! Client of the rexomp core (architecture §5, §12.7).
//!
//! It never depends on the core crate: writes are queue-only, so it performs worktree and Rex
//! effects itself and queues them as intents, whether or not the core is up.

/// The agent each role runs.
pub mod agent;
/// The last thing an agent said, from its transcript.
pub mod answer;
/// Core lifecycle seen from a client: running check, autostart, stop.
pub mod core;
pub mod editor;
/// rexompTab lifecycle: spawn, wrap, respawn, rename, ls, init and sync-main (§7–§9).
pub mod lifecycle;
/// `rexomp memory`: overlay reads, queued writes, client-side merge (§6.5).
pub mod memory;

/// Plugins: built-ins here, external ones through the core (§16.6).
pub mod plugins;

/// Connection, handshake, kick and subscriptions.
pub mod rpc;

/// Detection and script trials for the setup agent (§19).
pub mod setup;

/// The core as seen from a client: live over the socket, or from disk.
pub mod health;

/// Layout executor: plans through the domain, effects through the Rex port, rows as intents (§13.4).
pub mod layout;
/// Pane host: runs a pane's command, lingers for a handoff or a key, records the close (§15.1).
pub mod pane;
/// `rexomp term`: a named omp job in a service pane (§15.3).
pub mod term;
/// Self-update at launch (§20.3).
pub mod updates;
/// `rexomp view`: a subagent's transcript, streamed (§15.4).
pub mod view;
