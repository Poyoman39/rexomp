//! Rex port of rexomp-next (architecture §7.4, §12.1): the domain's [`Rex`] over the `rex` CLI.
//! Every call passes `--timeout` and has its own 3 s deadline, and is retried once after 200 ms when
//! Rex is replacing itself (`cannot execute`, Spec lesson 20).

pub mod events;
pub mod parse;

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rexomp_domain::ports::{
    AppClient, Block, BlockPlace, Created, PortError, PortResult, Rex, SessionInfo, Side, Terminal,
};
use rexomp_exec::{Cmd, ExecError, Output, Runner, System};

use crate::parse::Parse;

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
}

impl Rex for RexCli {
    fn block_inspect(&self, block: &str) -> PortResult<BlockPlace> {
        let cmd = self.cmd(["block", "inspect", block, "--json"]);
        self.json(&cmd, Parse::block_place)
    }

    fn session_inspect(&self, session: &str) -> PortResult<SessionInfo> {
        let cmd = self.cmd(["session", "inspect", session, "--json"]);
        self.json(&cmd, Parse::session)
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

    fn window_close(&self, session: &str, window: &str) -> PortResult<()> {
        self.run(&self.cmd(["window", "close", "-s", session, window]))
            .map(drop)
    }

    fn split(
        &self,
        anchor: &str,
        side: Side,
        ratio: u8,
        terminal: &Terminal,
    ) -> PortResult<String> {
        let ratio = ratio.to_string();
        let cmd = self.cmd([
            "split",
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
        created
            .block_ids
            .into_iter()
            .next()
            .ok_or_else(|| PortError::Parse {
                cmd: "rex split".to_owned(),
                reason: "no block created".to_owned(),
            })
    }

    fn block_rename(&self, block: &str, label: &str) -> PortResult<()> {
        self.run(&self.cmd(["block", "rename", block, label]))
            .map(drop)
    }

    fn block_close(&self, block: &str) -> PortResult<()> {
        self.run(&self.cmd(["block", "close", block])).map(drop)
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
        self.run(&cmd).map(drop)
    }
}

#[cfg(test)]
mod tests;
