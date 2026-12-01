# Rexomp Config Skill

Decided: Create an omp skill `rexomp-config` that allows agents (director or worktree tabs) to read and modify Rexomp's settings.

## Implementation

The skill lives in `plugin/skills/rexomp-config/SKILL.md` with:
- Frontmatter: name `rexomp-config`, description of when to use it
- Short intro explaining the purpose
- Rules section: guidance on editing (never create .rexomp.toml in repos without user request, keep TOML valid, don't write secrets, tell user which file changed)

The full configuration documentation is not duplicated in SKILL.md. Instead, `src/plugin.rs` dynamically builds the skill at runtime by concatenating:
1. The SKILL.md file (frontmatter, intro, rules)
2. The relevant sections from `docs/configuration.md` starting at "## The config file" to the end

This keeps the settings reference as a single source of truth in `docs/configuration.md`.

## Configuration reload behavior

Config is loaded once at startup via `config::load()` in main.rs. Changes take effect only when Rexomp restarts or a new worktree tab opens. The preview and work panes refresh data on their intervals but do not reload the config file itself.
