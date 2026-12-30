//! Rex port of rexomp (architecture §7.4, §12.1): the domain's [`Rex`] over the `rex` CLI.
//! Every call passes `--timeout` and has its own 3 s deadline, and is retried once after 200 ms when
//! Rex is replacing itself (`cannot execute`, Spec lesson 20). None but [`RexCli::session_new`]
//! starts a Rex server: one the user stopped would come back with every agent it had.

pub mod events;
mod parse;
pub mod resume;

use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rexomp_domain::layout::{Dir, Place, RexView};
use rexomp_domain::ports::{
    AppClient, Block, BlockPlace, BlockSize, Created, PortError, PortResult, Rex, SessionInfo,
    Side, Terminal,
};
use rexomp_exec::{Cmd, ExecError, Output, Runner, System};
use serde_json::json;

use crate::parse::Parse;
use crate::resume::RexConfig;

pub struct RexCli {
    runner: Arc<dyn Runner>,
    deadline: Duration,
    retry_after: Duration,
}

impl RexCli {
    /// §12.1.
    pub const DEADLINE: Duration = Duration::from_secs(3);
    pub const RETRY_AFTER: Duration = Duration::from_millis(200);

    pub fn new(deadline: Duration) -> RexCli {
        RexCli::with_runner(Arc::new(System), deadline, RexCli::RETRY_AFTER)
    }

    pub fn with_runner(
        runner: Arc<dyn Runner>,
        deadline: Duration,
        retry_after: Duration,
    ) -> RexCli {
        RexCli {
            runner,
            deadline,
            retry_after,
        }
    }

    fn cmd<I, S>(&self, args: I) -> Cmd
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        self.starting_cmd(["--autostart=false"]).args(args)
    }

    fn starting_cmd<I, S>(&self, args: I) -> Cmd
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        Cmd::new("rex", self.deadline)
            .arg("--timeout")
            .arg(format!("{}ms", self.deadline.as_millis()))
            .args(args)
    }

    fn run(&self, cmd: &Cmd) -> PortResult<String> {
        let mut output = self.once(cmd)?;
        if !output.success() && output.stderr.contains("cannot execute") {
            thread::sleep(self.retry_after);
            output = self.once(cmd)?;
        }
        if output.success() {
            return Ok(output.stdout);
        }
        Err(PortError::Failed {
            cmd: cmd.to_string(),
            code: output.code,
            stderr: output.stderr.trim().to_owned(),
        })
    }

    fn once(&self, cmd: &Cmd) -> PortResult<Output> {
        self.runner.run(cmd).map_err(|error| match error {
            ExecError::Timeout { cmd, after } => PortError::Timeout {
                cmd,
                after_ms: u64::try_from(after.as_millis()).unwrap_or(u64::MAX),
            },
            ExecError::Spawn { cmd, source } => PortError::Unavailable {
                cmd,
                reason: source.to_string(),
            },
        })
    }

    fn json<T>(&self, cmd: &Cmd, parse: fn(&str) -> Result<T, String>) -> PortResult<T> {
        let stdout = self.run(cmd)?;
        parse(&stdout).map_err(|reason| PortError::Parse {
            cmd: cmd.to_string(),
            reason,
        })
    }

    fn terminal(mut cmd: Cmd, terminal: &Terminal) -> Cmd {
        cmd = cmd
            .arg("-c")
            .arg(&terminal.cwd)
            .arg(format!("--focus={}", terminal.focus))
            .arg("--json");
        if !terminal.argv.is_empty() {
            cmd = cmd.arg("--").args(&terminal.argv);
        }
        cmd
    }

    /// `rex api call -s <session> <method> <payload>`.
    fn api(&self, session: &str, method: &str, payload: serde_json::Value) -> Cmd {
        self.cmd(["api", "call", "-s", session, method, &payload.to_string()])
    }

    /// `session.move_block`: unlike `rex block move`, it also takes a detached block.
    fn place(&self, session: &str, block: &str, beside: &str, direction: Side) -> PortResult<()> {
        let (dir, side) = match direction {
            Side::Right => (Dir::Horizontal, Place::After),
            Side::Left => (Dir::Horizontal, Place::Before),
            Side::Below => (Dir::Vertical, Place::After),
            Side::Above => (Dir::Vertical, Place::Before),
        };
        let payload = json!({
            "session_id": session,
            "block_id": block,
            "anchor_block_id": beside,
            "direction": dir.as_str(),
            "side": side.as_str(),
        });
        self.run(&self.api(session, "session.move_block", payload))
            .map(drop)
    }

    fn first_block(cmd: &str, created: Created) -> PortResult<String> {
        created
            .block_ids
            .into_iter()
            .next()
            .ok_or_else(|| PortError::Parse {
                cmd: cmd.to_owned(),
                reason: "no block created".to_owned(),
            })
    }

    /// Every record the programs of `block` report, as [`events`] sends them one by one.
    pub fn program_status(&self, block: &str) -> PortResult<Vec<serde_json::Value>> {
        let cmd = self.cmd(["block", "call", "-b", block, "-s", block, "program_status"]);
        self.json(&cmd, Parse::records)
    }

    /// Whether Rex says that `block` does not exist; any other failure leaves it unknown.
    pub fn block_gone(&self, block: &str) -> bool {
        matches!(
            self.block_inspect(block),
            Err(PortError::Failed { stderr, .. }) if stderr.contains("not found")
        )
    }

    /// What the Rex config file at `path`, or else the user's own, says of rexomp's trust rule.
    pub fn config(&self, path: Option<&Path>) -> PortResult<RexConfig> {
        let cmd = self.cmd(["config", "check", "--json"]).args(path);
        // A config with errors exits 1, with the same report.
        let output = self.once(&cmd)?;
        RexConfig::parse(&output.stdout).map_err(|reason| PortError::Parse {
            cmd: cmd.to_string(),
            reason: format!("{reason}: {}", output.stderr.trim()),
        })
    }

    pub fn config_reload(&self) -> PortResult<()> {
        let cmd = self.cmd(["config", "reload", "--json"]);
        let output = self.once(&cmd)?;
        // An error in the file exits 1 even when the rest of it is loaded: a report says it was read.
        if output.success() || RexConfig::is_reloaded(&output.stdout) {
            return Ok(());
        }
        Err(PortError::Failed {
            cmd: cmd.to_string(),
            code: output.code,
            stderr: output.stderr.trim().to_owned(),
        })
    }

    pub fn session_new(
        &self,
        label: &str,
        cwd: &Path,
        argv: &[String],
    ) -> PortResult<(String, String)> {
        let cmd = self
            .starting_cmd(["new", label, "-c"])
            .arg(cwd)
            .args(["--json", "--"])
            .args(argv);
        self.json(&cmd, Parse::new_session)
    }
}

