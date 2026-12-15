use std::time::{SystemTime, UNIX_EPOCH};

use rexomp_domain::clock::Clock;

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// Unix milliseconds, the unit of every timestamp in the state.
pub trait Millis {
    fn millis(&self) -> u64;
}

impl<C: Clock + ?Sized> Millis for C {
    fn millis(&self) -> u64 {
        self.now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0)
    }
}

/// A clock stopped at the given Unix milliseconds, for tests.
#[cfg(any(test, feature = "test-support"))]
pub struct FixedClock(pub u64);

#[cfg(any(test, feature = "test-support"))]
impl Clock for FixedClock {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + std::time::Duration::from_millis(self.0)
    }
}
