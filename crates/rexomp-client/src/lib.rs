//! Client of the rexomp core (architecture §5, §12.7).
//!
//! It never depends on the core crate: when the core is down it runs effects itself and queues intents.

/// Connection, handshake, kick and subscriptions.
pub mod rpc {}

/// Layout fast path and its in-client fallback (§13.5).
pub mod layout {}

/// Effects run in the client when the core is down.
pub mod fallback {}
