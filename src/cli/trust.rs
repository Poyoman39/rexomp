use std::io::{BufRead, IsTerminal, Write};
use std::process::ExitCode;

use rexomp_plugin::builtin::scripts::Trust;
use rexomp_store::paths::Project;

use super::shared::Shared;

pub fn run() -> ExitCode {
    trust().unwrap_or_else(Shared::fail)
}

fn trust() -> Result<ExitCode, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let project =
        Project::discover(&cwd).ok_or("not inside a project: run this in its repository")?;
    let dir = Shared::state_dir()?;
    let trust = Trust::new(&project.root, dir.path());
    let scripts = trust.read_repo();
    let Some(hash) = Trust::digest(&scripts) else {
        println!("rexomp: this repo has no .rexomp/ scripts: nothing to trust");
        return Ok(ExitCode::SUCCESS);
    };
    if trust.is_trusted() {
        println!("rexomp: this repo's .rexomp/ scripts are already trusted");
        return Ok(ExitCode::SUCCESS);
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(
            "`rexomp trust` needs a terminal: run it yourself in a terminal to review this repo's .rexomp/ scripts"
                .to_owned(),
        );
    }
    scripts.iter().for_each(|script| {
        println!(
            "# {}\n{}",
            script.path.display(),
            String::from_utf8_lossy(&script.bytes)
        )
    });
    print!("Trust these scripts? [y/N] ");
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut answer = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut answer)
        .map_err(|e| e.to_string())?;
    if !["y", "yes"].contains(&answer.trim().to_lowercase().as_str()) {
        println!("rexomp: nothing trusted");
        return Ok(ExitCode::SUCCESS);
    }
    dir.create().map_err(|e| e.to_string())?;
    trust.save(&hash).map_err(|e| e.to_string())?;
    println!("rexomp: trusted this repo's .rexomp/ scripts");
    Ok(ExitCode::SUCCESS)
}
