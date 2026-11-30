//! Time source of the domain, so state machines are tested with fixed time.

use std::time::SystemTime;

pub trait Clock: Send + Sync {
    fn now(&self) -> SystemTime;
}
