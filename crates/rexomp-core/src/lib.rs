//! rexomp core daemon of rexomp-next (architecture §4.1, §5, §10.8).
//!
//! It speeds clients up but is never a gate: clients keep working when it is down.

/// Actor loop and leader lock.
pub mod actor {}

/// Unix socket JSON-RPC server (§12.7).
pub mod server {}

/// Supervisors of background loops and plugins.
pub mod supervise {}

/// Scheduler of cached jobs: PR, usage, deploy, work sources.
pub mod scheduler {}

/// Inbox notifier, exactly once across masters (§6.4).
pub mod inbox {}
