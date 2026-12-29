//! The app shell (§17.1): one loop over input, source results, definition reloads and a timer.
//! Every fetch runs on a background thread with a timeout; the loop only renders and routes
//! keys, so a key reaches the screen within a frame.

use std::collections::HashMap;
use std::io::{self, Write};
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use notify::{RecursiveMode, Watcher};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyModifiers, MouseButton,
    MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::layout::Rect;

use crate::button::Look;
use crate::button::images::Images;
use crate::dashboard::{Dashboard, Request, StackPane, TOAST_MS};
use crate::data::SourceData;
use crate::def::{CommandSource, Definition, Definitions};

mod render_text;
mod sources;

pub use render_text::{Fetched, fetch, render_fetched, render_text, text_sources};
pub use sources::CommandRunner;
use sources::{Reload, SourceCache};

/// At most this many fetches at once (§18.4).
const CONCURRENT: usize = 4;
/// Command sources are cut at this, whatever they ask (§18.3).
const HARD_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_EVERY: Duration = Duration::from_secs(60);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// What the shell needs from rexomp: built-in sources and the effects of actions.
pub trait Host: Send + Sync + 'static {
    /// A built-in source (`<id>`) or a plugin's (`plugin:<plugin>/<source>`), fetched on a
    /// background thread.
    fn builtin(&self, id: &str) -> Result<SourceData, String>;
    /// How often a built-in source refreshes.
    fn every(&self, id: &str) -> Duration;
    /// Carries out an action; `Ok(Some(text))` is shown as a toast.
    fn request(&self, request: &Request) -> Result<Option<String>, String>;
    /// Variables every command source gets (`REXOMP_PROJECT`, `REXOMP_ROOT_PATH`, …).
    fn source_env(&self) -> Vec<(String, String)>;
    /// The directory a command source runs in: `root`, `worktree` or `config`.
    fn cwd(&self, kind: &str) -> PathBuf;
    /// The button design from the config, read again on every config change; a warning for a
    /// value it could not use.
    fn look(&self) -> (Look, Option<String>);
    /// The enabled plugins, read again on every config change: other plugins' panels go.
    fn plugins(&self) -> Vec<String>;
    /// Called once: `refetch` gets each plugin source to fetch again now (`data/invalidate`).
    fn watch(&self, refetch: Box<dyn Fn(String) + Send + Sync>);
    fn get_newer_install(&self) -> Option<String>;
    /// The PNG of each card icon, by name; asked once, on a background thread, for a view that
    /// has cards on a terminal that shows images.
    fn tiles(&self) -> HashMap<String, Vec<u8>> {
        HashMap::new()
    }
    /// Asked on each clock tick: whether the view ends by itself now.
    fn is_over(&self) -> bool {
        false
    }
}

pub struct ShellConfig {
    pub view: String,
    pub panels: Vec<String>,
    pub project: String,
    /// The definition layers after the embedded default, in merge order.
    pub files: Vec<PathBuf>,
    /// Loaded instead of `files` while their directory exists (`dashboard run --staging`).
    pub staged: Option<Staged>,
    /// Watched for hot reload.
    pub watch: Vec<PathBuf>,
    pub cache: PathBuf,
    /// The screensaver starts after this many idle minutes; 0 never.
    pub idle_minutes: u64,
    pub tab: Option<crate::screensaver::tab::TabLink>,
}

#[derive(Clone)]
pub struct Staged {
    pub dir: PathBuf,
    pub files: Vec<PathBuf>,
}

/// The layers to load now: the staged ones while their directory exists, else `files`.
fn layers<'a>(files: &'a [PathBuf], staged: Option<&'a Staged>) -> &'a [PathBuf] {
    match staged {
        Some(staged) if staged.dir.is_dir() => &staged.files,
        _ => files,
    }
}

enum Msg {
    Input(Event),
    Data(String, Result<SourceData, String>),
    Look(Look, Option<String>),
    Reload,
    Definition(Result<Definition, (String, Option<String>)>),
    Refetch(String),
    Toast(String),
    Tiles(HashMap<String, Vec<u8>>),
}

struct Schedule {
    every: Duration,
    command: Option<CommandSource>,
    last: Option<Instant>,
    running: bool,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

fn cache_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{}.json", id.replace([':', '/'], "_")))
}

