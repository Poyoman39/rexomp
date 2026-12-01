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
    ("skills/rexomp-config/SKILL.md", ""),
];

const EXTENSION_FILES: [(&str, &str); 2] = [
    (
        "package.json",
        include_str!("../plugin/extension/package.json"),
    ),
    ("rexomp.ts", include_str!("../plugin/extension/rexomp.ts")),
];

fn build_rexomp_config_skill() -> String {
    let skill_md = include_str!("../plugin/skills/rexomp-config/SKILL.md");
    let config_docs = include_str!("../docs/configuration.md");
    let config_start = config_docs.find("## The config file").unwrap_or(0);
    let docs_slice = &config_docs[config_start..];
    format!("{skill_md}\n{docs_slice}")
}

fn install(name: &str, files: &[(&str, &str)], exe: &str) -> Result<PathBuf> {
    let root = config::get_xdg_dir("XDG_DATA_HOME", ".local/share")?
        .join("omp-plugin")
        .join(name);
    let rexomp_config_skill = build_rexomp_config_skill();
    files
        .iter()
        .try_for_each(|(file_name, text)| -> Result<()> {
            let path = root.join(file_name);
            fs::create_dir_all(path.parent().ok_or("no plugin directory")?)?;
            let text = if *file_name == "skills/rexomp-config/SKILL.md" {
                rexomp_config_skill.clone()
            } else {
                text.to_string()
            };
            let prompt = file_name
                .strip_prefix("commands/")
                .and_then(|file| file.strip_suffix(".md"))
                .and_then(|command| config::tuning().prompts.get(command));
            let text = prompt.map_or_else(|| text.clone(), |prompt| format!("{text}\n\n{prompt}"));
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
