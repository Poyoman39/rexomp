//! rexompTab lifecycle (§7–§9): spawn, wrap, respawn, rename, ls, report, tell, init and
//! sync-main.
//!
//! The client performs the effects itself (git, Rex) and records each one as an intent, so the
//! lifecycle works the same whether the core is up, down or racing another core (§5.1).

pub mod agent_pane;
pub mod agent_tab;
pub mod claim;
pub mod init;
pub mod ls;
pub mod master;
pub mod message;
pub mod ready;
pub mod rename;
pub mod respawn;
pub mod restart;
pub mod spawn;
pub mod sync_main;
pub mod wrap;

#[cfg(test)]
pub(crate) mod fakes;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::Duration;

use rexomp_domain::calendar::Utc;
use rexomp_domain::clock::Clock;
use rexomp_domain::layout::SubagentLayout;
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::naming::{Naming, ROLE_REXOMP_TAB};
use rexomp_domain::ops::{ClientInfo, Op};
use rexomp_domain::ports::{Gh, Git, PortError, Rex};
use rexomp_domain::state::{RexompTab, State};
use rexomp_plugin::host::{HookReport, Plugins};
use rexomp_plugin::manifest::Hook;
use rexomp_store::StoreError;
use rexomp_store::clock::Millis;
use rexomp_store::inbox::InboxTarget;
use rexomp_store::intents::Intents;
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::StateDir;

/// Where a command writes its lines: stdout and stderr in the CLI, a buffer in tests.
pub trait Console {
    fn out(&mut self, line: &str);
    fn warn(&mut self, line: &str);
}

/// A command that stopped: `code` 1 is an error, 2 a refusal the agent resolves with the user.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct Failure {
    pub message: String,
    pub code: u8,
}

impl Failure {
    pub fn new(code: u8, message: impl Into<String>) -> Failure {
        Failure {
            message: message.into(),
            code,
        }
    }
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Failure {
        Failure::new(1, error.to_string())
    }
}

impl From<PortError> for Failure {
    fn from(error: PortError) -> Failure {
        Failure::new(1, error.to_string())
    }
}

/// What a pane process needs from the caller: who it is and what to forward.
#[derive(Clone, Debug, Default)]
pub struct Env {
    /// `REX_BLOCK` of the calling pane.
    pub rex_block: Option<String>,
    /// `REXOMP_ROLE`, `REXOMP_SLUG`, `REXOMP_ASK` and `REXOMP_TRIGGER` of the caller.
    pub role: Option<String>,
    pub slug: Option<String>,
    pub ask: Option<String>,
    pub trigger: Option<String>,
    /// The binary new panes run (`REXOMP_BIN` or this executable).
    pub bin: PathBuf,
    /// Variables new panes get on top of Rex's login env (§4.3): `PATH`, XDG dirs, `REXOMP_STATE`,
    /// `REXOMP_TEST_AGENT_CMD`, and the config overrides of the environment. Never secrets.
    pub forward: Vec<(String, String)>,
    /// `$XDG_CONFIG_HOME/rexomp`, home of the project scripts.
    pub config_dir: PathBuf,
}

/// Everything a lifecycle command works with.
pub struct Ctx<'a> {
    pub dir: &'a StateDir,
    pub root: PathBuf,
    pub project: String,
    pub git: &'a dyn Git,
    pub gh: &'a dyn Gh,
    pub rex: &'a dyn Rex,
    pub kit: &'a dyn MemoryKit,
    pub clock: &'a dyn Clock,
    pub client: ClientInfo,
    pub env: Env,
    pub subagent_pane_percent: u8,
    pub subagent_layout: SubagentLayout,
    /// The enabled plugins: hooks and init sources (§16).
    pub plugins: &'a Plugins,
    /// Waits out a layout delay (`thread::sleep`, nothing in tests).
    pub pause: fn(Duration),
}

