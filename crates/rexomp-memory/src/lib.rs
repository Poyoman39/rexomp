//! Memory tree of rexomp-next (architecture §6).

/// Memory files and their index.
pub mod tree {}

/// Revisions and 3-way merge of concurrent writes (§6.5).
pub mod merge {}

/// History and compaction (§6.5).
pub mod history {}

/// Size budgets of what agents read (§6.3).
pub mod budget {}
