//! The app shell (§17.1): one loop over input, source results, definition reloads and a timer.
//! Every fetch runs on a background thread with a timeout; the loop only renders and routes
//! keys, so a key reaches the screen within a frame.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::iter;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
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

use crate::button::Look;
use crate::dashboard::{Dashboard, Request};
use crate::data::SourceData;
use crate::def::{self, CommandSource, Definition, Definitions};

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
    pub project: String,
    /// The definition layers after the embedded default, in merge order.
    pub files: Vec<PathBuf>,
    /// Watched for hot reload.
    pub watch: Vec<PathBuf>,
    pub cache: PathBuf,
    /// The screensaver starts after this many idle minutes; 0 never.
    pub idle_minutes: u64,
    #[cfg(feature = "screensaver")]
    pub tab: Option<crate::screensaver::tab::TabLink>,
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
                    version: 1,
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

pub fn run(config: ShellConfig, host: Arc<dyn Host>) -> io::Result<()> {
    let (def, badge) = load(&config.files, &host.plugins());
    let mut dash = Dashboard::new(def, &config.view, &config.project);
    dash.badge = badge;
    (dash.look, dash.warning) = host.look();
    // The first frame comes from the caches.
    for id in dash.sources(u16::MAX, u16::MAX) {
        if let Ok(text) = std::fs::read_to_string(cache_file(&config.cache, &id))
            && let Ok(mut data) = serde_json::from_str::<SourceData>(&text)
        {
            data.refreshing = true;
            dash.set_data(&id, data);
        }
    }

    let (tx, rx) = mpsc::channel();
    let refetch = Mutex::new(tx.clone());
    host.watch(Box::new(move |id| {
        if let Ok(tx) = refetch.lock() {
            let _ = tx.send(Msg::Refetch(id));
        }
    }));
    let input = tx.clone();
    let stopped = Arc::new(AtomicBool::new(false));
    let reading = Arc::clone(&stopped);
    let reader = thread::spawn(move || {
        iter::repeat_with(|| event::poll(READ_POLL))
            .take_while(|_| !reading.load(Ordering::Relaxed))
            .map_while(Result::ok)
            .filter(|ready| *ready)
            .map_while(|_| event::read().ok())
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

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
    terminal.hide_cursor()?;
    let result = Loop {
        dash,
        host,
        config,
        tx,
        schedules: HashMap::new(),
    }
    .run(&mut terminal, &rx);
    let _ = show_pointer(false);
    let _ = execute!(
        terminal.backend_mut(),
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    stopped.store(true, Ordering::Relaxed);
    let _ = reader.join();
    drain_events();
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
        loop {
            let size = terminal.size()?;
            self.schedule(size.width, size.height);
            #[cfg(feature = "screensaver")]
            {
                dirty |= idle.sync();
                if idle.running() {
                    if idle.frame_due() {
                        terminal.draw(|frame| idle.animate(frame.buffer_mut()))?;
                    }
                } else if idle.due() {
                    let completed = terminal.draw(|frame| {
                        self.dash.render(frame.area(), frame.buffer_mut(), now_ms());
                    })?;
                    idle.start(completed.buffer.clone());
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
                terminal
                    .draw(|frame| self.dash.render(frame.area(), frame.buffer_mut(), now_ms()))?;
                dirty = false;
                if let Some(over) = self.dash.track_pointer() {
                    let _ = show_pointer(over);
                }
            }
            #[cfg(feature = "screensaver")]
            let wait = idle.wait(next_tick);
            #[cfg(not(feature = "screensaver"))]
            let wait = next_tick.saturating_duration_since(Instant::now());
            let msg = match pending.map_or_else(|| rx.recv_timeout(wait), Ok) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    if Instant::now() >= next_tick {
                        // Ages and clocks move each second; the diff renderer writes only changes.
                        next_tick = Instant::now() + Duration::from_secs(1);
                        dirty = true;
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
                    dirty |= self.dash.look != look || self.dash.warning != warning;
                    (self.dash.look, self.dash.warning) = (look, warning);
                }
                Msg::Reload => {
                    let tx = self.tx.clone();
                    let host = Arc::clone(&self.host);
                    let files = self.config.files.clone();
                    thread::spawn(move || {
                        let (look, warning) = host.look();
                        let _ = tx.send(Msg::Look(look, warning));
                        let plugins = host.plugins();
                        let result = Definitions::load(&Definitions::layers(&files))
                            .map(|mut def| {
                                def.retain_plugins(&plugins);
                                def
                            })
                            .map_err(|errors| {
                                errors.first().map(ToString::to_string).unwrap_or_default()
                            });
                        let _ = tx.send(Msg::Definition(result));
                    });
                }
                Msg::Definition(Ok(def)) => {
                    if def != *self.dash.definition() {
                        self.dash.set_definition(def);
                        self.schedules.clear();
                    }
                    self.dash.badge = None;
                    dirty = true;
                }
                // Keep the last good definition, and say why the new one was not taken.
                Msg::Definition(Err(error)) => {
                    self.dash.badge = Some(error);
                    dirty = true;
                }
                Msg::Refetch(id) => {
                    self.request(Request::Refresh(vec![id]));
                    dirty = true;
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
                    self.dash.scroll(-1);
                    None
                }
                MouseEventKind::ScrollDown => {
                    self.dash.scroll(1);
                    None
                }
                MouseEventKind::Moved | MouseEventKind::Drag(MouseButton::Left) => {
                    self.dash.hover = Some((mouse.column, mouse.row));
                    None
                }
                _ => None,
            },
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
                if let Some(data) = self.dash.data(id).cloned() {
                    self.dash.set_data(
                        id,
                        SourceData {
                            refreshing: true,
                            ..data
                        },
                    );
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
                    .map(str::to_owned);
            }
            return;
        }
        if let Some(schedule) = self.schedules.get_mut(id) {
            schedule.running = false;
        }
        match result {
            Ok(mut data) => {
                data.fetched_at = Some(now_ms());
                data.stale = false;
                data.refreshing = false;
                if let Ok(text) = serde_json::to_string(&data) {
                    let _ = std::fs::create_dir_all(&self.config.cache);
                    let _ = std::fs::write(cache_file(&self.config.cache, id), text);
                }
                self.dash.set_data(id, data);
            }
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

    /// Starts every visible source that is due, at most [`CONCURRENT`] at once.
    fn schedule(&mut self, width: u16, height: u16) {
        let mut running = self.schedules.values().filter(|s| s.running).count();
        for id in self.dash.sources(width, height) {
            let command = id
                .strip_prefix("command:")
                .and_then(|name| self.dash.definition().sources.get(name).cloned());
            let every = match &command {
                Some(source) => source
                    .every
                    .as_deref()
                    .and_then(def::duration)
                    .unwrap_or(DEFAULT_EVERY),
                None => self.host.every(id.strip_prefix("builtin:").unwrap_or(&id)),
            };
            let schedule = self.schedules.entry(id.clone()).or_insert(Schedule {
                every,
                last: None,
                running: false,
            });
            // Data older than twice its period is stale even before a fetch fails.
            if let Some(data) = self.dash.data(&id)
                && data.fetched_at.is_some_and(|at| {
                    now_ms().saturating_sub(at) > 2 * schedule.every.as_millis() as u64
                })
                && !data.stale
            {
                let mut data = data.clone();
                data.stale = true;
                self.dash.set_data(&id, data);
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
            let tx = self.tx.clone();
            let host = Arc::clone(&self.host);
            thread::spawn(move || {
                let result = match (&command, id.strip_prefix("builtin:")) {
                    (Some(source), _) => CommandRunner::run(source, host.as_ref()),
                    (None, Some(builtin)) => host.builtin(builtin),
                    (None, None) if id.starts_with("plugin:") => host.builtin(&id),
                    (None, None) => Err(format!("unknown source {id}")),
                };
                let _ = tx.send(Msg::Data(id, result));
            });
        }
    }
}

/// Runs a command source (§18.4): argv without a shell, an env allowlist, a timeout.
pub struct CommandRunner;

impl CommandRunner {
    pub fn run(source: &CommandSource, host: &dyn Host) -> Result<SourceData, String> {
        let timeout = source
            .timeout
            .as_deref()
            .and_then(def::duration)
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

/// Renders a view once to plain text, sources fetched synchronously: `dashboard render` and
/// `dashboard check` use it.
pub fn render_text(
    def: Definition,
    view: &str,
    project: &str,
    host: &dyn Host,
    width: u16,
    height: u16,
) -> String {
    let mut def = def;
    def.retain_plugins(&host.plugins());
    let mut dash = Dashboard::new(def, view, project);
    (dash.look, dash.warning) = host.look();
    for id in dash.sources(width, height) {
        let result = match id.strip_prefix("command:") {
            Some(name) => match dash.definition().sources.get(name).cloned() {
                Some(source) => CommandRunner::run(&source, host),
                None => Err("no such source".to_owned()),
            },
            None => match id.strip_prefix("builtin:") {
                Some(builtin) => host.builtin(builtin),
                None => host.builtin(&id),
            },
        };
        let data = match result {
            Ok(mut data) => {
                data.fetched_at = Some(now_ms());
                data
            }
            Err(error) => SourceData {
                stale: true,
                error: Some(error),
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

const READ_POLL: Duration = Duration::from_millis(50);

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
    use std::path::PathBuf;
    use std::time::Duration;

    use super::{CommandRunner, Host, base64};
    use crate::button::Look;
    use crate::dashboard::Request;
    use crate::data::SourceData;
    use crate::def::CommandSource;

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
}
