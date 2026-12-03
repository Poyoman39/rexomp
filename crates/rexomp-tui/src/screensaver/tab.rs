use rexomp_domain::layout::Rect;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BEAT: Duration = Duration::from_millis(500);
/// The pane's place, asked of Rex every 10 s: it moves only with the layout.
const LOCATE_EVERY: u64 = 20;
/// The heartbeat, written every second: well within [`FRESH_MS`].
const WRITE_EVERY: u64 = 2;
const FRESH_MS: u64 = 2000;

pub struct Place {
    pub window: String,
    pub rect: Rect,
}

pub struct TabLink {
    pub root: PathBuf,
    pub block: String,
    pub locate: Box<dyn Fn() -> Option<Place> + Send>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Peer {
    pub block: String,
    pub rect: Rect,
    pub at_ms: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Scene {
    pub start_ms: u64,
    pub seed: u32,
    pub width: u16,
    pub height: u16,
    pub area: Rect,
}

#[derive(Default)]
struct Status {
    leading: AtomicBool,
    linked: AtomicBool,
    place: Mutex<Option<(Rect, Rect)>>,
    scene: Mutex<Option<Scene>>,
    proposal: Mutex<Option<Scene>>,
    wake_ms: AtomicU64,
    raised_ms: AtomicU64,
    stop: AtomicBool,
    heartbeat: OnceLock<PathBuf>,
}

pub struct Tab {
    status: Arc<Status>,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

fn is_fresh(peer: &Peer, now_ms: u64) -> bool {
    now_ms.saturating_sub(peer.at_ms) < FRESH_MS
}

pub fn get_leader(peers: &[Peer], now_ms: u64) -> Option<&str> {
    peers
        .iter()
        .filter(|peer| is_fresh(peer, now_ms))
        .min_by(|a, b| {
            (b.rect.w * b.rect.h)
                .total_cmp(&(a.rect.w * a.rect.h))
                .then(a.rect.y.total_cmp(&b.rect.y))
                .then(a.rect.x.total_cmp(&b.rect.x))
                .then(a.block.cmp(&b.block))
        })
        .map(|peer| peer.block.as_str())
}

fn check_leading(own: &Peer, peers: &[Peer], now_ms: u64) -> bool {
    let all: Vec<Peer> = std::iter::once(own.clone())
        .chain(peers.iter().filter(|peer| peer.block != own.block).cloned())
        .collect();
    get_leader(&all, now_ms).is_none_or(|leader| leader == own.block)
}

fn get_area(own: &Peer, peers: &[Peer], now_ms: u64) -> Rect {
    let (left, top, right, bottom) = peers
        .iter()
        .filter(|peer| peer.block != own.block && is_fresh(peer, now_ms))
        .map(|peer| peer.rect)
        .fold(
            (
                own.rect.x,
                own.rect.y,
                own.rect.x + own.rect.w,
                own.rect.y + own.rect.h,
            ),
            |(left, top, right, bottom), rect| {
                (
                    left.min(rect.x),
                    top.min(rect.y),
                    right.max(rect.x + rect.w),
                    bottom.max(rect.y + rect.h),
                )
            },
        );
    Rect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
}

fn sanitize(id: &str) -> String {
    id.chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' => c,
            _ => '_',
        })
        .collect()
}

fn parse_peer(block: String, text: &str) -> Option<Peer> {
    let fields: Vec<&str> = text.split_whitespace().collect();
    match fields.as_slice() {
        [x, y, w, h, at] => Some(Peer {
            block,
            rect: Rect {
                x: x.parse().ok()?,
                y: y.parse().ok()?,
                w: w.parse().ok()?,
                h: h.parse().ok()?,
            },
            at_ms: at.parse().ok()?,
        }),
        _ => None,
    }
}

fn read_peers(dir: &Path) -> Vec<Peer> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "peer"))
                .filter_map(|path| {
                    let block = path.file_stem()?.to_str()?.to_string();
                    parse_peer(block, &fs::read_to_string(&path).ok()?)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_scene(text: &str) -> Option<Scene> {
    let fields: Vec<&str> = text.split_whitespace().collect();
    match fields.as_slice() {
        [start, seed, width, height, x, y, w, h] => Some(Scene {
            start_ms: start.parse().ok()?,
            seed: seed.parse().ok()?,
            width: width.parse().ok()?,
            height: height.parse().ok()?,
            area: Rect {
                x: x.parse().ok()?,
                y: y.parse().ok()?,
                w: w.parse().ok()?,
                h: h.parse().ok()?,
            },
        }),
        _ => None,
    }
}

fn read_ms(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn write_atomic(path: &Path, own: &str, text: &str) {
    let tmp = path.with_extension(format!("{own}.tmp"));
    let _ = fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, path));
}

impl Tab {
    pub fn spawn(link: TabLink) -> Tab {
        let status = Arc::new(Status {
            leading: AtomicBool::new(true),
            ..Status::default()
        });
        let shared = Arc::clone(&status);
        std::thread::spawn(move || {
            let own = sanitize(&link.block);
            let mut place: Option<Place> = None;
            let mut dir = PathBuf::new();
            for turn in (0u64..).take_while(|_| !shared.stop.load(Ordering::Relaxed)) {
                let mut moved = false;
                shared
                    .linked
                    .store(link.root.join("linked").exists(), Ordering::Relaxed);
                if turn.is_multiple_of(LOCATE_EVERY)
                    && let Some(found) = (link.locate)()
                {
                    moved = place
                        .as_ref()
                        .is_none_or(|p| p.window != found.window || p.rect != found.rect);
                    place = Some(found);
                }
                match &place {
                    Some(place) => {
                        if moved {
                            dir = link.root.join(sanitize(&place.window));
                            let _ = fs::create_dir_all(&dir);
                        }
                        Self::exchange_wake(&dir, &own, &shared);
                        Self::exchange_scene(&dir, &own, &shared);
                        if moved || turn.is_multiple_of(WRITE_EVERY) {
                            let leading = Self::write_beat(&dir, &own, place, &shared);
                            shared.leading.store(leading, Ordering::Relaxed);
                        }
                    }
                    None => shared.leading.store(true, Ordering::Relaxed),
                }
                std::thread::sleep(BEAT);
            }
        });
        Tab { status }
    }

    /// Hands this pane's last input to the window's other panes, and takes theirs.
    fn exchange_wake(dir: &Path, own: &str, status: &Status) {
        let wake = dir.join("wake");
        let raised = status.raised_ms.swap(0, Ordering::Relaxed);
        if raised > 0 {
            write_atomic(&wake, own, &raised.to_string());
        }
        if let Some(ms) = read_ms(&wake) {
            status.wake_ms.fetch_max(ms, Ordering::Relaxed);
        }
    }

    fn exchange_scene(dir: &Path, own: &str, status: &Status) {
        let path = dir.join("scene");
        let found = fs::read_to_string(&path)
            .ok()
            .as_deref()
            .and_then(parse_scene);
        let wake = status.wake_ms.load(Ordering::Relaxed);
        let proposal = status
            .proposal
            .lock()
            .ok()
            .and_then(|mut proposal| proposal.take());
        let scene = match proposal {
            Some(proposal) if found.is_none_or(|scene| scene.start_ms <= wake) => {
                write_atomic(
                    &path,
                    own,
                    &format!(
                        "{} {} {} {} {} {} {} {}",
                        proposal.start_ms,
                        proposal.seed,
                        proposal.width,
                        proposal.height,
                        proposal.area.x,
                        proposal.area.y,
                        proposal.area.w,
                        proposal.area.h
                    ),
                );
                Some(proposal)
            }
            _ => found,
        };
        if let Ok(mut current) = status.scene.lock() {
            *current = scene;
        }
    }

    fn write_beat(dir: &Path, own: &str, place: &Place, status: &Status) -> bool {
        let heartbeat = status
            .heartbeat
            .get_or_init(|| dir.join(format!("{own}.peer")));
        let now = now_ms();
        let rect = place.rect;
        if !status.stop.load(Ordering::Relaxed) {
            write_atomic(
                heartbeat,
                own,
                &format!("{} {} {} {} {now}", rect.x, rect.y, rect.w, rect.h),
            );
        }
        let own_peer = Peer {
            block: own.to_string(),
            rect,
            at_ms: now,
        };
        let peers = read_peers(dir);
        if let Ok(mut current) = status.place.lock() {
            *current = Some((rect, get_area(&own_peer, &peers, now)));
        }
        check_leading(&own_peer, &peers, now)
    }

    pub fn is_leading(&self) -> bool {
        self.status.leading.load(Ordering::Relaxed)
    }

    pub fn is_linked(&self) -> bool {
        self.status.linked.load(Ordering::Relaxed)
    }

    pub fn get_place(&self) -> Option<(Rect, Rect)> {
        self.status.place.lock().ok().and_then(|place| *place)
    }

    pub fn get_scene(&self) -> Option<Scene> {
        self.status.scene.lock().ok().and_then(|scene| *scene)
    }

    pub fn propose(&self, scene: Scene) {
        if let Ok(mut proposal) = self.status.proposal.lock() {
            *proposal = Some(scene);
        }
    }

    pub fn get_wake_ms(&self) -> u64 {
        self.status.wake_ms.load(Ordering::Relaxed)
    }

    pub fn raise(&self, at_ms: u64) {
        self.status.raised_ms.store(at_ms, Ordering::Relaxed);
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.status.stop.store(true, Ordering::Relaxed);
        if let Some(path) = self.status.heartbeat.get() {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Idle;
    use super::*;

    fn build_peer(block: &str, x: f64, y: f64, w: f64, h: f64, at_ms: u64) -> Peer {
        Peer {
            block: block.to_string(),
            rect: Rect { x, y, w, h },
            at_ms,
        }
    }

    fn build_tab(leading: bool) -> Tab {
        Tab {
            status: Arc::new(Status {
                leading: AtomicBool::new(leading),
                ..Status::default()
            }),
        }
    }

    #[test]
    fn largest_pane_leads() {
        let peers = [
            build_peer("a", 0.0, 0.0, 0.5, 0.5, 10_000),
            build_peer("b", 0.5, 0.0, 0.5, 1.0, 10_000),
            build_peer("c", 0.0, 0.5, 0.5, 0.5, 10_000),
        ];
        assert_eq!(get_leader(&peers, 10_500), Some("b"));
    }

    #[test]
    fn ties_break_by_position_then_id() {
        let by_y = [
            build_peer("a", 0.0, 0.5, 0.5, 0.5, 10_000),
            build_peer("b", 0.5, 0.0, 0.5, 0.5, 10_000),
        ];
        let by_x = [
            build_peer("a", 0.5, 0.0, 0.5, 0.5, 10_000),
            build_peer("b", 0.0, 0.0, 0.5, 0.5, 10_000),
        ];
        let by_id = [
            build_peer("b", 0.0, 0.0, 0.5, 0.5, 10_000),
            build_peer("a", 0.0, 0.0, 0.5, 0.5, 10_000),
        ];
        assert_eq!(get_leader(&by_y, 10_000), Some("b"));
        assert_eq!(get_leader(&by_x, 10_000), Some("b"));
        assert_eq!(get_leader(&by_id, 10_000), Some("a"));
    }

    #[test]
    fn stale_leader_hands_over() {
        let own = build_peer("small", 0.0, 0.5, 0.5, 0.5, 20_000);
        let peers = [build_peer("big", 0.0, 0.0, 1.0, 0.5, 17_000)];
        assert!(check_leading(&own, &peers, 20_000));
        let fresh = [build_peer("big", 0.0, 0.0, 1.0, 0.5, 19_000)];
        assert!(!check_leading(&own, &fresh, 20_000));
    }

    #[test]
    fn alone_pane_leads() {
        let own = build_peer("only", 0.0, 0.0, 0.2, 0.2, 5_000);
        assert!(check_leading(&own, &[], 5_000));
        assert!(check_leading(&own, std::slice::from_ref(&own), 5_000));
    }

    #[test]
    fn follower_never_starts() {
        let idle = Idle::build(Some(Duration::ZERO), Some(build_tab(false)));
        assert!(!idle.due());
        assert!(!idle.running());
        let leader = Idle::build(Some(Duration::ZERO), Some(build_tab(true)));
        assert!(leader.due());
    }

    #[test]
    fn heartbeat_parses() {
        assert_eq!(
            parse_peer("p".to_string(), "0 0.5 1 0.5 42\n"),
            Some(build_peer("p", 0.0, 0.5, 1.0, 0.5, 42))
        );
        assert_eq!(parse_peer("p".to_string(), "0 0.5 1"), None);
    }
}