impl Rex for RexCli {
    /// `-s <block>` names the session holding it: without it, Rex looks only in the caller's.
    fn block_inspect(&self, block: &str) -> PortResult<BlockPlace> {
        let cmd = self.cmd(["block", "inspect", block, "-s", block, "--json"]);
        self.json(&cmd, Parse::block_place)
    }

    fn session_inspect(&self, session: &str) -> PortResult<SessionInfo> {
        let cmd = self.cmd(["session", "inspect", session, "--json"]);
        self.json(&cmd, Parse::session)
    }

    fn session_rename(&self, session: &str, label: &str) -> PortResult<()> {
        self.run(&self.cmd(["session", "rename", session, label]))
            .map(drop)
    }

    fn block_ls(&self, session: &str) -> PortResult<Vec<Block>> {
        let cmd = self.cmd(["block", "ls", "-s", session, "--json", "--short=false"]);
        self.json(&cmd, Parse::blocks)
    }

    fn window_new(&self, session: &str, terminal: &Terminal) -> PortResult<Created> {
        let cmd = self.cmd(["window", "new", "-s", session, &terminal.label]);
        self.json(&Self::terminal(cmd, terminal), Parse::created)
    }

    fn window_rename(&self, session: &str, window: &str, label: &str) -> PortResult<()> {
        self.run(&self.cmd(["window", "rename", "-s", session, window, label]))
            .map(drop)
    }

    fn window_move_after(&self, session: &str, window: &str, after: &str) -> PortResult<()> {
        self.run(&self.cmd(["window", "move", "-s", session, window, "--after", after]))
            .map(drop)
    }

    fn window_close(&self, session: &str, window: &str) -> PortResult<()> {
        self.run(&self.cmd(["window", "close", "-s", session, window]))
            .map(drop)
    }

    fn split(
        &self,
        session: &str,
        anchor: &str,
        side: Side,
        ratio: u8,
        terminal: &Terminal,
    ) -> PortResult<String> {
        let ratio = ratio.to_string();
        let cmd = self.cmd([
            "split",
            "-s",
            session,
            "-b",
            anchor,
            "--split",
            side.as_str(),
            "--ratio",
            &ratio,
            "--label",
            &terminal.label,
        ]);
        let created = self.json(&Self::terminal(cmd, terminal), Parse::created)?;
        Self::first_block("rex split", created)
    }

    fn session_view(&self, session: &str) -> PortResult<RexView> {
        let cmd = self.api(session, "session.view", json!({ "session_id": session }));
        self.json(&cmd, Parse::view)
    }

