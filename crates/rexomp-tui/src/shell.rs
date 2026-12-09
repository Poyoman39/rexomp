//! The app shell (§17.1): one loop over input, source results, definition reloads and a timer.
//! Every fetch runs on a background thread with a timeout; the loop only renders and routes
//! keys, so a key reaches the screen within a frame.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Write};
use std::iter;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    #[cfg(feature = "screensaver")]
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
    Definition(Result<Definition, String>),
    Refetch(String),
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
        .map_or(0, |d| d.as_millis() as u64)
}

fn cache_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{}.json", id.replace([':', '/'], "_")))
}

/// Loads the last good definition at start: an invalid file falls back to the default.
pub fn load(files: &[PathBuf], plugins: &[String]) -> (Definition, Option<String>) {
    match Definitions::load(&Definitions::layers(files)) {
        Ok(mut def) => {
            def.retain_plugins(plugins);
            (def, None)
        }
        Err(errors) => {
            let fallback =
                Definitions::load(&Definitions::layers(&[])).unwrap_or_else(|_| Definition {
                    views: Default::default(),
                    panels: Default::default(),
                    sources: Default::default(),
                    styles: Default::default(),
                });
            let mut fallback = fallback;
            fallback.retain_plugins(plugins);
            (fallback, errors.first().map(ToString::to_string))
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
    let (def, badge) = load(
        layers(&config.files, config.staged.as_ref()),
        &host.plugins(),
    );
    let mut dash = Dashboard::new(def, &config.view, &config.project);
    if !config.panels.is_empty() {
        dash.isolate(&config.panels);
    }
    dash.badge = badge;
    (dash.look, dash.warning) = host.look();
    // The first frame comes from the caches.
    read_caches(&mut dash, &config.cache);
    dash.images = dash.look.images.then(Images::detect).flatten();

    let (tx, rx) = mpsc::channel();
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
        #[cfg(feature = "screensaver")]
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
            #[cfg(feature = "screensaver")]
            {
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
            }
            #[cfg(feature = "screensaver")]
            let saver = idle.running();
            #[cfg(not(feature = "screensaver"))]
            let saver = false;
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
            #[cfg(feature = "screensaver")]
            let wait = idle.wait(deadline);
            #[cfg(not(feature = "screensaver"))]
            let wait = deadline.saturating_duration_since(Instant::now());
            let msg = match pending.map_or_else(|| rx.recv_timeout(wait), Ok) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    if Instant::now() >= next_tick {
                        next_tick = Instant::now() + Duration::from_secs(1);
                        dirty |= self.tick();
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            match msg {
                Msg::Input(event) => {
                    #[cfg(feature = "screensaver")]
                    {
                        if matches!(event, Event::Resize(..)) {
                            idle.stop();
                        } else if idle.input() {
                            dirty = true;
                            continue;
                        }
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
                Msg::Look(look, warning) => {
                    dirty |= self.dash.look != look
                        || self.dash.warning != warning
                        || self.dash.images.is_some();
                    (self.dash.look, self.dash.warning) = (look, warning);
                    if let Some(images) = self.dash.images.as_mut() {
                        images.clear();
                    }
                }
                Msg::Reload => self.reload.event(Instant::now()),
                Msg::Definition(result) => {
                    self.reload.done(Instant::now());
                    match result {
                        Ok(def) => {
                            if def != *self.dash.definition() {
                                self.dash.set_definition(def);
                                self.plan();
                            }
                            self.dash.badge = None;
                        }
                        // Keep the last good definition, and say why the new one was not taken.
                        Err(error) => self.dash.badge = Some(error),
                    }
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

    fn draw(&mut self, terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> io::Result<Rect> {
        let completed = terminal.try_draw(|frame| {
            self.dash.render(frame.area(), frame.buffer_mut(), now_ms());
            self.dash.images.as_mut().map_or(Ok(()), Images::flush)
        })?;
        Ok(completed.area)
    }

    #[cfg(feature = "screensaver")]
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
            let result = Definitions::load(&Definitions::layers(layers(&files, staged.as_ref())))
                .map(|mut def| {
                    def.retain_plugins(&plugins);
                    def
                })
                .map_err(|errors| errors.first().map(ToString::to_string).unwrap_or_default());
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
            Some(request) => self.request(request),
            None => {}
        }
        false
    }

    fn request(&mut self, request: Request) {
        if let Request::Refresh(ids) = &request {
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
            let mut data = SourceData::default();
            data.meta
                .insert("text".to_owned(), serde_json::Value::String(toast));
            let _ = tx.send(Msg::Data("toast".to_owned(), Ok(data)));
        });
    }

    fn data(&mut self, id: &str, result: Result<SourceData, String>) {
        if id == "toast" {
            if let Ok(data) = result {
                self.dash.toast = data
                    .meta
                    .get("text")
                    .and_then(|v| v.as_str())
                    .map(|text| (text.to_owned(), now_ms() + TOAST_MS));
            }
            return;
        }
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

/// The last data of each source on disk, for the next start's first frame. Written from the
/// fetch threads, when the data changed or the copy is [`SourceCache::REFRESH`] old.
struct SourceCache {
    dir: PathBuf,
    /// A hash of each source's last written content (all but `fetched_at`), and when.
    saved: Mutex<HashMap<String, (u64, Instant)>>,
}

impl SourceCache {
    const REFRESH: Duration = Duration::from_secs(30);

    fn new(dir: PathBuf) -> SourceCache {
        SourceCache {
            dir,
            saved: Mutex::new(HashMap::new()),
        }
    }

    fn save(&self, id: &str, data: &SourceData, now: Instant) {
        let Ok(content) =
            serde_json::to_string(&(&data.items, &data.meta, &data.text, &data.error))
        else {
            return;
        };
        let mut hasher = DefaultHasher::new();
        content.hash(&mut hasher);
        if !self.due(id, hasher.finish(), now) {
            return;
        }
        if let Ok(text) = serde_json::to_string(data) {
            let _ = std::fs::write(cache_file(&self.dir, id), text);
        }
    }

    /// Whether content with this hash is worth writing now; records it when it is.
    fn due(&self, id: &str, hash: u64, now: Instant) -> bool {
        let Ok(mut saved) = self.saved.lock() else {
            return true;
        };
        let fresh = saved.get(id).is_some_and(|(last, at)| {
            *last == hash && now.saturating_duration_since(*at) < Self::REFRESH
        });
        if !fresh {
            saved.insert(id.to_owned(), (hash, now));
        }
        !fresh
    }
}

/// Coalesces a burst of watcher events into one definition load, and never runs two at once.
#[derive(Default)]
struct Reload {
    due: Option<Instant>,
    loading: bool,
    /// An event came during the load: load once more after it.
    again: bool,
}

impl Reload {
    const QUIET: Duration = Duration::from_millis(200);

    fn event(&mut self, now: Instant) {
        if self.loading {
            self.again = true;
        } else {
            self.due.get_or_insert(now + Self::QUIET);
        }
    }

    /// `true` when a load starts now.
    fn start(&mut self, now: Instant) -> bool {
        if self.due.is_none_or(|due| now < due) {
            return false;
        }
        self.due = None;
        self.loading = true;
        true
    }

    fn done(&mut self, now: Instant) {
        self.loading = false;
        if std::mem::take(&mut self.again) {
            self.due = Some(now + Self::QUIET);
        }
    }

    fn deadline(&self) -> Option<Instant> {
        self.due
    }
}

/// Runs a command source (§18.4): argv without a shell, an env allowlist, a timeout.
pub struct CommandRunner;

impl CommandRunner {
    pub fn run(source: &CommandSource, host: &dyn Host) -> Result<SourceData, String> {
        let timeout = source
            .timeout
            .as_deref()
            .and_then(rexomp_domain::duration::parse)
            .unwrap_or(DEFAULT_TIMEOUT)
            .min(HARD_TIMEOUT);
        let output = Self::output(source, host, timeout)?;
        SourceData::parse(&output, source.shape.as_deref() == Some("lines"))
    }

    pub fn output(
        source: &CommandSource,
        host: &dyn Host,
        timeout: Duration,
    ) -> Result<String, String> {
        let home = std::env::var("HOME").unwrap_or_default();
        let expand = |arg: &String| match arg.strip_prefix("~/") {
            Some(rest) => format!("{home}/{rest}"),
            None => arg.clone(),
        };
        let (program, args) = source.command.split_first().ok_or("empty command")?;
        let mut command = Command::new(expand(program));
        command
            .args(args.iter().map(expand))
            .current_dir(host.cwd(source.cwd.as_deref().unwrap_or("root")))
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for key in ["PATH", "HOME", "LANG", "USER", "TMPDIR"]
            .iter()
            .map(|k| (*k).to_owned())
            .chain(source.env.iter().cloned())
        {
            if let Ok(value) = std::env::var(&key) {
                command.env(key, value);
            }
        }
        command.envs(host.source_env());
        let mut child = command
            .spawn()
            .map_err(|e| format!("{}: {e}", source.command[0]))?;
        let mut stdout = child.stdout.take().ok_or("no stdout")?;
        let reader = thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            text
        });
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if started.elapsed() >= timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {} s", timeout.as_secs()));
            }
            thread::sleep(Duration::from_millis(20));
        };
        let text = reader.join().unwrap_or_default();
        if !status.success() {
            return Err(format!("exited with {}", status.code().unwrap_or(-1)));
        }
        Ok(text)
    }
}

/// Source results by id, as `render_text` fetches them.
pub type Fetched = HashMap<String, Result<SourceData, String>>;

fn text_dashboard(mut def: Definition, view: &str, project: &str, host: &dyn Host) -> Dashboard {
    def.retain_plugins(&host.plugins());
    let mut dash = Dashboard::new(def, view, project);
    (dash.look, dash.warning) = host.look();
    dash
}

/// The source ids a view shows at any of these sizes.
pub fn text_sources(
    def: Definition,
    view: &str,
    project: &str,
    host: &dyn Host,
    sizes: &[(u16, u16)],
) -> Vec<String> {
    let dash = text_dashboard(def, view, project, host);
    let mut ids = Vec::new();
    for &(width, height) in sizes {
        for id in dash.sources(width, height) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

/// Fetches sources synchronously, all at once.
pub fn fetch(def: &Definition, ids: &[String], host: &dyn Host) -> Fetched {
    let fetch_one = |id: &str| {
        let result = match id.strip_prefix("command:") {
            Some(name) => match def.sources.get(name) {
                Some(source) => CommandRunner::run(source, host),
                None => Err("no such source".to_owned()),
            },
            None => host.builtin(id.strip_prefix("builtin:").unwrap_or(id)),
        };
        result.map(|mut data| {
            data.fetched_at = Some(now_ms());
            data
        })
    };
    thread::scope(|scope| {
        let handles: Vec<_> = ids
            .iter()
            .map(|id| (id, scope.spawn(|| fetch_one(id))))
            .collect();
        handles
            .into_iter()
            .map(|(id, handle)| {
                let result = handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                (id.clone(), result)
            })
            .collect()
    })
}

/// Renders a view once to plain text from fetched sources.
pub fn render_fetched(
    def: Definition,
    view: &str,
    project: &str,
    host: &dyn Host,
    fetched: &Fetched,
    width: u16,
    height: u16,
) -> String {
    draw_text(
        text_dashboard(def, view, project, host),
        fetched,
        width,
        height,
    )
}

/// Renders a view once to plain text, sources fetched synchronously: `dashboard render` uses it.
pub fn render_text(
    def: Definition,
    view: &str,
    project: &str,
    host: &dyn Host,
    width: u16,
    height: u16,
) -> String {
    let dash = text_dashboard(def, view, project, host);
    let fetched = fetch(dash.definition(), &dash.sources(width, height), host);
    draw_text(dash, &fetched, width, height)
}

fn draw_text(mut dash: Dashboard, fetched: &Fetched, width: u16, height: u16) -> String {
    for id in dash.sources(width, height) {
        let Some(result) = fetched.get(&id) else {
            continue;
        };
        let data = match result {
            Ok(data) => data.clone(),
            Err(error) => SourceData {
                stale: true,
                error: Some(error.clone()),
                ..SourceData::default()
            },
        };
        dash.set_data(&id, data);
    }
    let area = ratatui::layout::Rect::new(0, 0, width, height);
    let mut buf = ratatui::buffer::Buffer::empty(area);
    dash.render(area, &mut buf, now_ms());
    crate::text::plain(&buf)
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
    let encoded = base64(text.as_bytes());
    let mut out = io::stdout();
    write!(out, "\u{1b}]52;c;{encoded}\u{7}")?;
    out.flush()
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use super::{
        CommandRunner, Host, Reload, SourceCache, Staged, base64, fetch, layers, render_fetched,
        text_sources,
    };
    use crate::button::Look;
    use crate::dashboard::Request;
    use crate::data::SourceData;
    use crate::def::{CommandSource, Definitions};

    struct NoHost(PathBuf);

    impl Host for NoHost {
        fn builtin(&self, _: &str) -> Result<SourceData, String> {
            Err("none".to_owned())
        }
        fn every(&self, _: &str) -> Duration {
            Duration::from_secs(60)
        }
        fn request(&self, _: &Request) -> Result<Option<String>, String> {
            Ok(None)
        }
        fn source_env(&self) -> Vec<(String, String)> {
            vec![("REXOMP_PROJECT".to_owned(), "demo".to_owned())]
        }
        fn cwd(&self, _: &str) -> PathBuf {
            self.0.clone()
        }
        fn look(&self) -> (Look, Option<String>) {
            (Look::default(), None)
        }
        fn plugins(&self) -> Vec<String> {
            Vec::new()
        }
        fn watch(&self, _: Box<dyn Fn(String) + Send + Sync>) {}
    }

    fn source(script: &str) -> CommandSource {
        CommandSource {
            command: vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()],
            cwd: None,
            every: None,
            on: Vec::new(),
            timeout: Some("5s".to_owned()),
            env: Vec::new(),
            shape: None,
            remove: false,
        }
    }

    #[test]
    fn command_sources_get_the_project_env_and_report_failures() {
        let host = NoHost(std::env::temp_dir());
        let data = CommandRunner::run(
            &source(r#"printf '[{"p": "%s"}]' "$REXOMP_PROJECT""#),
            &host,
        )
        .unwrap();
        assert_eq!(data.items[0]["p"], "demo");
        assert_eq!(
            CommandRunner::run(&source("exit 3"), &host).unwrap_err(),
            "exited with 3"
        );
        assert!(
            CommandRunner::run(&source("echo nope"), &host)
                .unwrap_err()
                .starts_with("not JSON")
        );
        assert_eq!(base64(b"hi!"), "aGkh");
        assert_eq!(base64(b"hi"), "aGk=");
    }

    #[test]
    fn reload_coalesces_a_burst_and_never_overlaps_loads() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut reload = Reload::default();
        assert!(!reload.start(ms(0)));
        reload.event(ms(0));
        reload.event(ms(50));
        reload.event(ms(150));
        assert_eq!(reload.deadline(), Some(ms(200)));
        assert!(!reload.start(ms(199)));
        assert!(reload.start(ms(200)));
        assert!(!reload.start(ms(500)));
        // Saves during the load: one more load after it, none during it.
        reload.event(ms(300));
        reload.event(ms(350));
        assert_eq!(reload.deadline(), None);
        reload.done(ms(400));
        assert_eq!(reload.deadline(), Some(ms(600)));
        assert!(reload.start(ms(600)));
        reload.done(ms(700));
        assert_eq!(reload.deadline(), None);
    }

    #[test]
    fn a_staged_run_follows_the_staging_dir_and_falls_back_to_the_live_files() {
        let root = tempfile::tempdir().unwrap();
        let live = vec![root.path().join("dashboard.toml")];
        let staged = Staged {
            dir: root.path().join(".staging"),
            files: vec![root.path().join(".staging/dashboard.toml")],
        };
        assert_eq!(layers(&live, None), live.as_slice());
        assert_eq!(layers(&live, Some(&staged)), live.as_slice());
        std::fs::create_dir(&staged.dir).unwrap();
        assert_eq!(layers(&live, Some(&staged)), staged.files.as_slice());
        std::fs::remove_dir(&staged.dir).unwrap();
        assert_eq!(layers(&live, Some(&staged)), live.as_slice());
    }

    #[test]
    fn the_source_cache_skips_unchanged_data_for_a_while() {
        let cache = SourceCache::new(std::env::temp_dir());
        let t0 = Instant::now();
        assert!(cache.due("a", 1, t0));
        assert!(!cache.due("a", 1, t0 + Duration::from_secs(29)));
        assert!(cache.due("b", 1, t0));
        assert!(cache.due("a", 2, t0 + Duration::from_secs(29)));
        assert!(!cache.due("a", 2, t0 + Duration::from_secs(58)));
        assert!(cache.due("a", 2, t0 + Duration::from_secs(59)));
    }

    struct CountingHost(Mutex<HashMap<String, usize>>);

    impl Host for CountingHost {
        fn builtin(&self, id: &str) -> Result<SourceData, String> {
            *self.0.lock().unwrap().entry(id.to_owned()).or_default() += 1;
            Ok(SourceData::default())
        }
        fn every(&self, _: &str) -> Duration {
            Duration::from_secs(60)
        }
        fn request(&self, _: &Request) -> Result<Option<String>, String> {
            Ok(None)
        }
        fn source_env(&self) -> Vec<(String, String)> {
            Vec::new()
        }
        fn cwd(&self, _: &str) -> PathBuf {
            std::env::temp_dir()
        }
        fn look(&self) -> (Look, Option<String>) {
            (Look::default(), None)
        }
        fn plugins(&self) -> Vec<String> {
            Vec::new()
        }
        fn watch(&self, _: Box<dyn Fn(String) + Send + Sync>) {}
    }

    #[test]
    fn renders_share_one_fetch_per_source() {
        let def = Definitions::load(&Definitions::layers(&[])).unwrap();
        let host = CountingHost(Mutex::default());
        let sizes = [(80, 24), (130, 24), (200, 24)];
        let ids = text_sources(def.clone(), "master", "demo", &host, &sizes);
        assert!(!ids.is_empty());
        let fetched = fetch(&def, &ids, &host);
        for (width, height) in sizes {
            render_fetched(
                def.clone(),
                "master",
                "demo",
                &host,
                &fetched,
                width,
                height,
            );
        }
        let counts = host.0.lock().unwrap();
        assert_eq!(counts.len(), ids.len());
        assert!(counts.values().all(|&n| n == 1));
    }
}
