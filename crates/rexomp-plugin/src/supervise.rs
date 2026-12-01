//! Restart policy of an external plugin (§16.6): backoff 1, 2, 4 … 60 s after a crash, and a
//! circuit breaker after 5 crashes in 10 minutes. Pure: time comes from the caller.

use std::collections::VecDeque;
use std::time::{Duration, SystemTime};

const FIRST_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
const BREAK_AFTER: usize = 5;
const BREAK_WINDOW: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, Default)]
pub struct Supervisor {
    crashes: VecDeque<SystemTime>,
    not_before: Option<SystemTime>,
    backoff: Option<Duration>,
    broken: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Go,
    /// Still in its backoff for this long.
    Wait(Duration),
    Broken,
}

impl Supervisor {
    pub fn may_start(&self, now: SystemTime) -> Start {
        if self.broken {
            return Start::Broken;
        }
        match self
            .not_before
            .and_then(|at| at.duration_since(now).ok())
            .filter(|left| !left.is_zero())
        {
            Some(left) => Start::Wait(left),
            None => Start::Go,
        }
    }

    /// The process died, hung or failed to start.
    pub fn crashed(&mut self, now: SystemTime) {
        self.crashes.push_back(now);
        while self
            .crashes
            .front()
            .is_some_and(|at| now.duration_since(*at).unwrap_or_default() > BREAK_WINDOW)
        {
            self.crashes.pop_front();
        }
        if self.crashes.len() >= BREAK_AFTER {
            self.broken = true;
        }
        let backoff = self
            .backoff
            .map_or(FIRST_BACKOFF, |last| (last * 2).min(MAX_BACKOFF));
        self.backoff = Some(backoff);
        self.not_before = Some(now + backoff);
    }

    /// A call succeeded: the next crash starts the backoff over.
    pub fn healthy(&mut self) {
        self.backoff = None;
    }

    pub fn crashes(&self) -> usize {
        self.crashes.len()
    }

    pub fn broken(&self) -> bool {
        self.broken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
    }

    #[test]
    fn restarts_back_off_and_double_up_to_a_minute() {
        let mut supervisor = Supervisor::default();
        assert_eq!(supervisor.may_start(at(0)), Start::Go);
        let mut now = 0;
        for expected in [1, 2, 4, 8] {
            supervisor.crashed(at(now));
            assert_eq!(
                supervisor.may_start(at(now)),
                Start::Wait(Duration::from_secs(expected))
            );
            now += expected;
            assert_eq!(supervisor.may_start(at(now)), Start::Go);
            // Spread out so the breaker stays open.
            now += 200;
        }
        supervisor.healthy();
        supervisor.crashed(at(now));
        assert_eq!(
            supervisor.may_start(at(now)),
            Start::Wait(Duration::from_secs(1))
        );
        let mut capped = Supervisor {
            backoff: Some(Duration::from_secs(40)),
            ..Supervisor::default()
        };
        capped.crashed(at(0));
        assert_eq!(capped.may_start(at(0)), Start::Wait(MAX_BACKOFF));
    }

    #[test]
    fn five_crashes_in_ten_minutes_break_the_circuit_until_restart() {
        let mut spread = Supervisor::default();
        for i in 0..6 {
            spread.crashed(at(i * 200));
        }
        assert!(!spread.broken(), "crashes older than 10 min do not count");
        let mut supervisor = Supervisor::default();
        for i in 0..5 {
            assert!(!supervisor.broken());
            supervisor.crashed(at(i * 60));
        }
        assert_eq!(supervisor.may_start(at(10_000)), Start::Broken);
    }
}
