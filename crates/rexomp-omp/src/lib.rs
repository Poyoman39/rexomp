//! omp port of rexomp-next (architecture §14).

pub mod agent;
pub mod prompt;
pub mod roles;

/// Embedded launch package written to a version-hashed dir and passed with `-e` (§14.1).
pub mod package {}

/// `omp usage` reading.
pub mod usage {}
