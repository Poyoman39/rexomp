//! rexomp 0.x command lines (§20.3). rexomp 0.16's updater installs 1.0 and re-runs the same
//! argv, and 0.x agents and panes may still call them: each runs its 1.0 equivalent, or prints
//! one line saying what replaces it. Never a usage dump.

use std::ffi::OsString;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Legacy {
    /// Not a 0.x-only command line, or one with a 1.0 equivalent: parse this argv.
    Run(Vec<OsString>, Option<&'static str>),
    /// Gone in 1.0: this line says what replaces it.
    Gone(&'static str),
}

impl Legacy {
    pub fn translate(argv: Vec<OsString>) -> Legacy {
        let word = |i: usize| argv.get(i).and_then(|arg| arg.to_str());
        let gone = match (word(1), word(2)) {
            (Some("preview"), _) => {
                "`rexomp preview` is gone in rexomp 1.0: the dashboard opens beside the master when you run `rexomp`."
            }
            (Some("worktree"), _) => {
                "`rexomp worktree` is gone in rexomp 1.0: the master starts workers with `/rx-spawn` (`rexomp spawn`); `rexomp ls` lists them, `rexomp respawn` reopens them and `/rx-wrap` (`rexomp wrap`) finishes them."
            }
            (Some("report"), _) => {
                "`rexomp report` is gone in rexomp 1.0: workers report to the master's inbox themselves (`rexomp wrap` pings it)."
            }
            (Some("status"), _) => {
                "`rexomp status` is gone in rexomp 1.0: each worker tab shows its Work pane (`ui.work_band`); `rexomp ls` lists the workers."
            }
            (Some("clean"), _) => {
                "`rexomp clean` is gone in rexomp 1.0: rexomp tracks worker tabs itself; `rexomp ls` shows a closed tab and `rexomp respawn` reopens it."
            }
            (Some("ticket"), _) => {
                "`rexomp ticket` is gone in rexomp 1.0: Notion tickets are not part of rexomp 1.0."
            }
            (Some("setup"), Some("slack")) => {
                "`rexomp setup slack` is gone in rexomp 1.0: Slack is not part of rexomp 1.0; `rexomp setup` sets up the rest."
            }
            (Some("project"), Some("start" | "open")) => {
                "`rexomp project start|open` is gone in rexomp 1.0: the project's `init` script starts it beside each worker (`rexomp project script`), and `rexomp init-wait` waits for it."
            }
            (Some("loading-demo" | "eclips-demo"), _) => {
                "This rexomp 0.x demo is gone in rexomp 1.0."
            }
            (Some("doctor"), _) => {
                return Self::rename(
                    &argv,
                    &["core", "status"],
                    "`rexomp doctor` is now `rexomp core status`.",
                );
            }
            (Some("repair"), _) => {
                return Self::rename(
                    &argv,
                    &[],
                    "`rexomp repair` is now plain `rexomp`: it shows the master, or starts one in this pane.",
                );
            }
            _ => return Legacy::Run(argv, None),
        };
        Legacy::Gone(gone)
    }

    fn rename(argv: &[OsString], to: &[&str], hint: &'static str) -> Legacy {
        let mut args: Vec<OsString> = argv.iter().take(1).cloned().collect();
        args.extend(to.iter().map(OsString::from));
        Legacy::Run(args, Some(hint))
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::{Cli, Command};

    fn argv(line: &str) -> Vec<OsString> {
        std::iter::once("rexomp")
            .chain(line.split_whitespace())
            .map(OsString::from)
            .collect()
    }

    fn parsed(line: &str) -> Cli {
        let Legacy::Run(args, _) = Legacy::translate(argv(line)) else {
            panic!("{line}: gone");
        };
        Cli::try_parse_from(args).unwrap_or_else(|error| panic!("{line}: {error}"))
    }

    fn gone(line: &str) -> &'static str {
        match Legacy::translate(argv(line)) {
            Legacy::Gone(message) => message,
            Legacy::Run(args, _) => panic!("{line} runs {args:?}"),
        }
    }

    /// Every 0.16 command line (src/main.rs at v0.16.0).
    #[test]
    fn bare_and_repair_launch() {
        assert!(parsed("").command.is_none());
        assert!(parsed("repair").command.is_none());
    }

    #[test]
    fn preview_is_gone() {
        assert!(gone("preview").contains("dashboard"));
    }

    #[test]
    fn worktree_is_gone() {
        let line = gone("worktree new feat-x --task fix --ticket url --yes --prepare");
        assert!(line.contains("rexomp spawn"));
    }

    #[test]
    fn report_is_gone() {
        assert!(gone("report").contains("inbox"));
    }

    #[test]
    fn setup_runs_and_setup_slack_is_gone() {
        assert!(matches!(
            parsed("setup").command,
            Some(Command::Lifecycle(
                crate::cli::lifecycle::LifecycleCommand::Setup { .. }
            ))
        ));
        assert!(gone("setup slack").contains("Slack"));
    }

    #[test]
    fn status_is_gone() {
        assert!(gone("status").contains("Work pane"));
    }

    #[test]
    fn doctor_is_core_status() {
        assert!(matches!(parsed("doctor").command, Some(Command::Core(_))));
        let Legacy::Run(args, Some(_)) = Legacy::translate(argv("doctor")) else {
            panic!("no hint");
        };
        assert_eq!(args, argv("core status"));
    }

    #[test]
    fn clean_is_gone() {
        assert!(gone("clean").contains("respawn"));
    }

    #[test]
    fn update_and_upgrade_update() {
        for line in ["update", "upgrade"] {
            assert!(
                matches!(parsed(line).command, Some(Command::Update(_))),
                "{line}"
            );
        }
    }

    #[test]
    fn ticket_is_gone() {
        for line in [
            "ticket show",
            "ticket set Status Done --yes",
            "ticket finish",
            "ticket comment hi",
        ] {
            assert!(gone(line).contains("Notion"), "{line}");
        }
    }

    #[test]
    fn project_start_and_open_are_gone_and_project_script_runs() {
        for line in ["project start", "project open"] {
            assert!(gone(line).contains("init"), "{line}");
        }
        assert!(matches!(
            parsed("project script show init").command,
            Some(Command::Project(_))
        ));
    }

    #[test]
    fn view_runs() {
        assert!(matches!(
            parsed("view /tmp/session.jsonl").command,
            Some(Command::Panes(_))
        ));
    }

    #[test]
    fn hidden_demos_are_gone() {
        gone("loading-demo");
        gone("eclips-demo");
    }

    #[test]
    fn whats_new_runs() {
        assert!(matches!(
            parsed("whats-new").command,
            Some(Command::WhatsNew)
        ));
    }
}