/// Loads the last good definition at start: an invalid file falls back to the default.
pub fn load(files: &[PathBuf], plugins: &[String]) -> (Definition, Result<Option<String>, String>) {
    match Definitions::layers(files).and_then(|layers| Definitions::load(&layers)) {
        Ok(mut def) => {
            def.retain_plugins(plugins);
            let warning = def.warnings.first().cloned();
            (def, Ok(warning))
        }
        Err(errors) => {
            let fallback = Definitions::layers(&[])
                .and_then(|layers| Definitions::load(&layers))
                .unwrap_or_else(|_| Definition {
                    views: Default::default(),
                    panels: Default::default(),
                    sources: Default::default(),
                    styles: Default::default(),
                    warnings: Vec::new(),
                });
            let mut fallback = fallback;
            fallback.retain_plugins(plugins);
            (
                fallback,
                Err(errors.first().map(ToString::to_string).unwrap_or_default()),
            )
        }
    }
}

fn read_caches(dash: &mut Dashboard, cache: &Path) {
    dash.sources(u16::MAX, u16::MAX)
        .into_iter()
        .filter_map(|id| {
            let text = std::fs::read_to_string(cache_file(cache, &id)).ok()?;
            let data = serde_json::from_str::<SourceData>(&text).ok()?;
            Some((id, data))
        })
        .for_each(|(id, data)| {
            dash.set_data(
                &id,
                SourceData {
                    refreshing: true,
                    ..data
                },
            )
        });
}

pub fn measure_panes(
    def: &Definition,
    view: &str,
    project: &str,
    cache: &Path,
    look: Look,
    size: (u16, u16),
) -> Vec<StackPane> {
    let now = now_ms();
    Dashboard::new(def.clone(), view, project)
        .get_panes(size.0, size.1)
        .into_iter()
        .filter_map(|panels| {
            let mut dash = Dashboard::new(def.clone(), view, project);
            dash.look = look;
            dash.isolate(&panels);
            read_caches(&mut dash, cache);
            dash.measure_pane(size.0, now)
        })
        .collect()
}

