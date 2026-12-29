//! rexomp core daemon of rexomp (architecture §4.1, §5, §10.8).
//!
//! It speeds clients up but is never a gate: clients keep working when it is down.

/// Actor loop and leader lock.
pub mod actor;

/// Unix socket JSON-RPC server (§12.7).
pub(crate) mod server;

/// The project's external plugins, hosted once for every client (§16.6).
pub mod plugins;

/// Scheduler of cached jobs: PR, usage, deploy, work sources.
pub mod scheduler;

pub mod session;

/// The life of subs: end, questions, pings.
pub(crate) mod subs;
