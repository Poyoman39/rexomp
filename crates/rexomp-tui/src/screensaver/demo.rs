use super::FRAME;
use super::saver::{self, NIGHT, Saver};
use crate::shell::now_ms;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use rexomp_domain::layout;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const HEARTBEAT: Duration = Duration::from_millis(500);
const FRESH_MS: u64 = 1500;
const LOCATE_EVERY: Duration = Duration::from_secs(2);
const DUSK_FRAMES: f32 = 40.0;
const SOURCE: &str = include_str!("sprite.rs");
const START: Play = Play {
    variant: 1,
    generation: 0,
    lullaby: false,
};
const KEYWORDS: [&str; 16] = [
    "fn", "let", "pub", "use", "impl", "match", "if", "else", "struct", "enum", "mod", "return",
    "self", "const", "mut", "for",
];

enum Msg {
    Input(Event),
    Located(Option<layout::Rect>),
}

#[derive(Clone, Copy, PartialEq)]
struct Play {
    variant: u8,
    generation: u64,
    lullaby: bool,
}

enum Control {
    Play(Play),
    Quit,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Alone,
    Leader,
    Follower,
}

#[derive(Clone, PartialEq)]
struct Peer {
    block: String,
    rect: Rect,
}

#[derive(Clone, PartialEq)]
struct Key {
    play: Play,
    role: Role,
    peers: Vec<Peer>,
    size: (u16, u16),
}

enum Scene {
    Local(Saver),
    Dim(f32),
    Tab {
        saver: Saver,
        tab: Buffer,
        peers: Vec<Peer>,
    },
    Mirror {
        path: PathBuf,
        frame: Buffer,
        modified: Option<SystemTime>,
    },
}

struct Pane {
    dir: PathBuf,
    block: String,
    title: String,
    screen: Buffer,
    located: Option<layout::Rect>,
    beat: Option<(Instant, Rect)>,
    scene: Option<(Key, Scene)>,
    screens: HashMap<String, (SystemTime, Buffer)>,
}

pub fn run(
    dir: PathBuf,
    block: String,
    title: String,
    locate: impl Fn() -> Option<layout::Rect> + Send + 'static,
) -> io::Result<()> {
    let (tx, rx) = mpsc::channel();
    let input = tx.clone();
    thread::spawn(move || {
        std::iter::from_fn(|| event::read().ok())
            .try_for_each(|event| input.send(Msg::Input(event)))
    });
    let location = tx.clone();
    thread::spawn(move || {
        std::iter::repeat_with(&locate).try_for_each(|rect| {
            location.send(Msg::Located(rect))?;
            thread::sleep(LOCATE_EVERY);
            Ok::<(), mpsc::SendError<Msg>>(())
        })
    });

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
    terminal.hide_cursor()?;
    let mut pane = Pane {
        screen: Buffer::empty(Rect::default()),
        dir,
        block,
        title,
        located: None,
        beat: None,
        scene: None,
        screens: HashMap::new(),
    };
    let result = pane.run(&mut terminal, &rx);
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    let _ = disable_raw_mode();
    ["peer", "screen", "frame"].iter().for_each(|kind| {
        let _ = fs::remove_file(pane.dir.join(format!("{}.{kind}", pane.block)));
    });
    drop(tx);
    result
}

impl Pane {
    fn run(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
        rx: &mpsc::Receiver<Msg>,
    ) -> io::Result<()> {
        let mut next_frame = Instant::now();
        loop {
            match rx.recv_timeout(next_frame.saturating_duration_since(Instant::now())) {
                Ok(Msg::Input(Event::Key(key))) if key.kind == KeyEventKind::Press => {
                    if is_interrupt(key) {
                        return Ok(());
                    }
                    self.press(key.code);
                }
                Ok(Msg::Located(rect)) => self.located = rect.or(self.located),
                Ok(Msg::Input(Event::Resize(..))) => next_frame = Instant::now(),
                Ok(Msg::Input(_))
                | Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
            }
            if Instant::now() >= next_frame {
                next_frame = Instant::now() + FRAME;
                if !self.render(terminal)? {
                    return Ok(());
                }
            }
        }
    }