    fn new_split(
        &self,
        session: &str,
        anchor: &str,
        dir: Dir,
        side: Place,
        ratio: Option<f64>,
        terminal: &Terminal,
    ) -> PortResult<String> {
        let mut payload = json!({
            "session_id": session,
            "anchor_id": anchor,
            "direction": dir.as_str(),
            "side": side.as_str(),
            "focus": terminal.focus,
            "layout": {"block": {
                "flavor": "com.superlogical.terminal.shell",
                "label": terminal.label,
                "options": {"command": terminal.argv, "cwd": terminal.cwd},
            }},
        });
        if let Some(ratio) = ratio {
            payload["ratio"] = json!(ratio);
        }
        let created = self.json(
            &self.api(session, "session.new_split", payload),
            Parse::created,
        )?;
        Self::first_block("rex session.new_split", created)
    }

    fn resize_pane(
        &self,
        session: &str,
        before: &str,
        after: &str,
        dir: Dir,
        ratio: f64,
    ) -> PortResult<()> {
        let payload = json!({
            "session_id": session,
            "before_block_id": before,
            "after_block_id": after,
            "direction": dir.as_str(),
            "ratio": ratio,
        });
        self.run(&self.api(session, "session.resize_pane", payload))
            .map(drop)
    }

    fn block_new_detached(
        &self,
        session: &str,
        cwd: &Path,
        argv: &[String],
        env: &[(String, String)],
        name: &str,
    ) -> PortResult<String> {
        let env: serde_json::Map<String, serde_json::Value> = env
            .iter()
            .map(|(key, value)| (key.clone(), json!(value)))
            .collect();
        let payload = json!({
            "session_id": session,
            "flavor": "com.superlogical.terminal.shell",
            "label": name,
            "options": {"command": argv, "cwd": cwd, "env": env},
        });
        self.json(
            &self.api(session, "session.new_block", payload),
            Parse::new_block,
        )
    }

    fn block_move(&self, block: &str, beside: &str, direction: Side) -> PortResult<()> {
        let session = self.block_inspect(beside)?.session_id;
        self.place(&session, block, beside, direction)
    }

    /// Rex only creates windows with new blocks: the block takes the place of a stand-in.
    fn block_to_tab(&self, block: &str) -> PortResult<String> {
        let place = self.block_inspect(block)?;
        let stand_in = Terminal {
            label: place.block.label,
            cwd: "/".into(),
            argv: vec!["/bin/cat".to_owned()],
            focus: true,
        };
        let created = self.window_new(&place.session_id, &stand_in)?;
        let window = created.window_id.clone().unwrap_or_default();
        let stand_in = Self::first_block("rex window new", created)?;
        let moved = self.place(&place.session_id, block, &stand_in, Side::Right);
        let closed = self.block_close(&stand_in);
        moved.and(closed).map(|()| window)
    }

    fn block_detach(&self, block: &str) -> PortResult<()> {
        let session = self.block_inspect(block)?.session_id;
        let payload = json!({ "session_id": session, "block_id": block });
        self.run(&self.api(&session, "session.detach_block", payload))
            .map(drop)
    }

    fn block_rename(&self, block: &str, label: &str) -> PortResult<()> {
        self.run(&self.cmd(["block", "rename", block, label]))
            .map(drop)
    }

    fn block_close(&self, block: &str) -> PortResult<()> {
        self.run(&self.cmd(["block", "close", block, "-s", block]))
            .map(drop)
    }

    fn block_zoom(&self, block: &str) -> PortResult<()> {
        self.run(&self.cmd(["zoom", block, "--on"])).map(drop)
    }

    fn block_send(&self, block: &str, text: &str, submit: Option<&str>) -> PortResult<()> {
        self.run(&self.cmd(["block", "send", "-b", block, text]))?;
        match submit {
            Some(key) => self
                .run(&self.cmd(["block", "send-key", "-b", block, key]))
                .map(drop),
            None => Ok(()),
        }
    }

    fn block_size(&self, block: &str) -> PortResult<BlockSize> {
        self.json(
            &self.cmd(["block", "call", "-b", block, "size"]),
            Parse::size,
        )
    }

    fn block_foreground(&self, block: &str) -> PortResult<String> {
        self.json(
            &self.cmd(["block", "call", "-b", block, "-s", block, "process"]),
            Parse::foreground,
        )
    }

    fn apps(&self) -> PortResult<Vec<AppClient>> {
        self.json(
            &self.cmd(["client", "ls", "--json", "--short=false"]),
            Parse::apps,
        )
    }

    fn select(&self, client: &str, session: &str, window: &str) -> PortResult<()> {
        let cmd = self.cmd([
            "-C",
            client,
            "do",
            "session.select",
            &format!("session_id={session}"),
            &format!("window_id={window}"),
        ]);
        self.run(&cmd).map(drop).map_err(|error| match error {
            PortError::Failed { stderr, .. }
                if stderr
                    .to_ascii_lowercase()
                    .contains("not accepting actions") =>
            {
                PortError::RemoteControlOff
            }
            other => other,
        })
    }
}

#[cfg(test)]
mod tests;
