//! Memory tree of rexomp-next (architecture §6): paths, formats and budgets, revisions, 3-way
//! merge and the generated files. The store does the IO; the core is the only writer.

pub mod format;
pub mod kit;
pub mod tree;

pub use kit::Kit;
