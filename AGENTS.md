# rexomp

The project memory lives in [`.agents/memory/`](.agents/memory/README.md). Read its README before working on the project.

Update it in the same change whenever a decision is made or changed, a requirement is added or dropped, or an open question is answered: one idea per file, and keep the README layout in sync. Keep it factual and public: no personal information.

## Code

- `src/` is rexomp 0.x, which keeps shipping until the cutover.
- `crates/` is the workspace of the next architecture, [`docs/architecture.md`](docs/architecture.md), built as `rexomp-next`. Read the architecture before changing it; `crates/rexomp/tests/dependency_rules.rs` enforces which crate may depend on which.
- Every omp slash command and skill rexomp-next ships (`omp-extension/`, plugin commands) is named `rx-…` (`/rx-spawn`, `rx-config`), so omp's built-ins never shadow it; check new names against omp's built-ins. `rexomp-next` CLI subcommands stay unprefixed.

## Testing

- Test hook: `REXOMP_TEST_AGENT_CMD='bash --noprofile --norc'` makes rexomp-next's agent panes (master, workers, ask) run that command with `sh -c` instead of omp, and child panes inherit it, so layouts, spawn, init and wrap can be exercised without a model. Not a user setting.
- Test a branch before merging: `scripts/install-next.sh` builds `rexomp-next` from the checkout and installs it as `~/.local/bin/rexomp-next` (files under `~/.local/share/rexomp-next/`); `--uninstall` removes only those.
