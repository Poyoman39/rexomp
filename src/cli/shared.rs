use std::fmt::Display;
use std::process::ExitCode;
use std::time::Duration;

use rexomp_client::core::{CoreProcess, Started};
use rexomp_client::lifecycle::{Ctx, Failure};
use rexomp_client::lifecycle::message::MessageCommand;
use rexomp_config::{Config, Loader, Sources, Timeouts};
use rexomp_core::session::Session;
use rexomp_domain::inbox::MessageKind;
use rexomp_domain::ops::{ClientInfo, ClientKind};
use rexomp_domain::ports::Rex;
use rexomp_exec::{Cmd, Runner, System};
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::inbox::InboxTarget;
use rexomp_store::paths::{Project, StateDir};
use rexomp_tui::button::Look;
use rexomp_tui::theme::Theme;

pub struct Shared;

impl Shared {
    pub fn state_dir() -> Result<StateDir, String> {
        let cwd = std::env::current_dir().map_err(|error| format!("current dir: {error}"))?;
        StateDir::from_env(&cwd).map_err(|error| error.to_string())
    }

    pub fn session() -> Result<Session, Failure> {
        Session::open(
            Self::state_dir().map_err(|e| Failure::new(1, e))?,
            Self::client(),
        )
    }

    pub fn get_anchor_block(ctx: &Ctx<'_>) -> Result<String, Failure> {
        std::env::var("REXOMP_ANCHOR_BLOCK")
            .ok()
            .filter(|block| !block.is_empty())
            .or_else(|| ctx.env.rex_block.clone())
            .ok_or_else(|| Failure::new(1, "run this inside a Rex pane (no REX_BLOCK)"))
    }

    pub fn fail(error: impl Display) -> ExitCode {
        eprintln!("rexomp: {error}");
        ExitCode::FAILURE
    }

    /// §12.1 deadlines from the config of the project here, or the defaults.
    pub fn timeouts() -> Timeouts {
        let project = std::env::current_dir()
            .ok()
            .and_then(|cwd| Project::discover(&cwd))
            .map(|project| rexomp_config::Project {
                root: project.root,
                name: project.name,
            });
        let deadline = Duration::from_millis(500);
        match Sources::from_process(project) {
            Some(sources) => Loader::default().load(&sources, deadline).config.timeouts(),
            // No home directory, so no config files: the §12.1 values.
            None => Config::defaults().timeouts(),
        }
    }

    pub fn look(config: &Config) -> (Look, Option<String>) {
        Theme::apply_config(
            config.color_theme().as_deref(),
            config.panel_colors().as_deref(),
        );
        Look::from_config(
            Some(&config.button_style()),
            Some(config.icons()),
            Some(&config.button_compact()),
            Some(config.button_images()),
        )
    }

    pub fn client() -> ClientInfo {
        let var = |key| {
            std::env::var(key)
                .ok()
                .filter(|value: &String| !value.is_empty())
        };
        ClientInfo {
            kind: ClientKind::Cli,
            pid: std::process::id(),
            role: var("REXOMP_ROLE"),
            block: var("REX_BLOCK"),
        }
    }

    pub fn age(ms: u64) -> String {
        let secs = ms / 1000;
        match secs {
            0..60 => format!("{secs}s"),
            60..3600 => format!("{}m", secs / 60),
            3600..86_400 => format!("{}h", secs / 3600),
            _ => format!("{}d", secs / 86_400),
        }
    }

    /// After queueing: starts the core if it is down (never waited on), and says how it stands.
    /// The intent is already durable, so a failed start is only reported.
    pub fn nudge_core(dir: &StateDir) -> String {
        if rexomp_client::rpc::Core::kick(dir) {
            return "core running, kicked".to_owned();
        }
        let started = CoreProcess::binary()
            .map_err(|error| error.to_string())
            .and_then(|exe| {
                CoreProcess::autostart(dir, &exe, &SystemClock).map_err(|error| error.to_string())
            });
        match started {
            Ok(Started::AlreadyRunning(pid)) => format!("core running, pid {pid}"),
            Ok(Started::Spawned(pid)) => format!("core starting, pid {pid}"),
            Ok(Started::Throttled) => "core not running, start throttled".to_owned(),
            Err(error) => format!("core not started: {error}"),
        }
    }

    pub fn quote_line(words: &[String]) -> String {
        words
            .iter()
            .map(|word| Self::quote(word))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn collapse_whitespace(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    pub fn open_url(url: &str) -> Result<(), String> {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        System
            .run(&Cmd::new(opener, Duration::from_secs(5)).arg(url))
            .map(drop)
            .map_err(|e| e.to_string())
    }

    pub fn send_to_agent(
        rex: &dyn Rex,
        dir: &StateDir,
        from: &str,
        slug: Option<&str>,
        block: &str,
        text: &str,
    ) -> Result<Option<String>, String> {
        if !block.is_empty() {
            match rex.block_send(block, text, Some("Enter")) {
                Ok(()) => return Ok(None),
                Err(error) if rex.block_inspect(block).is_ok() => return Err(error.to_string()),
                Err(_) => {}
            }
        }
        let slug = slug.ok_or("no agent pane")?;
        MessageCommand::post(
            dir,
            SystemClock.millis(),
            &InboxTarget::Masters,
            MessageKind::Plugin,
            from.to_owned(),
            &format!(
                "The agent pane of rexompTab {slug} is gone and the user asked it to run `{text}`: \
                 respawn it with /rx-respawn {slug}, then have it run `{text}`."
            ),
        )
        .map_err(|e| e.message)?;
        Ok(Some(format!(
            "{slug}'s agent is gone: asked the master to respawn it and run {text}"
        )))
    }

    pub fn quote(arg: &str) -> String {
        if arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@".contains(c))
        {
            arg.to_owned()
        } else {
            format!("'{}'", arg.replace('\'', "'\\''"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_line_keeps_a_shell_c_script_one_word() {
        let words = ["sh", "-c", "npm i --no-save && npm run storybook"].map(str::to_owned);
        assert_eq!(
            Shared::quote_line(&words),
            "sh -c 'npm i --no-save && npm run storybook'"
        );
    }
}
