//! Sessions that survive a restart of the Rex server (§9): `_restore` and `_restore-pane`, which Rex
//! runs in the panes it brings back, and `rexomp rex-trust`, which lets it.

use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;

use rexomp_client::agent::ModelFlags;
use rexomp_client::lifecycle::master::MasterCommand;
use rexomp_client::lifecycle::{Ctx, Failure};
use rexomp_core::session::Session;
use rexomp_domain::ports::Rex;
use rexomp_domain::state::RexompTabStatus;
use rexomp_rex::RexCli;
use rexomp_rex::resume::{RexConfig, Trust};

use super::lifecycle::run_rexomp_tab;
use super::master::{MasterCli, Opening};
use super::shared::Shared;

pub struct RestoreCli;

impl RestoreCli {
    /// `_restore`: reopens the master or the active rexompTab this pane belongs to. The pane of any
    /// other stays the shell Rex gave it.
    pub fn agent() -> ExitCode {
        let result = Shared::session().and_then(|session| {
            let ctx = session.ctx()?;
            Self::reopen(&session, &ctx)
        });
        result.unwrap_or_else(|failure| {
            eprintln!("rexomp: not restored: {failure}");
            ExitCode::from(failure.code)
        })
    }

    fn reopen(session: &Session, ctx: &Ctx<'_>) -> Result<ExitCode, Failure> {
        let block = Self::block()?;
        let state = ctx.state()?;
        let tab = state
            .rexomp_tabs
            .iter()
            .filter(|tab| tab.status == RexompTabStatus::Active)
            .find(|tab| tab.block.as_ref() == Some(&block));
        let Some(tab) = tab else {
            MasterCommand::restored(&state, &block).ok_or_else(|| {
                Failure::new(1, "no master or active rexompTab belongs to this pane")
            })?;
            return MasterCli::master(session, ctx, Opening::Restore);
        };
        let place = ctx.rex.block_inspect(&block)?;
        let flags = ModelFlags {
            model: tab.model.as_deref(),
            effort: tab.effort.as_deref(),
        };
        let code = run_rexomp_tab(session, ctx, &tab.slug, flags, true, Some(&place))?;
        // Its tab closes when the agent is quit, as the one it was spawned in; an agent that failed
        // leaves its error to read.
        if code == ExitCode::SUCCESS {
            ctx.rex.block_close(&block)?;
        }
        Ok(code)
    }

    /// `_restore-pane`: what the pane showed belonged to an agent that Rex stopped too. The agent
    /// opens its own again.
    pub fn pane() -> ExitCode {
        let closed = Self::block().and_then(|block| {
            RexCli::new(RexCli::DEADLINE)
                .block_close(&block)
                .map_err(Failure::from)
        });
        closed.map_or_else(Shared::fail, |()| ExitCode::SUCCESS)
    }

    fn block() -> Result<String, Failure> {
        std::env::var("REX_BLOCK").map_err(|_| Failure::new(1, "this is not a Rex pane"))
    }

    /// `rexomp rex-trust`: adds rexomp's trust rule to the user's Rex config, once they agree.
    pub fn trust() -> ExitCode {
        Self::add_rule(&RexCli::new(RexCli::DEADLINE)).unwrap_or_else(Shared::fail)
    }

    fn add_rule(rex: &RexCli) -> Result<ExitCode, String> {
        let config = rex.config().map_err(|error| error.to_string())?;
        let (path, line) = (config.path.display(), RexConfig::TRUST_LINE);
        match &config.trust {
            Trust::On => {
                println!("rexomp: Rex already restores rexomp's sessions ({path})");
                return Ok(ExitCode::SUCCESS);
            }
            Trust::Unsupported => {
                return Err("this Rex cannot restore programs: update it first".to_owned());
            }
            Trust::Other(place) => {
                return Err(format!(
                    "{place} already has another `resume.trust.rexomp`: replace it yourself in {path} with\n  {line}"
                ));
            }
            Trust::Missing => {}
        }
        println!(
            "After its server restarts, Rex reopens your masters and rexompTabs on their conversations if this line is in {path}:\n\n  {line}\n\nIt lets Rex run these two rexomp commands by itself, and nothing else.\n"
        );
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err(
                "`rexomp rex-trust` asks before it adds the line: run it yourself in a terminal"
                    .to_owned(),
            );
        }
        print!("Add it? [y/N] ");
        io::stdout().flush().map_err(|error| error.to_string())?;
        let mut answer = String::new();
        io::stdin()
            .lock()
            .read_line(&mut answer)
            .map_err(|error| error.to_string())?;
        if !["y", "yes"].contains(&answer.trim().to_lowercase().as_str()) {
            println!("rexomp: nothing changed");
            return Ok(ExitCode::SUCCESS);
        }
        let is_on = || rex.config().is_ok_and(|config| config.trust == Trust::On);
        Self::append(&config.path, is_on)?;
        println!("rexomp: added to {path}");
        rex.config_reload().map_err(|error| {
            format!("Rex did not reload it: run `rex config reload` yourself ({error})")
        })?;
        println!(
            "rexomp: done. Agents opened by an older rexomp are covered once reopened: `rexomp restart`"
        );
        Ok(ExitCode::SUCCESS)
    }

    /// Appends the rule to the file at `path`, a link staying one, and takes it back unless Rex
    /// then reads it: the file may have an error, or end with a `return`.
    fn append(path: &Path, is_on: impl Fn() -> bool) -> Result<(), String> {
        let failed = |error: io::Error| format!("{}: {error}", path.display());
        let before = match fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(failed(error)),
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
        let gap = match before.as_deref() {
            None | Some([]) => "",
            Some([.., b'\n']) => "\n",
            Some(_) => "\n\n",
        };
        let text = format!(
            "{gap}-- Lets Rex reopen rexomp's sessions after its server restarts.\n{}\n",
            RexConfig::TRUST_LINE
        );
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .map_err(failed)?;
        if is_on() {
            return Ok(());
        }
        match before {
            Some(bytes) => fs::write(path, bytes),
            None => fs::remove_file(path),
        }
        .map_err(failed)?;
        Err(format!(
            "Rex does not take the line at the end of {}, so it is as before: see `rex config check`, then add the line yourself",
            path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rexomp_rex::resume::RexConfig;

    use super::RestoreCli;

    #[test]
    fn the_rule_is_added_after_what_the_file_has_and_taken_back_when_rex_refuses_it() {
        let tmp = tempfile::tempdir().unwrap();
        let line = RexConfig::TRUST_LINE;
        for (before, start) in [
            (None, "-- Lets"),
            (Some("x = 1"), "x = 1\n\n-- Lets"),
            (Some("x = 1\n"), "x = 1\n\n-- Lets"),
        ] {
            let path = tmp.path().join("rex/init.lua");
            let _ = fs::remove_file(&path);
            if let Some(text) = before {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, text).unwrap();
            }
            assert!(RestoreCli::append(&path, || false).is_err());
            assert_eq!(fs::read_to_string(&path).ok().as_deref(), before);
            RestoreCli::append(&path, || true).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.starts_with(start) && text.ends_with(&format!("\n{line}\n")));
        }
    }

    #[test]
    fn a_linked_config_stays_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        let (real, link) = (tmp.path().join("dotfiles.lua"), tmp.path().join("init.lua"));
        fs::write(&real, "x = 1\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(RestoreCli::append(&link, || false).is_err());
        RestoreCli::append(&link, || true).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(
            fs::read_to_string(&real)
                .unwrap()
                .contains(RexConfig::TRUST_LINE)
        );
    }
}
