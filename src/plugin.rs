use crate::{Result, config, persona};
use std::env;
use std::fs;
use std::path::PathBuf;

const FILES: [(&str, &str); 6] = [
    (
        "commands/new-worktree.md",
        include_str!("../plugin/commands/new-worktree.md"),
    ),
    (
        "commands/finish.md",
        include_str!("../plugin/commands/finish.md"),
    ),
    (
        "commands/project-start.md",
        include_str!("../plugin/commands/project-start.md"),
    ),
    (
        "commands/project-open.md",
        include_str!("../plugin/commands/project-open.md"),
    ),
    (
        "skills/rexomp/SKILL.md",
        include_str!("../plugin/skills/rexomp/SKILL.md"),
    ),
    (
        "skills/rexomp-config/SKILL.md",
        include_str!("../plugin/skills/rexomp-config/SKILL.md"),
    ),
];

const EXTENSION_FILES: [(&str, &str); 2] = [
    (
        "package.json",
        include_str!("../plugin/extension/package.json"),
    ),
    ("rexomp.ts", include_str!("../plugin/extension/rexomp.ts")),
];

fn install(name: &str, files: &[(&str, &str)], exe: &str) -> Result<PathBuf> {
    let root = config::get_xdg_dir("XDG_DATA_HOME", ".local/share")?
        .join("omp-plugin")
        .join(name);
    files.iter().try_for_each(|(name, text)| -> Result<()> {
        let path = root.join(name);
        fs::create_dir_all(path.parent().ok_or("no plugin directory")?)?;
        let prompt = name
            .strip_prefix("commands/")
            .and_then(|file| file.strip_suffix(".md"))
            .and_then(|command| config::tuning().prompts.get(command));
        let text = prompt.map_or_else(|| text.to_string(), |prompt| format!("{text}\n\n{prompt}"));
        let text = text.replace("{{rexomp}}", exe).replace(
            "{{subagent_pane_percent}}",
            &config::tuning().work.subagent_pane_percent.to_string(),
        );
        fs::write(&path, text).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(())
    })?;
    Ok(root)
}

pub fn omp(system: &str, prompt: Option<&str>) -> Result<Vec<String>> {
    let exe = env::current_exe()?.to_string_lossy().into_owned();
    Ok([
        "omp".to_owned(),
        "--plugin-dir".to_owned(),
        install("rexomp", &FILES, &exe)?
            .to_string_lossy()
            .into_owned(),
        "-e".to_owned(),
        install("rexomp-extension", &EXTENSION_FILES, &exe)?
            .to_string_lossy()
            .into_owned(),
        "--append-system-prompt".to_owned(),
        persona::text().map_or_else(
            || system.to_owned(),
            |persona| format!("{system}\n\n{persona}"),
        ),
    ]
    .into_iter()
    .chain(prompt.map(str::to_owned))
    .collect())
}
