//! Program Resume (OSC 7577): the command Rex runs to bring a pane back once its server restarted,
//! and the trust rule Rex wants before it runs it.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Proves to Rex that a report comes from a program of the pane.
pub struct ResumeToken(String);

impl ResumeToken {
    const ENV: &str = "OSC7577_TOKEN";
    /// By name, as a trust rule names it: Rex looks it up on the PATH of the restored shell.
    const PROGRAM: &str = "rexomp";
    /// Reopens the agent of the pane it runs in.
    pub const AGENT: &str = "_restore";
    /// Closes the pane it runs in.
    pub const PANE: &str = "_restore-pane";

    /// Takes the token out of the environment: a child that kept it could replace the reported
    /// command, and one in a sandbox could have Rex run its own outside it.
    ///
    /// # Safety
    ///
    /// No other thread may run yet.
    pub unsafe fn take() -> Option<ResumeToken> {
        let token = std::env::var(Self::ENV).ok()?;
        // SAFETY: the caller guarantees that this is the only thread.
        unsafe { std::env::remove_var(Self::ENV) };
        Some(ResumeToken(token))
    }

    /// Has Rex run `rexomp <command>` in this pane if its server restarts while this process runs.
    /// Best effort: without it the pane comes back as a shell.
    pub fn report(&self, command: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let sequence = self.sequence(std::process::id(), now, &[Self::PROGRAM, command]);
        if let Ok(mut tty) = OpenOptions::new().write(true).open("/dev/tty") {
            let _ = tty.write_all(sequence.as_bytes());
        }
    }

    fn sequence(&self, pid: u32, time: u64, argv: &[&str]) -> String {
        let argv: Vec<String> = argv.iter().map(|arg| STANDARD.encode(arg)).collect();
        let body = format!("pid={pid}:time={time}:argv={}", argv.join(","));
        let mac: String = Sha256::digest(format!("{body}:{}", self.0))
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("\x1b]7577;{body}:mac={mac}\x1b\\")
    }
}

/// What the user's Rex config says of rexomp's trust rule.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    On,
    Missing,
    /// Another rule under the same name, or one left out for a mistake: where it is.
    Other(String),
    /// The file stops with an error before its end: Rex then trusts nothing, whatever it lists.
    Broken,
    /// This Rex knows no trust rules.
    Unsupported,
}

/// `rex config check --json`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RexConfig {
    pub path: PathBuf,
    pub trust: Trust,
}

impl RexConfig {
    const RULE: &str = "rexomp";
    /// It trusts these two commands and nothing after them. Without `env`, Rex drops the variable.
    pub const TRUST_LINE: &str = r#"rex.set("resume.trust.rexomp", { command = { "rexomp", { "_restore", "_restore-pane" } }, env = { REXOMP_STATE = "keep" } })"#;

    pub(crate) fn parse(text: &str) -> Result<RexConfig, String> {
        let config: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let path = config["path"].as_str().ok_or("no path")?.into();
        Ok(RexConfig {
            path,
            trust: Self::trust(&config),
        })
    }

    /// Whether `rex config reload --json` read the file again.
    pub(crate) fn is_reloaded(report: &str) -> bool {
        serde_json::from_str::<Value>(report).is_ok_and(|report| report["generation"].is_u64())
    }

    fn trust(config: &Value) -> Trust {
        let named = |list: &str| {
            config[list]
                .as_array()
                .and_then(|rules| rules.iter().find(|rule| rule["name"] == Self::RULE))
        };
        if config.get("resume_rules").is_none() {
            return Trust::Unsupported;
        }
        if config["settings_incomplete"] == true {
            return Trust::Broken;
        }
        let command = json!([
            ResumeToken::PROGRAM,
            [ResumeToken::AGENT, ResumeToken::PANE]
        ]);
        match (named("resume_rules"), named("resume_rules_omitted")) {
            (Some(rule), _) if rule["rule"]["command"] == command => Trust::On,
            (Some(rule), _) | (None, Some(rule)) => Trust::Other(
                rule["source"]
                    .as_str()
                    .unwrap_or("the config file")
                    .to_owned(),
            ),
            (None, None) => Trust::Missing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_the_one_of_the_protocol_s_example() {
        let token = ResumeToken("dummy-token-replace-me".to_owned());
        let argv = [
            "nvim",
            "-S",
            "/home/user/.local/state/nvim/sessions/8f2c1d.vim",
        ];
        assert_eq!(
            token.sequence(74877, 1_795_543_200, &argv),
            "\x1b]7577;pid=74877:time=1795543200:argv=bnZpbQ==,LVM=,L2hvbWUvdXNlci8ubG9jYWwvc3RhdGUvbnZpbS9zZXNzaW9ucy84ZjJjMWQudmlt:mac=9dbb99bfb856749a87563839d7ce9062818d78cf25909db93f309e0cd3b1909b\x1b\\"
        );
    }

    #[test]
    fn only_the_exact_rule_counts_as_trust() {
        let trust = |rules: Value, omitted: Value| {
            let config = json!({"path": "/c/init.lua", "resume_rules": rules, "resume_rules_omitted": omitted});
            RexConfig::parse(&config.to_string()).unwrap().trust
        };
        let rule = |command: Value| json!([{"name": "claude"}, {"name": "rexomp", "source": "init.lua:3", "rule": {"command": command}}]);
        let ours = rule(json!(["rexomp", ["_restore", "_restore-pane"]]));
        let other = || Trust::Other("init.lua:3".to_owned());
        assert_eq!(trust(ours, json!([])), Trust::On);
        assert_eq!(
            trust(rule(json!(["rexomp", "_restore"])), json!([])),
            other()
        );
        assert_eq!(
            trust(
                json!([]),
                json!([{"name": "rexomp", "source": "init.lua:3"}])
            ),
            other()
        );
        assert_eq!(
            trust(json!([{"name": "claude"}]), json!([])),
            Trust::Missing
        );
        assert_eq!(
            RexConfig::parse(r#"{"path": "/c/init.lua"}"#)
                .unwrap()
                .trust,
            Trust::Unsupported
        );
    }

    #[test]
    fn a_rule_in_a_file_that_stops_before_its_end_is_not_trusted() {
        // What Rex 1.0.1 answers when a later line raises an error.
        let config = json!({
            "path": "/c/init.lua", "settings_incomplete": true, "resume_rules_omitted": [],
            "diagnostics": [{"severity": "error", "source": "init.lua:2", "message": "boom"}],
            "resume_rules": [{"name": "rexomp", "source": "init.lua:1",
                "rule": {"command": ["rexomp", ["_restore", "_restore-pane"]]}}],
        });
        assert_eq!(
            RexConfig::parse(&config.to_string()).unwrap().trust,
            Trust::Broken
        );
    }
}
