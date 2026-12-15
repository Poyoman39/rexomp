# rexomp

The project memory lives in [`.agents/memory/`](.agents/memory/README.md). Read its README before working on the project.

Update it in the same change whenever a decision is made or changed, a requirement is added or dropped, or an open question is answered: one idea per file, and keep the README layout in sync. Keep it factual and public: no personal information.

## Code

- `src/` is the `rexomp` binary; `crates/` the workspace of [`docs/architecture.md`](docs/architecture.md). Read the architecture before changing it; `tests/dependency_rules.rs` enforces which crate may depend on which.
- Every omp slash command and skill rexomp ships (`omp-extension/`, plugin commands) is named `rx-…` (`/rx-spawn`, `rx-config`), so omp's built-ins never shadow it; check new names against omp's built-ins. `rexomp` CLI subcommands stay unprefixed.
- Polling is high-risk: be wary of anything that runs periodically (dashboard source `every`, background refresh, repeated external commands such as `git`, `gh`, `top`). Before adding any new polling, explore alternatives and optimisations (event-driven, change-detection cache, batching, no overlapping runs, cheaper commands) and measure its cost on a big repo.

## Testing

- Test hook: `REXOMP_TEST_AGENT_CMD='bash --noprofile --norc'` makes rexomp's agent panes (master, rexompTabs, ask) run that command with `sh -c` instead of omp, and child panes inherit it, so layouts, spawn, init and wrap can be exercised without a model. Not a user setting.
- Test a branch before merging: `scripts/install-dev.sh` builds `rexomp` from the checkout and installs it as `~/.local/bin/rexomp`; `--uninstall` removes it. Never run it with your real `HOME` for a scratch test.
