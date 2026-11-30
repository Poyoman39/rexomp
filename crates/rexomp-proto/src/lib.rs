//! Wire types of rexomp-next (architecture §12.7, §16.3).
//!
//! Serde types only; this crate does no IO.

/// Client-core JSON-RPC methods and notifications (§12.7).
pub mod rpc {}

/// Core-plugin JSON-RPC methods and notifications (§16.3).
pub mod plugin {}

/// Major version of the client-core protocol; clients with another major stop using RPC (§12.7).
pub const PROTOCOL_MAJOR: u32 = 1;

/// Plugin API major; the core refuses plugins built for another one (§16.2).
pub const PLUGIN_API: u32 = 1;
