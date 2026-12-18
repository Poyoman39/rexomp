//! `rexomp update`, `rexomp whats-new` and the launch hook (§20.3, §19). The policy lives in
//! `rexomp_domain::update` and `rexomp_client::updates`; this is the only place that wires the
//! real updater: axoupdater and the dist install receipt.

use std::ffi::OsStr;
use std::io::{self, IsTerminal};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use axoupdater::{AxoUpdater, AxoupdateError, UpdateRequest};
use rexomp_client::lifecycle::agent_pane::AgentPane;
use rexomp_client::lifecycle::restart::RestartCommand;
use rexomp_client::lifecycle::{Console, Ctx, Failure};
use rexomp_client::updates::{self, AutoUpdate, LaunchEnv, Launched, UpdateFiles, UpdateLock};
use rexomp_config::{Config, SetupProgress, Sources};
use rexomp_domain::ports::{PortError, PortResult};
use rexomp_domain::update::{
    Channel, Outcome, Receipt, SelfUpdate, Updater, Version, parse_version,
};
use rexomp_exec::Detached;
use rexomp_tui::onboarding::{self, Feature};

use super::lifecycle::Terminal;
use super::shared::Shared;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `rexomp update`: update now, in the foreground.
#[derive(clap::Args)]
pub struct Args {
    /// The detached check a launch starts: output to the update log, always exits 0.
    #[arg(long, hide = true)]
    background: bool,
}

#[derive(clap::Args)]
pub struct RestartArgs {
    #[arg(long, help = "Restart without waiting for working agents to finish.")]
    now: bool,
    #[arg(long, hide = true)]
    background: bool,
}

/// axoupdater behind the `Updater` port.
struct Axo {
    inner: AxoUpdater,
    output: bool,
}

impl Axo {
    fn new(output: bool) -> Axo {
        Axo {
            inner: AxoUpdater::new_for("rexomp"),
            output,
        }
    }

    fn fail(error: impl std::fmt::Display) -> PortError {
        PortError::Unavailable {
            cmd: "update".to_owned(),
            reason: error.to_string(),
        }
    }

    fn block_on<T>(future: impl Future<Output = T>) -> PortResult<T> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(Self::fail)?;
        Ok(runtime.block_on(future))
    }
}

impl Updater for Axo {
    fn receipt(&mut self) -> Receipt {
        let homebrew = std::env::current_exe()
            .and_then(std::fs::canonicalize)
            .is_ok_and(|exe| exe.to_string_lossy().contains("/Cellar/rexomp/"));
        if homebrew {
            return Receipt::Homebrew;
        }
        match self.inner.load_receipt() {
            Ok(_) => {}
            Err(AxoupdateError::NoReceipt { .. }) => return Receipt::Missing,
            Err(error) => {
                return Receipt::Other {
                    prefix: format!("an unreadable receipt ({error})"),
                };
            }
        }
        match self.inner.check_receipt_is_for_this_executable() {
            Ok(true) => Receipt::Ours,
            _ => Receipt::Other {
                prefix: self
                    .inner
                    .install_prefix_root()
                    .map_or_else(|_| "another install".to_owned(), |p| p.to_string()),
            },
        }
    }

    fn latest(&mut self, channel: Channel) -> PortResult<Option<Version>> {
        self.inner.configure_version_specifier(match channel {
            Channel::Stable => UpdateRequest::Latest,
            Channel::Prerelease => UpdateRequest::LatestMaybePrerelease,
        });
        let found = Self::block_on(self.inner.query_new_version())?.map_err(Self::fail)?;
        Ok(found.and_then(|version| parse_version(&version.to_string())))
    }

    fn install(&mut self, version: &Version) -> PortResult<()> {
        self.inner
            .configure_version_specifier(UpdateRequest::SpecificVersion(version.to_string()));
        if self.output {
            self.inner.enable_installer_output();
        } else {
            self.inner.disable_installer_output();
        }
        Self::block_on(self.inner.run())?.map_err(Self::fail)?;
        Ok(())
    }
}