    fn press(&self, code: KeyCode) {
        let current = read_play(&self.dir);
        let next = |variant: u8, lullaby: bool| Play {
            variant,
            generation: current.generation + 1,
            lullaby,
        };
        let control = match code {
            KeyCode::Char('q') => Some("quit".to_string()),
            KeyCode::Char(key @ '1'..='3') => u8::try_from(key.to_digit(10).unwrap_or(1))
                .ok()
                .map(|variant| to_control_text(next(variant, false))),
            KeyCode::Char('l') => Some(to_control_text(next(current.variant, true))),
            _ => None,
        };
        if let Some(text) = control {
            write_atomic(&self.dir, "control", &text);
        }
    }

    fn render(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    ) -> io::Result<bool> {
        let size = terminal.size()?;
        if (size.width, size.height) != (self.screen.area.width, self.screen.area.height) {
            self.screen = build_screen(&self.title, size.width, size.height);
            write_atomic(
                &self.dir,
                &format!("{}.screen", self.block),
                &to_text(&self.screen),
            );
        }
        let own = self
            .located
            .and_then(|norm| to_tab_rect(norm, size.width, size.height));
        if let Some(rect) = own
            && self
                .beat
                .is_none_or(|(at, sent)| sent != rect || at.elapsed() >= HEARTBEAT)
        {
            write_atomic(
                &self.dir,
                &format!("{}.peer", self.block),
                &format!(
                    "{} {} {} {} {}",
                    rect.x,
                    rect.y,
                    rect.width,
                    rect.height,
                    now_ms()
                ),
            );
            self.beat = Some((Instant::now(), rect));
        }
        let Control::Play(play) = read_control(&self.dir) else {
            return Ok(false);
        };
        let peers = own.map_or_else(Vec::new, |rect| self.read_peers(rect));
        let role = match peers.iter().position(|peer| peer.block == self.block) {
            Some(_) if peers.len() < 2 => Role::Alone,
            Some(0) => Role::Leader,
            Some(_) => Role::Follower,
            None => Role::Alone,
        };
        let key = Key {
            play,
            role,
            peers: if role == Role::Alone {
                Vec::new()
            } else {
                peers
            },
            size: (size.width, size.height),
        };
        if self
            .scene
            .as_ref()
            .is_none_or(|(current, _)| *current != key)
        {
            let scene = self.build_scene(&key);
            self.scene = Some((key, scene));
        }
        let (screen, dir) = (&self.screen, &self.dir);
        if let Some((_, scene)) = self.scene.as_mut() {
            terminal.draw(|frame| scene.draw(screen, dir, frame.buffer_mut()))?;
        }
        Ok(true)
    }

    fn read_peers(&self, own: Rect) -> Vec<Peer> {
        let now = now_ms();
        let mut peers = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let block = name.strip_suffix(".peer")?;
                (block != self.block).then_some(())?;
                let text = fs::read_to_string(entry.path()).ok()?;
                to_peer(block, &text, now)
            })
            .chain(std::iter::once(Peer {
                block: self.block.clone(),
                rect: own,
            }))
            .collect::<Vec<_>>();
        peers.sort_by(|a, b| {
            b.rect
                .area()
                .cmp(&a.rect.area())
                .then(a.rect.y.cmp(&b.rect.y))
                .then(a.rect.x.cmp(&b.rect.x))
                .then_with(|| a.block.cmp(&b.block))
        });
        peers
    }

    fn build_scene(&mut self, key: &Key) -> Scene {
        let seed = u32::try_from(now_ms() % u64::from(u32::MAX)).unwrap_or(1);
        let lullaby = |saver: Saver| {
            if key.play.lullaby {
                saver.lullaby()
            } else {
                saver
            }
        };
        match (key.role, key.play.variant) {
            (Role::Alone, _) | (Role::Leader, 1) => {
                Scene::Local(lullaby(Saver::new(key.size.0, key.size.1, seed)))
            }
            (Role::Follower, 1) => Scene::Dim(1.0),
            (Role::Follower, _) => Scene::Mirror {
                path: self.dir.join(format!("{}.frame", self.block)),
                frame: self.screen.clone(),
                modified: None,
            },
            (Role::Leader, variant) => {
                let area = Rect::new(
                    0,
                    0,
                    key.peers
                        .iter()
                        .map(|peer| peer.rect.right())
                        .max()
                        .unwrap_or(0),
                    key.peers
                        .iter()
                        .map(|peer| peer.rect.bottom())
                        .max()
                        .unwrap_or(0),
                );
                let mut tab = Buffer::empty(area);
                key.peers.iter().for_each(|peer| {
                    let offset = (-i32::from(peer.rect.x), -i32::from(peer.rect.y));
                    if peer.block == self.block {
                        blit(&mut tab, &self.screen, offset);
                    } else if let Some(screen) = self.read_screen(&peer.block) {
                        blit(&mut tab, &screen, offset);
                    }
                });
                let saver = match (variant, key.peers.as_slice()) {
                    (3, [leader, second, ..]) => {
                        Saver::duet(area.width, area.height, seed, leader.rect, second.rect)
                    }
                    (_, [leader, ..]) => {
                        Saver::new(area.width, area.height, seed).moon_in(leader.rect)
                    }
                    _ => Saver::new(area.width, area.height, seed),
                };
                Scene::Tab {
                    saver: lullaby(saver),
                    tab,
                    peers: key.peers.clone(),
                }
            }
        }
    }

    fn read_screen(&mut self, block: &str) -> Option<Buffer> {
        let path = self.dir.join(format!("{block}.screen"));
        let modified = fs::metadata(&path).and_then(|meta| meta.modified()).ok()?;
        match self.screens.get(block) {
            Some((cached, screen)) if *cached == modified => Some(screen.clone()),
            _ => {
                let screen = to_buffer(&fs::read_to_string(&path).ok()?)?;
                self.screens
                    .insert(block.to_string(), (modified, screen.clone()));
                Some(screen)
            }
        }
    }
}

