//! `rexomp project script …`: the project scripts in `~/.config/rexomp/projects/<project>/`
//! (§7.5), managed with history by the setup agent; `show` falls back to the repo's `.rexomp/`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::Subcommand;
use rexomp_client::setup::ScriptTrial;
use rexomp_config::scripts::{ProjectScripts, ScriptName};
use rexomp_config::{Loader, Project, Sources};
use rexomp_exec::System;
use rexomp_plugin::builtin::scripts::{DeployContract, ScriptFiles, Side};

/// This project's scripts in your config dir: init, init-cleanup and deploy.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: ProjectCommand,
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Show, change or try this project's init, init-cleanup and deploy scripts.
    Script {
        #[command(subcommand)]
        command: ScriptCommand,
    },
}

#[derive(Subcommand)]
enum ScriptCommand {
    /// Print the script in use, yours or else the repo's (all of them without a name).
    Show { name: Option<ScriptName> },
    /// Write a script from stdin, or `--from <file>`; the previous version is kept.
    Set {
        name: ScriptName,
        #[arg(long)]
        from: Option<PathBuf>,
    },
    /// Remove a script; the previous version is kept.
    Rm { name: ScriptName },
    /// The previous versions of a script, newest first.
    History { name: ScriptName },
    /// Restore the previous version of a script.
    Undo { name: ScriptName },
    /// Try a script now: init in a throwaway worktree of HEAD (removed after unless `--keep`),
    /// deploy in the main checkout with its JSON checked. Only when the user asks.
    Test {
        name: ScriptName,
        #[arg(long)]
        keep: bool,
        /// Stop the script after this many seconds.
        #[arg(long, default_value_t = 600)]
        timeout: u64,
    },
}

struct Here {
    project: Project,
    sources: Sources,
    scripts: ProjectScripts,
}

impl Here {
    fn find() -> Result<Here, String> {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let found = rexomp_store::paths::Project::discover(&cwd)
            .ok_or("not inside a project: run this in its repository")?;
        let project = Project {
            root: found.root,
            name: found.name,
        };
        let sources = Sources::from_process(Some(project.clone())).ok_or("no home directory")?;
        let scripts = ProjectScripts::new(&sources).ok_or("no project")?;
        Ok(Here {
            project,
            sources,
            scripts,
        })
    }
}

pub fn run(args: Args) -> ExitCode {
    let ProjectCommand::Script { command } = args.command;
    match Here::find().and_then(|here| script(&here, command)) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("rexomp: {error}");
            ExitCode::FAILURE
        }
    }
}

fn script(here: &Here, command: ScriptCommand) -> Result<ExitCode, String> {
    match command {
        ScriptCommand::Show { name } => {
            let names = name.map_or_else(|| ScriptName::ALL.to_vec(), |name| vec![name]);
            let files = ScriptFiles::new(here.scripts.dir(), &here.project.root);
            for name in names {
                match files.find(&name.file_name()) {
                    Some(script) => {
                        let text = std::fs::read_to_string(&script.path)
                            .map_err(|e| format!("{}: {e}", script.path.display()))?;
                        let from = if script.side == Side::Repo {
                            " (from the repo)"
                        } else {
                            ""
                        };
                        println!("# {}{from}\n{text}", script.path.display());
                    }
                    None => println!("# {} (none)", here.scripts.file(name).file().display()),
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        ScriptCommand::Set { name, from } => {
            let text = match from {
                Some(path) => std::fs::read_to_string(&path)
                    .map_err(|e| format!("{}: {e}", path.display()))?,
                None => {
                    let mut text = String::new();
                    std::io::stdin()
                        .read_to_string(&mut text)
                        .map_err(|e| e.to_string())?;
                    text
                }
            };
            if text.trim().is_empty() {
                return Err("empty script; use `project script rm` to remove it".to_owned());
            }
            let file = here.scripts.file(name);
            file.write(&text, true).map_err(|e| e.to_string())?;
            println!(
                "wrote {} (previous version kept; `project script undo {}` restores it)",
                file.file().display(),
                name.name()
            );
            Ok(ExitCode::SUCCESS)
        }
        ScriptCommand::Rm { name } => {
            let file = here.scripts.file(name);
            match file.remove().map_err(|e| e.to_string())? {
                true => println!("removed {} (previous version kept)", file.file().display()),
                false => println!("{} does not exist", file.file().display()),
            }
            Ok(ExitCode::SUCCESS)
        }
        ScriptCommand::History { name } => {
            let file = here.scripts.file(name);
            let versions = file.history().map_err(|e| e.to_string())?;
            println!(
                "{}: {} previous version(s), newest first",
                file.file().display(),
                versions.len()
            );
            for version in versions {
                let what = if version.absent { "no file" } else { "file" };
                println!("  {}  {what}  {}", version.at, version.path.display());
            }
            Ok(ExitCode::SUCCESS)
        }
        ScriptCommand::Undo { name } => {
            let file = here.scripts.file(name);
            match file.undo().map_err(|e| e.to_string())? {
                Some(_) => println!("restored the previous {}", file.file().display()),
                None => return Err("nothing to undo".to_owned()),
            }
            Ok(ExitCode::SUCCESS)
        }
        ScriptCommand::Test {
            name,
            keep,
            timeout,
        } => test(here, name, keep, Duration::from_secs(timeout)),
    }
}

fn test(here: &Here, name: ScriptName, keep: bool, deadline: Duration) -> Result<ExitCode, String> {
    let file = here.scripts.file(name);
    let path: &Path = file.file();
    if !path.is_file() {
        return Err(format!("{} does not exist", path.display()));
    }
    let config = Loader::default()
        .load(&here.sources, Duration::from_millis(500))
        .config;
    let trial = ScriptTrial {
        project: &here.project.name,
        root: &here.project.root,
        script: path,
        deadline,
        git_deadline: config.timeouts().git_worktree,
    };
    let mut echo = |line: &str| println!("{line}");
    let result = match name {
        ScriptName::Deploy => trial.deploy(&mut |_| {}),
        _ => trial.init(&System, keep, &mut echo),
    }
    .map_err(|e| e.to_string())?;
    if name == ScriptName::Deploy {
        let problems = DeployContract::check(&result.output);
        if problems.is_empty() && result.code == Some(0) {
            println!("deploy.sh: exit 0, output matches the deploy contract");
            return Ok(ExitCode::SUCCESS);
        }
        println!("{}", result.output.trim_end());
        for problem in &problems {
            println!("deploy.sh: {problem}");
        }
        if !problems.is_empty() {
            return Ok(ExitCode::FAILURE);
        }
    }
    if let Some(kept) = &result.kept {
        println!(
            "kept the trial worktree: {} (remove it with `git worktree remove --force {0}`)",
            kept.display()
        );
    }
    match result.code {
        Some(0) => {
            println!("{}: exit 0", name.file_name());
            Ok(ExitCode::SUCCESS)
        }
        Some(code) => {
            println!("{}: exit {code}", name.file_name());
            Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
        }
        None => {
            println!(
                "{}: stopped after {} s",
                name.file_name(),
                deadline.as_secs()
            );
            Ok(ExitCode::from(124))
        }
    }
}
