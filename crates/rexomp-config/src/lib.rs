//! Layered configuration of rexomp-next (architecture §12.3).

/// Config layers and their deep merge, later layer wins.
pub mod layers {}

/// Typed views of the merged config, one per module.
pub mod views {}
