//! Sessions that survive a restart of the Rex server (§9): `_restore` and `_restore-pane`, which Rex
//! runs in the panes it brings back, and `rexomp rex-trust`, which lets it.

use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, IsTerminal, Write};
use std::os::unix::fs::OpenOptionsExt;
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
use super::side_agent::SideAgentCli;

pub struct RestoreCli;

impl RestoreCli {
    /// `_restore`: reopens the master, the active rexompTab or the side agent this pane belongs to.
    /// The pane of any other stays the shell Rex gave it.
    pub fn agent() -> ExitCode {
        let result = Shared::session().and_then(|session| {
            let ctx = session.ctx()?;
            Self::reopen(&session, &ctx)
        });
        Self::code(result)
    }

    fn code(result: Result<ExitCode, Failure>) -> ExitCode {
        result.unwrap_or_else(|failure| {
            eprintln!("rexomp: not restored: {failure}");
            ExitCode::from(failure.code)
        })
    }

    fn reopen(session: &Session, ctx: &Ctx<'_>) -> Result<ExitCode, Failure> {
        let block = Self::block()?;
        let state = ctx.state()?;
        // A tab always opens in a new pane: a master in a tab's pane started there since.
        if MasterCommand::restored(&state, &block).is_some() {
            return MasterCli::master(session, ctx, Opening::Restore);
        }
        let tab = state
            .rexomp_tabs
            .iter()
            .filter(|tab| tab.status == RexompTabStatus::Active)
            .find(|tab| tab.block.as_ref() == Some(&block));
        let Some(tab) = tab else {
            if state.side_agent_in(&block).is_some() {
                return SideAgentCli::reopen(session, ctx, &block, ModelFlags::default());
            }
            let message = "no master, active rexompTab or other agent belongs to this pane";
            return Err(Failure::new(1, message));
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

    /// `_restore-pane`: reopens the side agent this pane had. What any other showed belonged to an
    /// agent that Rex stopped too, which opens its own again: that pane closes.
    pub fn pane() -> ExitCode {
        let session = Shared::session().ok();
        let ctx = session.as_ref().and_then(|session| session.ctx().ok());
        if let (Some(session), Some(ctx), Ok(block)) = (&session, &ctx, Self::block())
            && ctx
                .state()
                .is_ok_and(|state| state.side_agent_in(&block).is_some())
        {
            let flags = ModelFlags::default();
            return Self::code(SideAgentCli::reopen(session, ctx, &block, flags));
        }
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
        let config = rex.config(None).map_err(|error| error.to_string())?;
        let (path, line) = (config.path.display(), RexConfig::TRUST_LINE);
        let reload = || {
            rex.config_reload().map_err(|error| {
                format!("the line is in {path}, but no running Rex has reloaded it: {error}")
            })
        };
        match &config.trust {
            Trust::On => {
                reload()?;
                println!("rexomp: Rex already restores rexomp's sessions ({path})");
                return Ok(ExitCode::SUCCESS);
            }
            Trust::Unsupported => {
                return Err("this Rex cannot restore programs: update it first".to_owned());
            }
            Trust::Broken => {
                return Err(format!(
                    "{path} stops with an error, so Rex trusts nothing in it: fix it first, `rex config check` says where"
                ));
            }
            Trust::Other(place) => {
                return Err(format!(
                    "{place} already has another `resume.trust.rexomp`: replace it yourself in {path} with\n  {line}"
                ));
            }
            Trust::Missing => {}
        }
        println!(
            "After its server restarts, Rex reopens your masters, your rexompTabs and rexomp's other agents (but the ask ones) on their conversations if this line is in {path}:\n\n  {line}\n\nIt lets Rex run these two rexomp commands by itself, and nothing else.\n"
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
        Self::append(&config.path, |draft| {
            rex.config(Some(draft))
                .is_ok_and(|config| config.trust == Trust::On)
        })?;
        println!("rexomp: added to {path}");
        reload()?;
        println!(
            "rexomp: done. Agents opened by an older rexomp are covered once reopened: `rexomp restart`"
        );
        Ok(ExitCode::SUCCESS)
    }

    /// Appends the rule to the file at `path`, once Rex accepts a draft of the result: the file may
    /// end with a `return`. What the file has is never written again.
    fn append(path: &Path, accepts: impl Fn(&Path) -> bool) -> Result<(), String> {
        let failed = |error: io::Error| format!("{}: {error}", path.display());
        let before = match fs::read(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            read => read.map_err(failed)?,
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
        let gap = match before.as_slice() {
            [] => "",
            [.., b'\n'] => "\n",
            _ => "\n\n",
        };
        let text = format!(
            "{gap}-- Lets Rex reopen rexomp's sessions after its server restarts.\n{}\n",
            RexConfig::TRUST_LINE
        );
        // Beside the file, which may load others next to it; as private as it may be.
        let draft = path.with_file_name(format!("rexomp-draft-{}.lua", std::process::id()));
        let accepted = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&draft)
            .and_then(|mut file| file.write_all(&[before.as_slice(), text.as_bytes()].concat()))
            .map(|()| accepts(&draft));
        let _ = fs::remove_file(&draft);
        if !accepted.map_err(failed)? {
            return Err(format!(
                "Rex does not take the line at the end of {}, so nothing changed: add it yourself where Rex reads it\n  {}",
                path.display(),
                RexConfig::TRUST_LINE
            ));
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(failed)?;
        let length = file.metadata().map_err(failed)?.len();
        file.write_all(text.as_bytes()).map_err(|error| {
            // Half a line would keep Rex from reading the rest.
            let _ = file.set_len(length);
            failed(error)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rexomp_rex::resume::RexConfig;

    use super::RestoreCli;

    #[test]
    fn the_rule_is_added_after_what_the_file_has_only_when_rex_accepts_the_result() {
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
            assert!(RestoreCli::append(&path, |_| false).is_err());
            assert_eq!(fs::read_to_string(&path).ok().as_deref(), before);
            let drafted = std::cell::RefCell::default();
            let accepts = |draft: &std::path::Path| {
                assert_eq!(draft.parent(), path.parent());
                assert_eq!(fs::read_to_string(&path).ok().as_deref(), before);
                drafted.replace(fs::read_to_string(draft).unwrap());
                true
            };
            RestoreCli::append(&path, accepts).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            assert_eq!(text, drafted.take());
            assert!(text.starts_with(start) && text.ends_with(&format!("\n{line}\n")));
            assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        }
    }

    #[test]
    fn what_the_user_saves_while_rex_checks_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("init.lua");
        for accepted in [false, true] {
            fs::write(&path, "x = 1\n").unwrap();
            let saved = |_: &std::path::Path| {
                fs::write(&path, "x = 2\n").unwrap();
                accepted
            };
            assert_eq!(RestoreCli::append(&path, saved).is_ok(), accepted);
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.starts_with("x = 2\n"), "{text}");
            assert_eq!(text.contains(RexConfig::TRUST_LINE), accepted);
        }
    }

    #[test]
    fn a_linked_config_stays_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        let (real, link) = (tmp.path().join("dotfiles.lua"), tmp.path().join("init.lua"));
        fs::write(&real, "x = 1\n").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(RestoreCli::append(&link, |_| false).is_err());
        RestoreCli::append(&link, |_| true).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(
            fs::read_to_string(&real)
                .unwrap()
                .contains(RexConfig::TRUST_LINE)
        );
    }
}
