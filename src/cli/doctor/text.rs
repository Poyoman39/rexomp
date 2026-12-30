use rexomp_rex::resume::Trust;

use super::{LOG_LINES, PluginState, Report, Terminal, Tool};

impl Report {
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut line = |text: String| {
            out.push_str(&text);
            out.push('\n');
        };
        self.push_versions(&mut line);
        self.push_core(&mut line);
        self.push_plugins(&mut line);
        self.push_log(&mut line);
        self.push_config(&mut line);
        self.push_rex(&mut line);
        self.push_terminal(&mut line);
        self.push_paths(&mut line);
        self.push_verdict(&mut line);
        out
    }

    fn push_versions(&self, line: &mut dyn FnMut(String)) {
        let tool = |tool: &Tool| match (&tool.version, &tool.error) {
            (Some(version), _) => version.clone(),
            (None, Some(error)) => format!("not found: {error}"),
            (None, None) => "unknown".to_owned(),
        };
        line("versions".to_owned());
        line(format!("  rexomp      {}", self.versions.rexomp));
        line(format!("  omp         {}", tool(&self.versions.omp)));
        line(format!("  rex         {}", tool(&self.versions.rex)));
        line(format!(
            "  dinoculus   {}",
            self.versions
                .dinoculus
                .version
                .as_deref()
                .unwrap_or("not installed (optional, for rexomp review)")
        ));
        let install = match (self.update.install, &self.update.receipt_prefix) {
            ("release", _) => "release install".to_owned(),
            ("homebrew", _) => "Homebrew install".to_owned(),
            (_, Some(prefix)) => format!("receipt of another copy ({prefix})"),
            _ => "dev or cargo install (no receipt)".to_owned(),
        };
        let auto = match self.update.off_by {
            None => "auto-update on".to_owned(),
            Some(why) => format!("auto-update off ({why})"),
        };
        line(format!(
            "  install     {install}, {} channel, {auto}",
            self.update.channel
        ));
        if let Some(last) = &self.update.last_check {
            line(format!("  last check  {last}"));
        }
    }

    fn push_core(&self, line: &mut dyn FnMut(String)) {
        line("core".to_owned());
        match &self.core {
            Some(core) => {
                for text in core.lines() {
                    line(format!("  {text}"));
                }
            }
            None => line("  no project here: run it inside a repository".to_owned()),
        }
    }

    fn push_plugins(&self, line: &mut dyn FnMut(String)) {
        line("plugins".to_owned());
        for row in &self.plugins {
            let state = match row.state {
                PluginState::Running => format!("running (pid {})", row.pid.unwrap_or(0)),
                PluginState::Stopped => "stopped".to_owned(),
                PluginState::Crashed => {
                    format!("crashed {}× (restarted with backoff)", row.crashes)
                }
                PluginState::Broken => format!(
                    "broken after {} crashes, disabled until the core restarts",
                    row.crashes
                ),
                PluginState::NotLoaded => "not loaded".to_owned(),
                PluginState::Loaded if row.builtin => "built-in".to_owned(),
                PluginState::Loaded => "loaded (no process)".to_owned(),
                PluginState::Disabled => "disabled".to_owned(),
            };
            let reason = row
                .reason
                .as_deref()
                .map(|reason| format!(": {reason}"))
                .unwrap_or_default();
            line(format!("  {:<15} {state}{reason}", row.name));
            if let Some(stderr) = &row.last_stderr {
                line(format!("  {:<15} last stderr: {stderr}", ""));
            }
        }
    }

    fn push_log(&self, line: &mut dyn FnMut(String)) {
        line(format!(
            "log (last {LOG_LINES} warn/error lines of core.log)"
        ));
        if self.log.is_empty() {
            line("  none".to_owned());
        }
        for text in &self.log {
            line(format!("  {text}"));
        }
    }

    fn push_config(&self, line: &mut dyn FnMut(String)) {
        line("config".to_owned());
        for file in &self.config.files {
            line(format!(
                "  {:<11} {} ({})",
                file.layer,
                file.path.display(),
                file.state
            ));
        }
        for diagnostic in &self.config.diagnostics {
            line(format!("  {diagnostic}"));
        }
        if self.config.ignored > 0 {
            line(format!(
                "  {} rexomp 0.x setting(s) ignored",
                self.config.ignored
            ));
        }
    }

    fn push_rex(&self, line: &mut dyn FnMut(String)) {
        const LEAVES: &str = "leaves empty shells after its server restarts";
        let restores = match &self.rex_trust {
            Some(Trust::On) => "reopens rexomp's agents after its server restarts".to_owned(),
            Some(Trust::Missing) => {
                format!("{LEAVES}: `rexomp rex-trust` lets it reopen the agents")
            }
            Some(Trust::Other(place)) => {
                format!(
                    "may not reopen rexomp's agents after its server restarts: {place} has another `resume.trust.rexomp`, `rexomp rex-trust` says what to put there"
                )
            }
            Some(Trust::Broken) => {
                format!("{LEAVES}: its config stops with an error, `rex config check` says where")
            }
            Some(Trust::Unsupported) => {
                format!("{LEAVES}: this version cannot restore programs, update it")
            }
            None => "did not say whether it reopens rexomp's agents after its server restarts"
                .to_owned(),
        };
        line("rex".to_owned());
        line(format!("  {restores}"));
    }

    fn push_terminal(&self, line: &mut dyn FnMut(String)) {
        line("terminal".to_owned());
        line(match self.terminal {
            Terminal::Ok => "  ok".to_owned(),
            Terminal::Raw => "  raw (no echo or line editing)".to_owned(),
            Terminal::Absent => "  stdin is not a terminal".to_owned(),
        });
        line(
            "  a terminal left broken by a crash (no echo, garbled keys): rexomp doctor --reset-tty"
                .to_owned(),
        );
    }

    fn push_paths(&self, line: &mut dyn FnMut(String)) {
        line("paths".to_owned());
        for (label, path) in [
            ("state", &self.paths.state),
            ("config", &self.paths.config),
            ("core log", &self.paths.core_log),
            ("plugin logs", &self.paths.plugin_logs),
            ("socket", &self.paths.socket),
            ("update log", &self.paths.update_log),
        ] {
            if let Some(path) = path {
                line(format!("  {label:<11} {}", path.display()));
            }
        }
    }

    fn push_verdict(&self, line: &mut dyn FnMut(String)) {
        if self.healthy {
            line("healthy".to_owned());
        } else {
            line(format!("{} problem(s)", self.problems.len()));
            for problem in &self.problems {
                line(format!("  - {problem}"));
            }
        }
    }
}
