pub mod holiday;
mod saver;
pub mod sprite;
pub mod tab;

use ratatui::buffer::Buffer;
use rexomp_domain::layout::Rect;
use saver::Saver;
use std::time::{Duration, Instant};
use tab::{Scene, Tab, TabLink};

pub const FRAME: Duration = Duration::from_millis(83);
const FOLLOW_POLL: Duration = Duration::from_millis(500);
const CHROME_ROWS: u16 = 4;

struct Linked {
    scene: Scene,
    offset: (i32, i32),
    world: Buffer,
}

fn to_world_size(size: u16, share: f64) -> u16 {
    (f64::from(size) / share).round() as u16
}

fn to_offset(share: f64, size: u16) -> i32 {
    (share * f64::from(size)).round() as i32
}

fn pull(target: &mut Buffer, source: &Buffer, (dx, dy): (i32, i32)) {
    let span = |size: u16, other: u16, shift: i32| {
        (-shift).max(0)..i32::from(size).min(i32::from(other) - shift)
    };
    let columns = span(target.area.width, source.area.width, dx);
    span(target.area.height, source.area.height, dy)
        .flat_map(|y| columns.clone().map(move |x| (x, y)))
        .filter_map(|(x, y)| {
            Some((
                (u16::try_from(x).ok()?, u16::try_from(y).ok()?),
                (u16::try_from(x + dx).ok()?, u16::try_from(y + dy).ok()?),
            ))
        })
        .for_each(|(to, from)| target[to].clone_from(&source[from]));
}

pub struct Idle {
    after: Option<Duration>,
    last_input: Instant,
    input_ms: u64,
    saver: Option<Saver>,
    screen: Option<Buffer>,
    linked: Option<Linked>,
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
            linked: None,
            next_frame: Instant::now(),
            tab,
        }
    }

    fn is_leading(&self) -> bool {
        self.tab.as_ref().is_none_or(Tab::is_leading)
    }

    fn get_place(&self) -> Option<(Rect, Rect)> {
        self.tab
            .as_ref()
            .filter(|tab| tab.is_linked())
            .and_then(Tab::get_place)
    }

    fn get_scene(&self) -> Option<Scene> {
        self.tab
            .as_ref()
            .and_then(Tab::get_scene)
            .filter(|scene| scene.start_ms > self.input_ms)
    }

    fn is_linked(&self) -> bool {
        self.get_place().is_some()
    }

    pub fn sync(&mut self) -> bool {
        let wake = self.tab.as_ref().map_or(0, Tab::get_wake_ms);
        let moved = self.get_scene().zip(self.get_place()).filter(|(scene, _)| {
            self.linked
                .as_ref()
                .is_some_and(|linked| linked.scene != *scene)
        });
        if wake > self.input_ms {
            self.last_input = Instant::now();
            self.input_ms = wake;
            self.screen = None;
            self.linked = None;
            self.saver.take().is_some()
        } else if let Some((scene, (rect, _))) = moved {
            self.link(scene, rect);
            false
        } else if self.running() && self.linked.is_none() && !self.is_leading() {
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
        self.linked = None;
        self.saver.take().is_some()
    }

    pub fn stop(&mut self) {
        self.screen = None;
        self.linked = None;
        self.saver = None;
    }

    pub fn due(&self) -> bool {
        !self.running()
            && self
                .after
                .is_some_and(|after| self.last_input.elapsed() >= after)
            && (self.is_leading() || self.is_linked())
    }

    pub fn start(&mut self, screen: Buffer) {
        let seed =
            u32::try_from(self.last_input.elapsed().as_nanos() % u128::from(u32::MAX)).unwrap_or(1);
        match self.get_place() {
            Some((rect, area)) => {
                let scene = self
                    .get_scene()
                    .unwrap_or_else(|| self.propose(&screen, (rect, area), seed));
                self.link(scene, rect);
            }
            None => self.saver = Some(Saver::new(screen.area.width, screen.area.height, seed)),
        }
        self.screen = Some(screen);
        self.next_frame = Instant::now();
    }

    fn propose(&self, screen: &Buffer, (rect, area): (Rect, Rect), seed: u32) -> Scene {
        let scene = Scene {
            start_ms: tab::now_ms(),
            seed,
            width: to_world_size(screen.area.width, rect.w / area.w),
            height: to_world_size(screen.area.height + CHROME_ROWS, rect.h / area.h),
            area,
        };
        if let Some(tab) = &self.tab {
            tab.propose(scene);
        }
        scene
    }

    fn link(&mut self, scene: Scene, rect: Rect) {
        self.saver = Some(Saver::new(scene.width, scene.height, scene.seed).linked());
        self.linked = Some(Linked {
            scene,
            offset: (
                to_offset((rect.x - scene.area.x) / scene.area.w, scene.width),
                to_offset((rect.y - scene.area.y) / scene.area.h, scene.height)
                    + i32::from(CHROME_ROWS),
            ),
            world: Buffer::empty(ratatui::layout::Rect::new(0, 0, scene.width, scene.height)),
        });
    }

    pub fn wait(&self, refresh: Instant) -> Duration {
        let now = Instant::now();
        let idle = self
            .after
            .filter(|_| !self.running())
            .map(|after| self.last_input + after)
            .map(|deadline| {
                if self.is_leading() || self.is_linked() {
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
        if let (Some(saver), Some(screen), Some(linked)) = (
            self.saver.as_mut(),
            self.screen.as_ref(),
            self.linked.as_mut(),
        ) {
            let elapsed = tab::now_ms().saturating_sub(linked.scene.start_ms);
            let ticks = u64::try_from(FRAME.as_millis()).map_or(0, |frame| elapsed / frame);
            let target = u32::try_from(ticks).unwrap_or(u32::MAX);
            let (x, y) = linked.offset;
            linked.world.reset();
            pull(&mut linked.world, screen, (-x, -y));
            (saver.get_tick()..target).for_each(|_| saver.step(&linked.world));
            saver.draw(&mut linked.world);
            buffer.reset();
            pull(buffer, screen, (0, 0));
            pull(buffer, &linked.world, linked.offset);
        } else if let (Some(saver), Some(screen)) = (self.saver.as_mut(), self.screen.as_ref())
            && saver.fits(buffer)
            && saver.fits(screen)
        {
            buffer.clone_from(screen);
            saver.step(screen);
            saver.draw(buffer);
        }
    }
}