pub struct UpdateCli;

impl UpdateCli {
    pub fn run(args: Args) -> ExitCode {
        if args.background {
            Self::background();
            return ExitCode::SUCCESS;
        }
        let running = updates::running();
        println!("rexomp {running} — {}", env!("REXOMP_RELEASE_NAME"));
        let exe = std::env::current_exe();
        let outcome = SelfUpdate::run(&mut Axo::new(true), &running);
        let code = Self::report_outcome(&outcome, &running);
        if let Ok(Outcome::Updated { .. }) = outcome {
            Self::print_new_version(exe);
        }
        code
    }

    fn print_new_version(exe: io::Result<std::path::PathBuf>) {
        if let Err(error) =
            exe.and_then(|exe| std::process::Command::new(exe).arg("--version").status())
        {
            eprintln!("rexomp: could not run the new version: {error}");
        }
    }

    fn report_outcome(outcome: &PortResult<Outcome>, running: &Version) -> ExitCode {
        match outcome {
            Ok(Outcome::UpToDate { .. }) => {
                println!("rexomp {running} is up to date.");
                ExitCode::SUCCESS
            }
            Ok(Outcome::Updated { from, to }) => {
                println!(
                    "Updated {from} → {to}. The new version runs from the next launch, with what's new."
                );
                ExitCode::SUCCESS
            }
            Ok(Outcome::NoReceipt) => Self::reinstall(
                "No install receipt was found (a cargo or dev install), so rexomp cannot update itself.",
                running,
            ),
            Ok(Outcome::OtherReceipt { prefix }) => Self::reinstall(
                &format!(
                    "The install receipt points to {prefix}, not this binary, so rexomp cannot update itself."
                ),
                running,
            ),
            Ok(Outcome::Homebrew) => {
                println!(
                    "rexomp was installed with Homebrew. Update it with:\n  brew upgrade poyoman39/tap/rexomp"
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("rexomp: update failed: {error}");
                ExitCode::FAILURE
            }
        }
    }

    pub fn restart(args: RestartArgs) -> ExitCode {
        if args.background {
            return match Self::restart_detached(args.now) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => Shared::fail(error.message),
            };
        }
        let dir = match Shared::state_dir() {
            Ok(dir) => dir,
            Err(error) => return Shared::fail(error),
        };
        match (RestartCommand::get_waiting(&dir), args.now) {
            (Some(_), true) => match RestartCommand::request_now(&dir) {
                Ok(()) => {
                    println!("Restarting rexomp now");
                    ExitCode::SUCCESS
                }
                Err(error) => Shared::fail(error),
            },
            (Some(count), false) => {
                println!(
                    "A restart already waits for {count} rexomps to finish: `rexomp restart --now` restarts anyway"
                );
                ExitCode::SUCCESS
            }
            (None, now) => {
                let log = dir.logs().join("restart.log");
                let started = dir
                    .create()
                    .map_err(|error| error.to_string())
                    .and_then(|()| {
                        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
                        let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
                        let args = ["restart", "--background"]
                            .into_iter()
                            .chain(now.then_some("--now"));
                        Detached::spawn(&exe, args, &[("REX_BLOCK", OsStr::new(""))], &cwd, &log)
                            .map_err(|error| error.to_string())
                    });
                match started {
                    Ok(_) => {
                        println!("Restarting rexomp: the log is in {}", log.display());
                        ExitCode::SUCCESS
                    }
                    Err(error) => Shared::fail(error),
                }
            }
        }
    }

    fn restart_detached(now: bool) -> Result<(), Failure> {
        let running = updates::running();
        println!("rexomp {running}: restart");
        let outcome = SelfUpdate::run(&mut Axo::new(true), &running);
        Self::report_outcome(&outcome, &running);
        if outcome.is_err() {
            return Err(Failure::new(1, "not restarting: the update failed"));
        }
        let session = Shared::session()?;
        let ctx = session.ctx()?;
        let console = &mut Terminal;
        if !now {
            RestartCommand::wait(&ctx, console)?;
        }
        let closed = RestartCommand::close(&ctx, RestartCommand::get_targets(&ctx)?);
        super::core::stop(&session.dir);
        RestartCommand::reopen(&ctx, &closed, console);
        console.out(&Shared::nudge_core(&session.dir));
        Ok(())
    }