pub fn run(config: ShellConfig, host: Arc<dyn Host>) -> io::Result<()> {
    let (def, loaded) = load(
        layers(&config.files, config.staged.as_ref()),
        &host.plugins(),
    );
    let mut dash = Dashboard::new(def, &config.view, &config.project);
    if !config.panels.is_empty() {
        dash.isolate(&config.panels);
    }
    (dash.badge, dash.newer_install) = match loaded {
        Ok(warning) => (warning, None),
        Err(error) => (Some(error), host.get_newer_install()),
    };
    (dash.look, dash.warning) = host.look();
    // The first frame comes from the caches.
    read_caches(&mut dash, &config.cache);
    dash.images = dash.look.images.then(Images::detect).flatten();

    let (tx, rx) = mpsc::channel();
    if dash.wants_tiles() {
        let (host, tx) = (Arc::clone(&host), tx.clone());
        thread::spawn(move || {
            let _ = tx.send(Msg::Tiles(host.tiles()));
        });
    }
    let refetch = Mutex::new(tx.clone());
    host.watch(Box::new(move |id| {
        if let Ok(tx) = refetch.lock() {
            let _ = tx.send(Msg::Refetch(id));
        }
    }));
    let input = tx.clone();
    // Blocks until the next event: no wakeups while idle. At exit it is left blocked; the
    // process ends with it.
    thread::spawn(move || {
        iter::from_fn(|| event::read().ok())
            .map_while(|event| input.send(Msg::Input(event)).ok())
            .for_each(drop);
    });
    let reload = tx.clone();
    let mut watcher = notify::recommended_watcher(move |_: notify::Result<notify::Event>| {
        let _ = reload.send(Msg::Reload);
    })
    .ok();
    if let Some(watcher) = watcher.as_mut() {
        for dir in &config.watch {
            let _ = std::fs::create_dir_all(dir);
            let _ = watcher.watch(dir, RecursiveMode::Recursive);
        }
    }
    let _ = std::fs::create_dir_all(&config.cache);
    let cache = Arc::new(SourceCache::new(config.cache.clone()));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
    terminal.hide_cursor()?;
    let mut app = Loop {
        dash,
        host,
        config,
        tx,
        schedules: HashMap::new(),
        plan: Vec::new(),
        size: (0, 0),
        reload: Reload::default(),
        cache,
    };
    let result = app.run(&mut terminal, &rx);
    if let Some(images) = app.dash.images.as_mut() {
        images.clear();
        let _ = images.flush();
    }
    let _ = show_pointer(false);
    let _ = execute!(
        terminal.backend_mut(),
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    let _ = terminal.show_cursor();
    let _ = disable_raw_mode();
    drop(watcher);
    result
}

struct Loop {
    dash: Dashboard,
    host: Arc<dyn Host>,
    config: ShellConfig,
    tx: Sender<Msg>,
    schedules: HashMap<String, Schedule>,
    /// The sources the view shows at [`Loop::size`], in order.
    plan: Vec<String>,
    size: (u16, u16),
    reload: Reload,
    cache: Arc<SourceCache>,
}

impl Loop {
    fn run(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
        rx: &Receiver<Msg>,
    ) -> io::Result<()> {
        let mut idle =
            crate::screensaver::Idle::new(self.config.idle_minutes, self.config.tab.take());
        let mut dirty = true;
        let mut next_tick = Instant::now();
        let size = terminal.size()?;
        self.size = (size.width, size.height);
        self.plan();
        loop {
            dirty |= self.schedule();
            if self.reload.start(Instant::now()) {
                self.load();
            }
            dirty |= idle.sync();
            if idle.running() {
                if idle.frame_due() {
                    terminal.draw(|frame| idle.animate(frame.buffer_mut()))?;
                }
            } else if idle.due() {
                let area = self.draw(terminal)?;
                idle.start(self.get_text_screen(area));
                dirty = false;
            }
            let saver = idle.running();
            let pending = (dirty && !saver).then(|| rx.try_recv().ok()).flatten();
            let motion_pending = matches!(
                &pending,
                Some(Msg::Input(Event::Mouse(mouse)))
                    if matches!(mouse.kind, MouseEventKind::Moved | MouseEventKind::Drag(MouseButton::Left))
            );
            if dirty && !saver && !motion_pending {
                self.draw(terminal)?;
                dirty = false;
                if let Some(over) = self.dash.track_pointer() {
                    let _ = show_pointer(over);
                }
            }
            let deadline = self
                .reload
                .deadline()
                .map_or(next_tick, |d| d.min(next_tick));
            let wait = idle.wait(deadline);
            let msg = match pending.map_or_else(|| rx.recv_timeout(wait), Ok) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    if Instant::now() >= next_tick {
                        next_tick = Instant::now() + Duration::from_secs(1);
                        dirty |= self.tick();
                        if self.host.is_over() {
                            return Ok(());
                        }
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            match msg {
                Msg::Input(event) => {
                    if matches!(event, Event::Resize(..)) {
                        idle.stop();
                    } else if idle.input() {
                        dirty = true;
                        continue;
                    }
                    if self.input(event) {
                        return Ok(());
                    }
                    dirty = true;
                }
                Msg::Data(id, result) => {
                    self.data(&id, result);
                    dirty = true;
                }
                Msg::Toast(text) => {
                    self.dash.toast = Some((text, now_ms() + TOAST_MS));
                    dirty = true;
                }
                Msg::Tiles(tiles) => {
                    self.dash.set_tiles(tiles);
                    dirty = true;
                }
                Msg::Look(look, warning) => dirty |= self.apply_look(look, warning),
                Msg::Reload => self.reload.event(Instant::now()),
                Msg::Definition(result) => {
                    self.apply_definition(result);
                    dirty = true;
                }
                // A source the view does not show is fetched when it shows again.
                Msg::Refetch(id) => {
                    if self.plan.contains(&id) {
                        self.request(Request::Refresh(vec![id]));
                        dirty = true;
                    }
                }
            }
        }
    }

    fn apply_look(&mut self, look: Look, warning: Option<String>) -> bool {
        let dirty =
            self.dash.look != look || self.dash.warning != warning || self.dash.images.is_some();
        (self.dash.look, self.dash.warning) = (look, warning);
        if let Some(images) = self.dash.images.as_mut() {
            images.clear();
        }
        dirty
    }

    fn apply_definition(&mut self, result: Result<Definition, (String, Option<String>)>) {
        self.reload.done(Instant::now());
        match result {
            Ok(def) => {
                if def != *self.dash.definition() {
                    self.dash.set_definition(def);
                    self.plan();
                }
                self.dash.badge = self.dash.definition().warnings.first().cloned();
                self.dash.newer_install = None;
            }
            // Keep the last good definition, and say why the new one was not taken.
            Err((error, newer_install)) => {
                (self.dash.badge, self.dash.newer_install) = (Some(error), newer_install);
            }
        }
    }

    fn draw(&mut self, terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> io::Result<Rect> {
        let completed = terminal.try_draw(|frame| {
            self.dash.render(frame.area(), frame.buffer_mut(), now_ms());
            self.dash.images.as_mut().map_or(Ok(()), Images::flush)
        })?;
        Ok(completed.area)
    }

    fn get_text_screen(&mut self, area: Rect) -> ratatui::buffer::Buffer {
        let images = self.dash.images.take();
        let mut screen = ratatui::buffer::Buffer::empty(area);
        self.dash.render(area, &mut screen, now_ms());
        self.dash.images = images;
        screen
    }

    /// A frame is due each second only while something on screen moves with the clock.
    fn tick(&mut self) -> bool {
        let expired = self.dash.expire_toast(now_ms());
        expired || self.dash.ticks(self.size.0, self.size.1)
    }

    /// Loads the definition and the config again, off the UI thread.
    fn load(&self) {
        let tx = self.tx.clone();
        let host = Arc::clone(&self.host);
        let files = self.config.files.clone();
        let staged = self.config.staged.clone();
        thread::spawn(move || {
            let (look, warning) = host.look();
            let _ = tx.send(Msg::Look(look, warning));
            let plugins = host.plugins();
            let result = Definitions::layers(layers(&files, staged.as_ref()))
                .and_then(|layers| Definitions::load(&layers))
                .map(|mut def| {
                    def.retain_plugins(&plugins);
                    def
                })
                .map_err(|errors| {
                    (
                        errors.first().map(ToString::to_string).unwrap_or_default(),
                        host.get_newer_install(),
                    )
                });
            let _ = tx.send(Msg::Definition(result));
        });
    }

    /// The sources the view shows at this size. A schedule whose period or command changed is
    /// due again; the others keep their pace.
    fn plan(&mut self) {
        self.plan = self.dash.sources(self.size.0, self.size.1);
        for id in &self.plan {
            let command = id
                .strip_prefix("command:")
                .and_then(|name| self.dash.definition().sources.get(name).cloned());
            let every = match &command {
                Some(source) => source
                    .every
                    .as_deref()
                    .and_then(rexomp_domain::duration::parse)
                    .unwrap_or(DEFAULT_EVERY),
                None => self.host.every(id.strip_prefix("builtin:").unwrap_or(id)),
            };
            match self.schedules.get_mut(id) {
                Some(schedule) if schedule.every == every && schedule.command == command => {}
                Some(schedule) => {
                    schedule.every = every;
                    schedule.command = command;
                    schedule.last = None;
                }
                None => {
                    self.schedules.insert(
                        id.clone(),
                        Schedule {
                            every,
                            command,
                            last: None,
                            running: false,
                        },
                    );
                }
            }
        }
    }

    /// `true` to quit (Ctrl-C only: the band is permanent, closing it is a Rex action).
    fn input(&mut self, event: Event) -> bool {
        let request = match event {
            Event::Key(key) => {
                if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                    return true;
                }
                let name = match key.code {
                    KeyCode::Char(c) => c.to_string(),
                    KeyCode::Enter => "Enter".to_owned(),
                    KeyCode::Tab => "Tab".to_owned(),
                    KeyCode::BackTab => "BackTab".to_owned(),
                    KeyCode::Left => "Left".to_owned(),
                    KeyCode::Right => "Right".to_owned(),
                    KeyCode::Esc => "Esc".to_owned(),
                    KeyCode::Backspace => "Backspace".to_owned(),
                    KeyCode::Up => "Up".to_owned(),
                    KeyCode::Down => "Down".to_owned(),
                    _ => return false,
                };
                self.dash.key(&name)
            }
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    self.dash.press(mouse.column, mouse.row);
                    None
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    self.dash.release(mouse.column, mouse.row, now_ms())
                }
                MouseEventKind::ScrollUp => {
                    self.dash.scroll(mouse.column, mouse.row, -1);
                    None
                }
                MouseEventKind::ScrollDown => {
                    self.dash.scroll(mouse.column, mouse.row, 1);
                    None
                }
                MouseEventKind::Moved | MouseEventKind::Drag(MouseButton::Left) => {
                    self.dash.hover = Some((mouse.column, mouse.row));
                    None
                }
                _ => None,
            },
            Event::Resize(width, height) => {
                self.size = (width, height);
                if let Some(images) = self.dash.images.as_mut() {
                    images.resize();
                }
                self.plan();
                None
            }
            _ => None,
        };
        match request {
            Some(Request::Quit) => return true,
            Some(Request::ThenQuit(request)) => match self.host.request(&request) {
                Ok(_) => return true,
                Err(error) => {
                    let _ = self.tx.send(Msg::Toast(error));
                }
            },
            Some(request) => self.request(request),
            None => {}
        }
        false
    }

    fn request(&mut self, request: Request) {
        if let Request::Refresh(ids) = &request {
            let ids = if ids.is_empty() { &self.plan } else { ids };
            for id in ids {
                if let Some(schedule) = self.schedules.get_mut(id) {
                    schedule.last = None;
                }
                if let Some(data) = self.dash.data_mut(id) {
                    data.refreshing = true;
                }
            }
            return;
        }
        let host = Arc::clone(&self.host);
        let tx = self.tx.clone();
        // Effects may wait on Rex or a process: never on the UI thread.
        thread::spawn(move || {
            let toast = match host.request(&request) {
                Ok(Some(text)) => text,
                Ok(None) => return,
                Err(error) => error,
            };
            let _ = tx.send(Msg::Toast(toast));
        });
    }

    fn data(&mut self, id: &str, result: Result<SourceData, String>) {
        if let Some(schedule) = self.schedules.get_mut(id) {
            schedule.running = false;
        }
        match result {
            Ok(data) => self.dash.set_data(id, data),
            // The last data stays, marked stale with the reason.
            Err(error) => {
                let mut data = self.dash.data(id).cloned().unwrap_or_default();
                data.stale = true;
                data.refreshing = false;
                data.error = Some(error);
                self.dash.set_data(id, data);
            }
        }
    }

    /// Starts every visible source that is due, at most [`CONCURRENT`] at once; `true` when
    /// some data turned stale.
    fn schedule(&mut self) -> bool {
        let mut running = self.schedules.values().filter(|s| s.running).count();
        let mut turned = false;
        for id in &self.plan {
            let Some(schedule) = self.schedules.get_mut(id) else {
                continue;
            };
            // Data older than twice its period is stale even before a fetch fails.
            if let Some(data) = self.dash.data_mut(id)
                && !data.stale
                && data.fetched_at.is_some_and(|at| {
                    now_ms().saturating_sub(at) > 2 * schedule.every.as_millis() as u64
                })
            {
                data.stale = true;
                turned = true;
            }
            let due = schedule
                .last
                .is_none_or(|last| last.elapsed() >= schedule.every);
            if schedule.running || !due || running >= CONCURRENT {
                continue;
            }
            schedule.running = true;
            schedule.last = Some(Instant::now());
            running += 1;
            let id = id.clone();
            let command = schedule.command.clone();
            let tx = self.tx.clone();
            let host = Arc::clone(&self.host);
            let cache = Arc::clone(&self.cache);
            thread::spawn(move || {
                let result = match (&command, id.strip_prefix("builtin:")) {
                    (Some(source), _) => CommandRunner::run(source, host.as_ref()),
                    (None, Some(builtin)) => host.builtin(builtin),
                    (None, None) if id.starts_with("plugin:") => host.builtin(&id),
                    (None, None) => Err(format!("unknown source {id}")),
                };
                let result = result.map(|mut data| {
                    data.fetched_at = Some(now_ms());
                    data.stale = false;
                    data.refreshing = false;
                    cache.save(&id, &data, Instant::now());
                    data
                });
                let _ = tx.send(Msg::Data(id, result));
            });
        }
        turned
    }
}

pub(crate) fn show_pointer(over: bool) -> io::Result<()> {
    let shape = if over { "pointer" } else { "default" };
    let mut out = io::stdout();
    write!(out, "\x1b]22;{shape}\x07")?;
    out.flush()
}

pub(crate) fn drain_events() {
    iter::from_fn(|| {
        event::poll(Duration::ZERO)
            .ok()
            .filter(|ready| *ready)
            .map(|_| event::read())
    })
    .take_while(Result::is_ok)
    .for_each(drop);
}

/// Writes `text` to the terminal's clipboard (OSC 52).
pub fn copy(text: &str) -> io::Result<()> {
    let encoded = STANDARD.encode(text);
    let mut out = io::stdout();
    write!(out, "\u{1b}]52;c;{encoded}\u{7}")?;
    out.flush()
}

#[cfg(test)]
mod tests;
