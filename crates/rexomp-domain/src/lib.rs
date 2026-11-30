//! Pure core of rexomp-next (architecture §11).
//!
//! No IO: no `std::fs`, `std::process`, networking or tokio, and time only through [`clock::Clock`].
//! The dependency-rule test and this crate's `clippy.toml` enforce it.

pub mod calendar;
pub mod clock;
pub mod ids;
pub mod inbox;
pub mod memory;
/// Ops and the idempotent reducer that applies them to the state (§12.5).
pub mod ops;
pub mod state;

/// Layout planner: pane placement, reuse and equalize as pure plans (§13).
pub mod layout {}

/// Spawn state machine and its refusals (§7).
pub mod spawn {}

/// Wrap state machine, resumable after each step (§8).
pub mod wrap {}

/// Naming rules: slug, type, title, sentence case.
pub mod naming {}

/// View-models shared by the dashboard and the Work pane (§17).
pub mod view {}

/// Traits of the Rex, git, gh and omp ports, implemented by the adapter crates and by fakes (§11).
pub mod ports {}
