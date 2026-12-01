//! Signal escalation on the child's process group: each step's signal, then its wait.

use std::time::{Duration, Instant};

use signal_hook::consts::{SIGHUP, SIGINT, SIGKILL, SIGTERM};

pub struct Escalation {
    steps: &'static [(i32, Duration)],
    sent: usize,
    due: Option<Instant>,
}

impl Escalation {
    /// Pane closed, owner gone or state dir removed: HUP, 2 s, KILL (§15.2).
    pub const CLOSE: [(i32, Duration); 2] =
        [(SIGHUP, Duration::from_secs(2)), (SIGKILL, Duration::ZERO)];
    /// `term.stop`: INT, 3 s, TERM, 2 s, KILL (§15.2).
    pub const STOP: [(i32, Duration); 3] = [
        (SIGINT, Duration::from_secs(3)),
        (SIGTERM, Duration::from_secs(2)),
        (SIGKILL, Duration::ZERO),
    ];

    /// Starts at `now`; returns the first signal to send.
    pub fn start(steps: &'static [(i32, Duration)], now: Instant) -> (Escalation, i32) {
        let (signal, wait) = steps[0];
        let escalation = Escalation {
            steps,
            sent: 1,
            due: (steps.len() > 1).then(|| now + wait),
        };
        (escalation, signal)
    }

    /// When the next signal is due; `None` once the last one was sent.
    pub fn deadline(&self) -> Option<Instant> {
        self.due
    }

    /// The next signal when it is due at `now`.
    pub fn due(&mut self, now: Instant) -> Option<i32> {
        let due = self.due?;
        if now < due {
            return None;
        }
        let (signal, wait) = self.steps[self.sent];
        self.sent += 1;
        self.due = (self.sent < self.steps.len()).then(|| now + wait);
        Some(signal)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use signal_hook::consts::{SIGINT, SIGKILL, SIGTERM};

    use super::Escalation;

    #[test]
    fn a_stop_sends_int_then_term_after_3_s_then_kill_after_2_s_more() {
        let t0 = Instant::now();
        let at = |secs: f64| t0 + Duration::from_secs_f64(secs);
        let (mut stop, first) = Escalation::start(&Escalation::STOP, t0);
        assert_eq!(first, SIGINT);
        assert_eq!(stop.due(at(2.9)), None);
        assert_eq!(stop.due(at(3.0)), Some(SIGTERM));
        assert_eq!(stop.due(at(4.9)), None);
        assert_eq!(stop.due(at(5.0)), Some(SIGKILL));
        assert_eq!(stop.deadline(), None);
        assert_eq!(stop.due(at(60.0)), None);
    }
}
