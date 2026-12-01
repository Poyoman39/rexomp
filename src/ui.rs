use crate::Result;
use crate::button::{Button, Kind};
use crate::screensaver::Idle;
use ratatui::crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event,
    KeyCode, KeyEvent, MouseEvent,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Constraint, Flex, Layout, Position, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, ListState, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use std::io;
use std::iter;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const SPINNER: Duration = Duration::from_millis(100);
pub const MESSAGES: Duration = Duration::from_millis(250);
pub const MODAL_HEIGHT: u16 = 6;

pub fn spawn<M: Send + 'static>(sender: &Sender<M>, job: impl FnOnce() -> M + Send + 'static) {
    let sender = sender.clone();
    thread::spawn(move || {
        let _ = sender.send(job());
    });
}

pub trait Screen {
    fn is_quit(&self) -> bool;
    fn start_refresh(&mut self);
    fn get_refresh_interval(&self) -> Duration;
    fn receive_messages(&mut self);
    fn prepare_frame(&mut self) {}
    fn draw_frame(&mut self, frame: &mut Frame);
    fn update_pointer(&mut self);
    fn is_pending(&self) -> bool;
    fn handle_key(&mut self, key: KeyEvent);
    fn handle_mouse(&mut self, mouse: MouseEvent);
    fn set_focused(&mut self, focused: bool);
}

