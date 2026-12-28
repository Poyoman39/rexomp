use std::fmt::Display;
use std::process::{Command, ExitCode};
use std::time::Duration;

use rexomp_agent::AgentKind;
use rexomp_client::core::{CoreProcess, Started};
use rexomp_client::lifecycle::message::MessageCommand;
use rexomp_client::lifecycle::{Ctx, Failure};
use rexomp_config::Config;
use rexomp_core::session::Session;
use rexomp_domain::inbox::MessageKind;
use rexomp_domain::ops::{ClientInfo, ClientKind};
use rexomp_domain::ports::Rex;
use rexomp_exec::{Cmd, Runner, System};
use rexomp_memory::Kit;
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::inbox::InboxTarget;
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::StateDir;
use rexomp_tui::button::Look;
use rexomp_tui::theme::Theme;

use super::codex_hook::command::RxCommand;

pub const REX_AUTOBALANCE_WARNING: &str =
    "Rex autobalance is on: turn off \"Autobalance splits\" in Rex Settings > Splits & Focus";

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

    pub fn is_rex_autobalance_on() -> bool {
        cfg!(target_os = "macos")
            && Command::new("defaults")
                .args([
                    "read",
                    "com.superlogical.rex",
                    "Workspace.balancesSplitsOnCreation",
                ])
                .output()
                .is_ok_and(|output| {
                    !output.status.success()
                        || String::from_utf8_lossy(&output.stdout).trim() != "0"
                })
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

    fn runs_codex(dir: &StateDir, block: &str) -> bool {
        Overlay::read_state(dir, &Kit).is_ok_and(|read| {
            let state = read.state;
            let tabs = state
                .rexomp_tabs
                .iter()
                .filter(|tab| tab.block.as_deref() == Some(block))
                .map(|tab| &tab.agent);
            let masters = state
                .masters
                .iter()
                .filter(|master| master.block == block)
                .map(|master| &master.agent);
            tabs.chain(masters)
                .any(|agent| AgentKind::recorded(agent.as_deref()) == Ok(AgentKind::Codex))
        })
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
            let typed = RxCommand::typed(text)
                .filter(|_| Self::runs_codex(dir, block))
                .unwrap_or(text);
            match rex.block_send(block, typed, Some("Enter")) {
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
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_pane_recorded_with_codex_gets_its_commands_without_a_slash() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path());
        let tab = |slug: &str, block: &str, agent: &str| {
            json!({
                "slug": slug, "type": "Fix", "title": "x", "branch": slug, "base": "main",
                "worktree": "/w", "links": [], "created_at": 1, "location_policy": "auto",
                "prepared": false, "spawned_by": "01MAYTFX6YAASK48KPPXY9F4TP", "status": "active",
                "tab": "open", "block": block, "agent": agent,
            })
        };
        let master = json!({
            "id": "bm", "block": "bm", "rex_session": "s", "window": "w", "agent": "codex",
            "started_at": 1, "last_active_at": 1,
        });
        let write = |name: &str, doc: serde_json::Value| {
            std::fs::write(tmp.path().join(name), doc.to_string()).unwrap();
        };
        write(
            "rexomp-tabs.json",
            json!({"schema": 2, "seq": 1, "rexomp_tabs": [tab("a", "b1", "codex"), tab("b", "b2", "claude"), tab("c", "b3", "agy")]}),
        );
        write(
            "masters.json",
            json!({"schema": 2, "seq": 1, "masters": [master]}),
        );
        Overlay::read_state(&dir, &Kit).unwrap();
        let codex: Vec<&str> = ["b1", "b2", "b3", "bm", "none"]
            .into_iter()
            .filter(|block| Shared::runs_codex(&dir, block))
            .collect();
        assert_eq!(codex, ["b1", "bm"]);
    }

    #[test]
    fn quote_line_keeps_a_shell_c_script_one_word() {
        let words = ["sh", "-c", "npm i --no-save && npm run storybook"].map(str::to_owned);
        assert_eq!(
            Shared::quote_line(&words),
            "sh -c 'npm i --no-save && npm run storybook'"
        );
    }
}