impl Scene {
    fn draw(&mut self, screen: &Buffer, dir: &Path, out: &mut Buffer) {
        match self {
            Scene::Local(saver) => {
                if saver.fits(screen) && saver.fits(out) {
                    out.clone_from(screen);
                    saver.step(screen);
                    saver.draw(out);
                }
            }
            Scene::Dim(factor) => {
                *factor = (*factor - (1.0 - NIGHT) / DUSK_FRAMES).max(NIGHT);
                blit(out, screen, (0, 0));
                saver::dim(out, *factor);
            }
            Scene::Tab { saver, tab, peers } => {
                let mut world = tab.clone();
                saver.step(tab);
                saver.draw(&mut world);
                peers.iter().enumerate().for_each(|(index, peer)| {
                    let offset = (i32::from(peer.rect.x), i32::from(peer.rect.y));
                    if index == 0 {
                        blit(out, &world, offset);
                    } else {
                        let mut slice =
                            Buffer::empty(Rect::new(0, 0, peer.rect.width, peer.rect.height));
                        blit(&mut slice, &world, offset);
                        write_atomic(dir, &format!("{}.frame", peer.block), &to_text(&slice));
                    }
                });
            }
            Scene::Mirror {
                path,
                frame,
                modified,
            } => {
                let latest = fs::metadata(&path).and_then(|meta| meta.modified()).ok();
                if latest.is_some()
                    && latest != *modified
                    && let Some(buffer) = fs::read_to_string(&path)
                        .ok()
                        .and_then(|text| to_buffer(&text))
                {
                    *frame = buffer;
                    *modified = latest;
                }
                blit(out, frame, (0, 0));
            }
        }
    }
}

fn is_interrupt(key: KeyEvent) -> bool {
    key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL)
}

fn read_control(dir: &Path) -> Control {
    let text = fs::read_to_string(dir.join("control")).unwrap_or_default();
    if text.trim() == "quit" {
        return Control::Quit;
    }
    let fields = text
        .split_whitespace()
        .map(|field| field.parse::<u64>().ok())
        .collect::<Vec<_>>();
    match fields.as_slice() {
        [Some(variant), Some(generation), Some(lullaby)] => Control::Play(Play {
            variant: u8::try_from(*variant).unwrap_or(1),
            generation: *generation,
            lullaby: *lullaby == 1,
        }),
        _ => Control::Play(START),
    }
}

fn read_play(dir: &Path) -> Play {
    match read_control(dir) {
        Control::Play(play) => play,
        Control::Quit => START,
    }
}

fn to_control_text(play: Play) -> String {
    format!(
        "{} {} {}",
        play.variant,
        play.generation,
        u8::from(play.lullaby)
    )
}

fn write_atomic(dir: &Path, name: &str, contents: &str) {
    let temporary = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    if fs::write(&temporary, contents).is_ok() {
        let _ = fs::rename(&temporary, dir.join(name));
    }
}