fn run_event_loop(
    terminal: &mut DefaultTerminal,
    screen: &mut impl Screen,
    idle: &mut Idle,
) -> Result<()> {
    while !screen.is_quit() {
        screen.start_refresh();
        let deadline = Instant::now() + screen.get_refresh_interval();
        while !screen.is_quit() && Instant::now() < deadline {
            screen.receive_messages();
            if idle.running() {
                if idle.frame_due() {
                    terminal.draw(|frame| idle.animate(frame.buffer_mut()))?;
                }
            } else if idle.due() {
                let buffer = terminal
                    .draw(|frame| screen.draw_frame(frame))?
                    .buffer
                    .clone();
                idle.start(buffer);
            } else {
                screen.prepare_frame();
                terminal.draw(|frame| screen.draw_frame(frame))?;
                screen.update_pointer();
            }
            let wait = idle.wait(deadline).min(if screen.is_pending() {
                SPINNER
            } else {
                MESSAGES
            });
            if event::poll(wait)? {
                match event::read()? {
                    Event::Key(_) | Event::Mouse(_) if idle.input() => {}
                    Event::Key(key) => screen.handle_key(key),
                    Event::Mouse(mouse) => screen.handle_mouse(mouse),
                    Event::Resize(..) => idle.stop(),
                    Event::FocusGained => screen.set_focused(true),
                    Event::FocusLost => screen.set_focused(false),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

pub fn run_screen(screen: &mut impl Screen, idle_minutes: u64) -> Result<()> {
    let mut idle = Idle::new(idle_minutes);
    ratatui::run(|terminal| {
        execute!(io::stdout(), EnableMouseCapture, EnableFocusChange)?;
        let result = run_event_loop(terminal, screen, &mut idle);
        execute!(io::stdout(), DisableMouseCapture, DisableFocusChange)?;
        result
    })
}

pub fn clip_end(line: &Line<'static>, width: usize) -> Line<'static> {
    if line.width() <= width {
        return line.clone();
    }
    let room = width.saturating_sub(1);
    let spans: Vec<Span<'static>> = line
        .spans
        .iter()
        .scan(0, |used: &mut usize, span| {
            let kept: String = span.content.chars().take(room - *used).collect();
            *used += kept.chars().count();
            Some(Span::styled(kept, span.style))
        })
        .filter(|span| !span.content.is_empty())
        .chain(iter::once(Span::raw("…")))
        .collect();
    Line::from(spans).style(line.style)
}

pub fn clip_path(line: &Line<'static>, path: &str, width: usize) -> Line<'static> {
    let text = line.to_string();
    let Some(prefix) = text.strip_suffix(path).filter(|_| line.width() > width) else {
        return clip_end(line, width);
    };
    let room = width.saturating_sub(prefix.chars().count() + 1);
    let tail: String = path
        .chars()
        .skip(path.chars().count().saturating_sub(room))
        .collect();
    let tail = tail.find('/').map_or(tail.as_str(), |slash| &tail[slash..]);
    Line::from(format!("{prefix}…{tail}")).style(line.style)
}

const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

pub fn spinner() -> char {
    let tenths = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() / 100);
    FRAMES[usize::try_from(tenths % 10).unwrap_or(0)]
}

pub fn status(frame: &mut Frame, area: Rect, status: Option<&(String, bool)>) {
    if let Some((message, error)) = status {
        frame.render_widget(
            Paragraph::new(message.clone())
                .wrap(Wrap { trim: true })
                .style(if *error { Color::Red } else { Color::Green }),
            area,
        );
    }
}

pub fn step(state: &mut ListState, items: &[usize], delta: isize) {
    let current = state
        .selected()
        .and_then(|selected| items.iter().position(|&item| item == selected))
        .unwrap_or(0);
    let next = current
        .saturating_add_signed(delta)
        .min(items.len().saturating_sub(1));
    state.select(items.get(next).copied());
}

pub fn nearest(items: &[usize], previous: Option<usize>) -> Option<usize> {
    items
        .iter()
        .rev()
        .find(|&&item| previous.is_some_and(|previous| item <= previous))
        .or(items.first())
        .copied()
}

pub fn clicked_row(state: &ListState, area: Rect, y: u16) -> Option<usize> {
    (y >= area.y && y < area.bottom()).then(|| state.offset() + usize::from(y - area.y))
}

pub fn modal(frame: &mut Frame, height: u16) -> (Rect, Block<'static>) {
    let [row] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(frame.area());
    let [area] = Layout::horizontal([Constraint::Percentage(80)])
        .flex(Flex::Center)
        .areas(row);
    frame.render_widget(Clear, area);
    (
        area,
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Color::Yellow),
    )
}

pub fn confirm(frame: &mut Frame, question: &str, hover: Option<Position>) -> (Rect, Rect) {
    let (area, block) = modal(frame, MODAL_HEIGHT);
    let inner = block.inner(area);
    frame.render_widget(
        Paragraph::new(format!("{question} [y/N]"))
            .wrap(Wrap { trim: true })
            .block(block.title(" Confirm ")),
        area,
    );
    let y = inner.bottom().saturating_sub(1);
    let yes_area = Rect::new(inner.x, y, 7, 1);
    let no_area = Rect::new(inner.x + 10, y, 6, 1);
    let hovered = |area: Rect| hover.is_some_and(|at| area.contains(at));
    let yes = Line::from("[ Yes ]").green();
    let no = Line::from("[ No ]").red().bold();
    let yes = if hovered(yes_area) {
        yes.reversed().bold()
    } else {
        yes
    };
    let no = if hovered(no_area) { no.reversed() } else { no };
    frame.render_widget(yes, yes_area);
    frame.render_widget(no, no_area);
    (yes_area, no_area)
}

pub fn answer(code: KeyCode) -> Option<bool> {
    match code {
        KeyCode::Char('y' | 'Y') => Some(true),
        KeyCode::Char('n' | 'N') | KeyCode::Esc | KeyCode::Enter => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Zone {
    List,
    Buttons(usize),
}

pub enum Nav {
    Moved,
    Step(isize),
    Open,
    Press(usize),
    Shortcut,
}

#[derive(Default)]
pub struct Focus {
    pub zone: usize,
    button: usize,
}

impl Focus {
    pub fn at(zone: usize) -> Focus {
        Focus { zone, button: 0 }
    }

    pub fn key(&mut self, ring: &[Zone], code: KeyCode) -> Nav {
        let count = ring.len().max(1);
        self.zone = self.zone.min(count - 1);
        let zone = ring.get(self.zone).copied().unwrap_or(Zone::List);
        match (code, zone) {
            (KeyCode::Tab, _) => self.go((self.zone + 1) % count),
            (KeyCode::BackTab, _) => self.go((self.zone + count - 1) % count),
            (KeyCode::Up | KeyCode::Char('k'), Zone::List) => Nav::Step(-1),
            (KeyCode::Down | KeyCode::Char('j'), Zone::List) => Nav::Step(1),
            (KeyCode::Left | KeyCode::Char('h'), Zone::Buttons(_)) => {
                self.button = self.button.saturating_sub(1);
                Nav::Moved
            }
            (KeyCode::Right | KeyCode::Char('l'), Zone::Buttons(buttons)) => {
                self.button = (self.button + 1).min(buttons.saturating_sub(1));
                Nav::Moved
            }
            (KeyCode::Enter | KeyCode::Char(' '), Zone::Buttons(buttons)) if buttons > 0 => {
                Nav::Press(self.button.min(buttons - 1))
            }
            (KeyCode::Enter | KeyCode::Char(' '), Zone::List) => Nav::Open,
            _ => Nav::Shortcut,
        }
    }

    fn go(&mut self, zone: usize) -> Nav {
        self.zone = zone;
        self.button = 0;
        Nav::Moved
    }

    pub fn set(&mut self, zone: usize) {
        if self.zone != zone {
            self.go(zone);
        }
    }

    pub fn button(&self, zone: usize, buttons: usize) -> Option<usize> {
        (self.zone == zone && buttons > 0).then(|| self.button.min(buttons - 1))
    }
}

pub fn zone_keys(zone: Zone) -> &'static str {
    match zone {
        Zone::List => "↑↓ move · ⏎ open · Tab next",
        Zone::Buttons(_) => "←→ choose · ⏎ press · Tab next",
    }
}

fn detach(command: &mut Command) -> Result<()> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    thread::spawn(move || child.wait());
    Ok(())
}

pub fn editor_button(editor: &str) -> Button {
    let program = editor
        .split_whitespace()
        .next()
        .and_then(|program| program.rsplit('/').next())
        .filter(|program| !program.is_empty());
    match program {
        Some("code") => Button::new(KeyCode::Char('e'), "Open in VS Code", Kind::VsCode),
        Some(program) => Button::new(
            KeyCode::Char('e'),
            &format!(
                "Open in {}",
                program
                    .chars()
                    .take(1)
                    .flat_map(char::to_uppercase)
                    .chain(program.chars().skip(1))
                    .collect::<String>()
            ),
            Kind::Editor,
        ),
        None => Button::new(KeyCode::Char('e'), "Open in editor", Kind::Editor),
    }
}

pub fn open(target: &str) -> Result<()> {
    detach(Command::new("open").arg(target))
}

pub fn edit(editor: &str, path: &str) -> Result<()> {
    detach(
        Command::new("sh")
            .arg("-c")
            .arg(format!("{editor} \"$1\""))
            .arg("sh")
            .arg(path),
    )
}
