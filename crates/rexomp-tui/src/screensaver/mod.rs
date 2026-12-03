pub mod holiday;
mod saver;
pub mod sprite;
pub mod tab;

use ratatui::buffer::Buffer;
use saver::Saver;
use std::time::{Duration, Instant};
use tab::{Tab, TabLink};

pub const FRAME: Duration = Duration::from_millis(83);
const FOLLOW_POLL: Duration = Duration::from_millis(500);

pub struct Idle {
    after: Option<Duration>,
    last_input: Instant,
    input_ms: u64,
    saver: Option<Saver>,
    screen: Option<Buffer>,
    next_frame: Instant,
    tab: Option<Tab>,
}

#[cfg(debug_assertions)]
fn seconds_override() -> Option<Duration> {
    std::env::var("REXOMP_SCREENSAVER_SECONDS")
        .ok()?
        .parse()
        .ok()
        .map(Duration::from_secs)
}

#[cfg(not(debug_assertions))]
fn seconds_override() -> Option<Duration> {
    None
}

impl Idle {
    pub fn new(minutes: u64, link: Option<TabLink>) -> Idle {
        let after =
            seconds_override().or_else(|| (minutes > 0).then(|| Duration::from_secs(minutes * 60)));
        // Without a screensaver, no pane needs to know which one leads.
        Idle::build(after, link.filter(|_| after.is_some()).map(Tab::spawn))
    }

    fn build(after: Option<Duration>, tab: Option<Tab>) -> Idle {
        Idle {
            after,
            last_input: Instant::now(),
            input_ms: tab::now_ms(),
            saver: None,
            screen: None,
            next_frame: Instant::now(),
            tab,
        }
    }

    fn is_leading(&self) -> bool {
        self.tab.as_ref().is_none_or(Tab::is_leading)
    }

    pub fn sync(&mut self) -> bool {
        let wake = self.tab.as_ref().map_or(0, Tab::get_wake_ms);
        if wake > self.input_ms {
            self.last_input = Instant::now();
            self.input_ms = wake;
            self.screen = None;
            self.saver.take().is_some()
        } else if self.running() && !self.is_leading() {
            self.stop();
            true
        } else {
            false
        }
    }

    pub fn running(&self) -> bool {
        self.saver.is_some()
    }

    pub fn input(&mut self) -> bool {
        self.last_input = Instant::now();
        self.input_ms = tab::now_ms();
        if let Some(tab) = &self.tab {
            tab.raise(self.input_ms);
        }
        self.screen = None;
        self.saver.take().is_some()
    }

    pub fn stop(&mut self) {
        self.screen = None;
        self.saver = None;
    }

    pub fn due(&self) -> bool {
        !self.running()
            && self
                .after
                .is_some_and(|after| self.last_input.elapsed() >= after)
            && self.is_leading()
    }

    pub fn start(&mut self, screen: Buffer) {
        let seed =
            u32::try_from(self.last_input.elapsed().as_nanos() % u128::from(u32::MAX)).unwrap_or(1);
        self.saver = Some(Saver::new(screen.area.width, screen.area.height, seed));
        self.screen = Some(screen);
        self.next_frame = Instant::now();
    }

    pub fn wait(&self, refresh: Instant) -> Duration {
        let now = Instant::now();
        let idle = self
            .after
            .filter(|_| !self.running())
            .map(|after| self.last_input + after)
            .map(|deadline| {
                if self.is_leading() {
                    deadline
                } else {
                    deadline.max(now + FOLLOW_POLL)
                }
            });
        let frame = self.running().then_some(self.next_frame);
        [Some(refresh), idle, frame]
            .into_iter()
            .flatten()
            .min()
            .map_or(Duration::ZERO, |deadline| {
                deadline.saturating_duration_since(now)
            })
    }

    pub fn frame_due(&self) -> bool {
        self.running() && Instant::now() >= self.next_frame
    }

    pub fn animate(&mut self, buffer: &mut Buffer) {
        self.next_frame = Instant::now() + FRAME;
        if let (Some(saver), Some(screen)) = (self.saver.as_mut(), self.screen.as_ref())
            && saver.fits(buffer)
            && saver.fits(screen)
        {
            buffer.clone_from(screen);
            saver.step(screen);
            saver.draw(buffer);
        }
    }
}
