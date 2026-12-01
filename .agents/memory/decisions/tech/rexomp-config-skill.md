# Rexomp Config Skill

Status in rexomp 1.0: the 0.x `plugin/` dir and `rexomp-config` skill are gone; `rx-config` lives in `omp-extension/skills/rx-config/SKILL.md`, and `docs/configuration.md` describes the 1.0 config.

Decided for rexomp: the `rx-config` skill, shipped in the omp launch package to every role (master, worker, ask, setup), replaces `rexomp-config`. Any rexomp agent reads and changes the user's settings when asked, but only through the CLI: `rexomp config show|set|unset|undo` (validated with the loader's own rules, comments and 0.x tables kept, history) and `rexomp project script show|set|rm|test` for the init, init-cleanup and deploy scripts. File tools cannot write rexomp's config dir. A single named change is made by the agent at hand; a broader setup (first run, eclips import, init scripts, detection with `setup detect`) goes to the `/rx-config` pane. The skill states the rules (change only what was asked, global by default, no repo `.rexomp.toml` unless asked, no secrets, say which file changed, never edit omp's config) and lists the commands; the settings reference stays `rexomp config show` and `docs/architecture.md` §12.3, not a copy in the skill. Every slash command and skill rexomp ships is prefixed `rx-` so omp's built-ins never shadow them (omp's `/setup` did).

## Superseded: rexomp 0.x

Still how rexomp 0.x works, with its own `rexomp-config` skill, until the cutover to rexomp.

Decided: Create an omp skill `rexomp-config` that allows agents (director or worktree tabs) to read and modify Rexomp's settings.

### Implementation

The skill lives in `plugin/skills/rexomp-config/SKILL.md` with:
- Frontmatter: name `rexomp-config`, description of when to use it
- Short intro explaining the purpose
- Rules section: guidance on editing (rexomp reads no config from repos, keep TOML valid, don't write secrets, tell user which file changed)

The full configuration documentation is not duplicated in SKILL.md. Instead, `src/plugin.rs` dynamically builds the skill at runtime by concatenating:
1. The SKILL.md file (frontmatter, intro, rules)
2. The relevant sections from `docs/configuration.md` starting at "## The config file" to the end

This keeps the settings reference as a single source of truth in `docs/configuration.md`.

### Configuration reload behavior

Config is loaded once at startup via `config::load()` in main.rs. Changes take effect only when Rexomp restarts or a new worktree tab opens. The preview and work panes refresh data on their intervals but do not reload the config file itself.
