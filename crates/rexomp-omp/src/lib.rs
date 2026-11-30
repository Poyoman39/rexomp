//! omp port of rexomp-next (architecture §14).

pub mod agent;

/// omp argv builder, prompts and model roles (§7.6, §14.2).
pub mod argv {}

/// Embedded launch package written to a version-hashed dir and passed with `-e` (§14.1).
pub mod package {}

/// `omp usage` reading.
pub mod usage {}