    fn reinstall(reason: &str, running: &Version) -> ExitCode {
        println!(
            "{reason}\nReinstall with the official installer:\n  {}",
            SelfUpdate::install_line(running)
        );
        ExitCode::FAILURE
    }

    /// `update --background`: never prompts, logs to the update log, gives up at the deadline.
    /// One at a time: a second one, started by a concurrent launch, leaves at once.
    fn background() {
        let started = jiff::Timestamp::now();
        let Some(files) = UpdateFiles::from_env() else {
            return;
        };
        let _lock = match UpdateLock::acquire(&files) {
            Ok(Some(lock)) => lock,
            Ok(None) => return,
            Err(error) => {
                println!("[{started}] update lock: {error}");
                return;
            }
        };
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(SelfUpdate::BACKGROUND_DEADLINE_MS));
            println!(
                "[{started}] gave up after {} s",
                SelfUpdate::BACKGROUND_DEADLINE_MS / 1000
            );
            std::process::exit(0);
        });
        let running = updates::running();
        let line = match SelfUpdate::run(&mut Axo::new(false), &running) {
            Ok(Outcome::UpToDate { latest }) => {
                if let Some(version) = &latest {
                    let _ = files.write_latest(version);
                }
                format!(
                    "{running} is up to date (latest: {})",
                    latest.map_or_else(|| "none".to_owned(), |v| v.to_string())
                )
            }
            Ok(Outcome::Updated { from, to }) => {
                let _ = files.write_latest(&to);
                format!("updated {from} → {to}; it runs from the next launch")
            }
            Ok(Outcome::NoReceipt) => "no install receipt: not updating".to_owned(),
            Ok(Outcome::OtherReceipt { prefix }) => {
                format!("the receipt points to {prefix}: not updating")
            }
            Ok(Outcome::Homebrew) => "installed with Homebrew: not updating".to_owned(),
            Err(error) => format!("update failed: {error}"),
        };
        println!("[{started}] {line}");
    }

    /// The install receipt as it stands for this binary (a local file, no network).
    pub fn receipt() -> Receipt {
        Axo::new(false).receipt()
    }

    /// At every interactive launch (`rexomp`, `rexomp master`, `rexomp resume`): starts the
    /// detached check (unless one runs or a launch checked less than a day ago) and returns a
    /// warning to show once. Never waits on the network, never fails the launch.
    pub fn at_launch(config: &Config) -> Option<String> {
        let files = UpdateFiles::from_env()?;
        let var = |key| std::env::var_os(key).filter(|value| !value.is_empty());
        let env = LaunchEnv {
            interactive: io::stdin().is_terminal() && var("REXOMP_ROLE").is_none(),
            auto: config.auto_update(),
            no_update_env: var("REXOMP_NO_UPDATE").is_some_and(|value| value != "0"),
        };
        let mut start = |files: &UpdateFiles| -> io::Result<()> {
            let exe = std::env::current_exe()?;
            Detached::spawn(
                &exe,
                ["update", "--background"],
                &[],
                &files.dir(),
                &files.log(),
            )
            .map(|_| ())
        };
        let now = u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap_or(0);
        match AutoUpdate::at_launch(&files, &mut Axo::new(false), env, now, &mut start) {
            Launched::Warning(line) => Some(line),
            Launched::Checking
            | Launched::Skipped(_)
            | Launched::Recent
            | Launched::NotStarted(_) => None,
        }
    }

    /// The master's one-line notices: a receipt warning, then what's new (§19's `setup.new`).
    pub fn notices(config: &Config, config_home: &Path) -> Vec<String> {
        let news = match SetupProgress::load(config_home).seen.as_deref() {
            None => Some(format!(
                "Welcome to rexomp {VERSION}: it runs on defaults. `rexomp onboard --pane` goes through the settings, dashboard templates and theme."
            )),
            Some(seen) => Some(Self::new_features(seen).len())
                .filter(|count| *count > 0)
                .map(|count| format!(
                    "rexomp {VERSION}: {count} new since {seen}. n in the dashboard's Overview opens what's new (o goes through them, x dismisses)."
                )),
        };
        Self::at_launch(config).into_iter().chain(news).collect()
    }

    fn new_features(seen: &str) -> Vec<Feature> {
        onboarding::get_new_features(seen, VERSION, &super::onboard::get_key_pairs())
    }

    /// `rexomp whats-new`: what is new since the last version gone through, for a terminal. It
    /// marks nothing: `x` in the panel or `rexomp onboard --dismiss` does.
    pub fn whats_new(pane: bool) -> ExitCode {
        if pane {
            return Shared::session()
                .and_then(|session| Self::open_pane(&session.ctx()?, &mut Terminal))
                .unwrap_or_else(|error| {
                    eprintln!("rexomp: {}", error.message);
                    ExitCode::from(error.code)
                });
        }
        let Some(sources) = Sources::from_process(None) else {
            eprintln!("rexomp: no home directory");
            return ExitCode::FAILURE;
        };
        let seen = SetupProgress::load(&sources.config_home).seen;
        let features = seen.as_deref().map(Self::new_features).unwrap_or_default();
        println!("{}", Self::whats_new_text(seen.as_deref(), &features));
        ExitCode::SUCCESS
    }

    fn open_pane(ctx: &Ctx<'_>, console: &mut dyn Console) -> Result<ExitCode, Failure> {
        let block = Shared::get_anchor_block(ctx)?;
        let argv = [
            format!("REXOMP_ANCHOR_BLOCK={block}"),
            ctx.env.bin.display().to_string(),
            "dashboard".to_owned(),
            "run".to_owned(),
            "--view".to_owned(),
            "whats_new".to_owned(),
        ];
        let pane = AgentPane::open_pane(
            ctx,
            &block,
            "onboarding",
            "what's new",
            "whats_new",
            "What's new",
            argv,
        )?;
        ctx.rex
            .block_zoom(&pane)
            .map_err(|e| Failure::new(1, e.to_string()))?;
        console.out("What's new opened beside the master");
        Ok(ExitCode::SUCCESS)
    }

    fn whats_new_text(seen: Option<&str>, features: &[Feature]) -> String {
        let Some(seen) = seen else {
            return format!(
                "rexomp {VERSION}: `rexomp onboard` goes through the settings, dashboard templates and theme."
            );
        };
        if features.is_empty() {
            return format!("Nothing new in rexomp {VERSION} since {seen}.");
        }
        let mut text = format!("# What's new in rexomp {VERSION} since {seen}\n");
        for feature in features {
            text.push_str(&format!(
                "\n- {} `{}` (since {}): {}",
                feature.kind, feature.name, feature.since, feature.description
            ));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use rexomp_tui::onboarding::Feature;

    use super::UpdateCli;

    fn feature(kind: &'static str, name: &str) -> Feature {
        Feature {
            kind,
            name: name.to_owned(),
            since: "1.0.0-rc.1".to_owned(),
            description: "d".to_owned(),
        }
    }

    #[test]
    fn whats_new_lists_the_new_settings_and_templates() {
        let text = UpdateCli::whats_new_text(
            Some("1.0.0-rc.1"),
            &[
                feature("setting", "update.auto"),
                feature("template", "worktrees"),
            ],
        );
        assert!(text.contains("since 1.0.0-rc.1"));
        assert!(text.contains("- setting `update.auto` (since 1.0.0-rc.1): d"));
        assert!(text.contains("- template `worktrees` (since 1.0.0-rc.1): d"));
        assert!(UpdateCli::whats_new_text(Some("1.0.0-rc.1"), &[]).starts_with("Nothing new"));
        assert!(UpdateCli::whats_new_text(None, &[]).contains("rexomp onboard"));
    }
}