impl Ctx<'_> {
    pub fn state(&self) -> Result<State, Failure> {
        Ok(Overlay::read(self.dir, self.kit)?.state)
    }

    pub fn queue(&self, op: Op) -> Result<(), Failure> {
        Intents::append(self.dir, self.clock, self.client.clone(), op)?;
        Ok(())
    }

    pub fn now(&self) -> u64 {
        self.clock.millis()
    }

    pub fn today(&self) -> String {
        format_date(self.now())
    }

    /// The registry entry of `slug`, from the overlay.
    pub fn rexomp_tab(&self, state: &State, slug: &str) -> Result<RexompTab, Failure> {
        state
            .rexomp_tabs
            .iter()
            .find(|w| w.slug == slug)
            .cloned()
            .ok_or_else(|| Failure::new(1, format!("no rexompTab {slug}")))
    }

    /// The session holding `block`, asked of Rex every time (P3).
    pub fn session_of(&self, block: &str) -> Result<String, PortError> {
        Ok(self.rex.block_inspect(block)?.session_id)
    }

    /// Whether `block` shows a shell at its prompt, which is what Rex leaves of a program it does
    /// not restore. Not when the user runs something there, nor when Rex does not say.
    pub fn is_left_shell(&self, block: &str) -> bool {
        const SHELLS: [&str; 14] = [
            "zsh", "bash", "fish", "nu", "sh", "ash", "dash", "ksh", "mksh", "oksh", "pdksh",
            "yash", "tcsh", "csh",
        ];
        self.rex
            .block_foreground(block)
            .is_ok_and(|name| SHELLS.contains(&name.as_str()))
    }

    /// `env K=V… <bin> <args…>`: a pane's command, with only the forwarded variables.
    pub fn pane_argv(&self, extra: &[(&str, String)], args: &[&str]) -> Vec<String> {
        let mut argv = vec!["env".to_owned()];
        for (key, value) in &self.env.forward {
            argv.push(format!("{key}={value}"));
        }
        argv.push(format!("REXOMP_STATE={}", self.dir.path().display()));
        argv.push(format!("REXOMP_ROOT_PATH={}", self.root.display()));
        argv.push(format!("REXOMP_PROJECT={}", self.project));
        argv.push(format!("REXOMP_BIN={}", self.env.bin.display()));
        for (key, value) in extra {
            argv.push(format!("{key}={value}"));
        }
        argv.push(self.env.bin.display().to_string());
        argv.extend(args.iter().map(|arg| (*arg).to_owned()));
        argv
    }

    /// Runs the plugins' `hook` hooks; their warnings and notes go to the console.
    pub fn hooks(
        &self,
        hook: Hook,
        payload: &serde_json::Value,
        console: &mut dyn Console,
    ) -> HookReport {
        let report = self.plugins.hooks(hook, payload);
        report.notes.iter().for_each(|note| console.out(note));
        report
            .warnings
            .iter()
            .for_each(|warning| console.warn(&format!("rexomp: {warning}")));
        report
    }
}

/// A rexompTab as plugins see it.
pub fn rexomp_tab_json(rexomp_tab: &RexompTab) -> serde_json::Value {
    serde_json::to_value(rexomp_tab).unwrap_or_default()
}

/// A rexompTab's memory files, tab name and ping inbox; a child's hang under its parent (§7.7).
pub struct TabFiles;

impl TabFiles {
    pub fn brief(rexomp_tab: &RexompTab) -> String {
        Self::nested("briefs", rexomp_tab.parent.as_deref(), &rexomp_tab.slug)
    }

    pub fn summary(rexomp_tab: &RexompTab) -> String {
        Self::nested("summaries", rexomp_tab.parent.as_deref(), &rexomp_tab.slug)
    }

    /// Its role prompt, in the state dir: two tabs that start together each read their own.
    pub fn prompt(dir: &StateDir, slug: &str) -> PathBuf {
        dir.path()
            .join("prompts")
            .join(ROLE_REXOMP_TAB)
            .join(format!("{slug}.md"))
    }

    /// `<folder>/<slug>.md`, or `<folder>/<parent>/<slug>.md` for a child.
    pub fn nested(folder: &str, parent: Option<&str>, slug: &str) -> String {
        match parent {
            Some(parent) => format!("{folder}/{parent}/{slug}.md"),
            None => format!("{folder}/{slug}.md"),
        }
    }

    /// `[Type] Title`, or `↳ [Type] Title` for a child, with `status` before `[Type]`.
    pub fn label(kind: &str, title: &str, child: bool, status: Option<&str>) -> String {
        let arrow = if child { "↳ " } else { "" };
        let status = status.map(|s| format!("{s} ")).unwrap_or_default();
        format!("{arrow}{status}{}", Naming::tab(kind, title))
    }

    /// Where its wrap ping goes: its parent's inbox for a child, else the masters'.
    pub fn ping_target(rexomp_tab: &RexompTab) -> InboxTarget {
        match &rexomp_tab.parent {
            Some(parent) => InboxTarget::Tab(parent.clone()),
            None => InboxTarget::Masters,
        }
    }
}

/// Whether `path` exists; a path the OS cannot stat counts as present, so nothing overwrites it.
pub fn format_date(millis: u64) -> String {
    let utc = Utc::from_millis(millis);
    format!("{:04}-{:02}-{:02}", utc.year, utc.month, utc.day)
}

pub(crate) fn hash_bytes(seed: u128, bytes: impl Iterator<Item = u8>) -> u128 {
    bytes.fold(seed ^ 0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u128::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub fn exists(path: &Path) -> bool {
    path.try_exists().unwrap_or(true)
}