fn to_tab_rect(norm: layout::Rect, width: u16, height: u16) -> Option<Rect> {
    (norm.w > 0.0 && norm.h > 0.0).then(|| {
        let tab_width = f64::from(width) / norm.w;
        let tab_height = f64::from(height) / norm.h;
        Rect::new(
            (norm.x * tab_width).round() as u16,
            (norm.y * tab_height).round() as u16,
            width,
            height,
        )
    })
}

fn to_peer(block: &str, text: &str, now: u64) -> Option<Peer> {
    let fields = text
        .split_whitespace()
        .map(|field| field.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    let [x, y, width, height, ms] = fields.as_slice() else {
        return None;
    };
    let cell = |value: &u64| u16::try_from(*value).ok();
    (now.saturating_sub(*ms) < FRESH_MS).then_some(())?;
    Some(Peer {
        block: block.to_string(),
        rect: Rect::new(cell(x)?, cell(y)?, cell(width)?, cell(height)?),
    })
}

fn get_word_color(piece: &str) -> Color {
    let word =
        piece.trim_end_matches(|character: char| !character.is_alphanumeric() && character != '_');
    match word.chars().next() {
        None => Color::Rgb(120, 124, 134),
        Some(_) if KEYWORDS.contains(&word) => Color::Rgb(178, 148, 187),
        Some(first) if first.is_uppercase() => Color::Rgb(240, 198, 116),
        Some(first) if first.is_ascii_digit() => Color::Rgb(204, 102, 102),
        Some(_) if word.contains('_') => Color::Rgb(138, 190, 183),
        Some(_) => Color::Rgb(197, 200, 198),
    }
}

fn build_screen(title: &str, width: u16, height: u16) -> Buffer {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    let header = format!("{title} · 1 leader · 2 linked · 3 split · l lullaby · q quit");
    buffer.set_stringn(
        0,
        0,
        &header,
        usize::from(width),
        Style::default().fg(Color::Rgb(138, 190, 183)),
    );
    let lines = SOURCE.lines().collect::<Vec<_>>();
    let offset = title.bytes().map(usize::from).sum::<usize>() * 7;
    lines
        .iter()
        .cycle()
        .skip(offset % lines.len().max(1))
        .zip(1..height)
        .for_each(|(line, y)| {
            let text = line.replace('\t', "    ");
            text.split_inclusive(|character: char| {
                !character.is_alphanumeric() && character != '_'
            })
            .fold(0, |x, piece| {
                buffer
                    .set_stringn(
                        x,
                        y,
                        piece,
                        usize::from(width.saturating_sub(x)),
                        Style::default().fg(get_word_color(piece)),
                    )
                    .0
            });
        });
    buffer
}

fn blit(target: &mut Buffer, source: &Buffer, offset: (i32, i32)) {
    let area = target.area;
    area.positions().for_each(|position| {
        let from = (
            u16::try_from(i32::from(position.x) + offset.0),
            u16::try_from(i32::from(position.y) + offset.1),
        );
        if let (Ok(x), Ok(y)) = from
            && let Some(cell) = source.cell((x, y))
        {
            target[position] = cell.clone();
        }
    });
}

fn to_text(buffer: &Buffer) -> String {
    std::iter::once(format!("{} {}\n", buffer.area.width, buffer.area.height))
        .chain(
            buffer
                .content
                .iter()
                .map(|cell| format!("{}\t{}\t{}\n", cell.fg, cell.bg, cell.symbol())),
        )
        .collect()
}

fn to_cell(line: &str) -> Option<Cell> {
    let mut fields = line.splitn(3, '\t');
    let fg = fields.next()?.parse::<Color>().ok()?;
    let bg = fields.next()?.parse::<Color>().ok()?;
    let mut cell = Cell::default();
    cell.set_symbol(fields.next()?).set_fg(fg).set_bg(bg);
    Some(cell)
}

fn to_buffer(text: &str) -> Option<Buffer> {
    let mut lines = text.lines();
    let (width, height) = lines.next()?.split_once(' ')?;
    let area = Rect::new(0, 0, width.parse().ok()?, height.parse().ok()?);
    let content = lines.map(to_cell).collect::<Option<Vec<_>>>()?;
    (content.len() == usize::from(area.width) * usize::from(area.height))
        .then_some(Buffer { area, content })
}
