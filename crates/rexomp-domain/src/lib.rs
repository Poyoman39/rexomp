//! Pure core of rexomp (architecture §11).
//!
//! No IO: no `std::fs`, `std::process`, networking or tokio, and time only through [`clock::Clock`].
//! The dependency-rule test and this crate's `clippy.toml` enforce it.

pub mod calendar;
pub mod clock;
pub mod duration;
pub mod expr;
pub mod ids;
pub mod inbox;
pub mod memory;
/// Ops and the idempotent reducer that applies them to the state (§12.5).
pub mod ops;
pub mod state;
pub mod trigger;

/// Layout planner: pane placement, reuse and equalize as pure plans (§13).
pub mod layout;

/// Spawn rules and refusals (§7).
pub mod spawn;

/// Wrap rules, resumable after each step (§8).
pub mod wrap;

/// Naming rules: slug, type, title, tab label.
pub mod naming;

/// View-models shared by the dashboard and the Work pane (§17).
pub mod view {}

/// Traits of the Rex, git and gh ports, implemented by the adapter crates and by fakes (§11).
pub mod ports;

/// Self-update: the policy behind the `Updater` port (§20.3).
pub mod update;
