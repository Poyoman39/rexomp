//! State dir of rexomp-next (architecture §12.4–§12.6).
//!
//! Clients only append intents and read the overlay; the core is the only committer.

/// Project identity and state paths (§12.4).
pub mod paths {}

/// Create-only intent files with ordered op ids (§12.5).
pub mod intents {}

/// Read-your-writes reads: state files plus pending intents (§12.5).
pub mod overlay {}

/// Core apply loop, journal and applied index (§12.5).
pub mod apply {}

/// Atomic file writes: tmp, fsync, rename or link.
pub mod atomic {}

/// Schema migrations N to N+1 (§12.5).
pub mod migrate {}

/// Imports from eclips and rexomp 0.9 (§12.6).
pub mod import {}
