# Usage panel

Decided: the default `[panels.usage]` shows quota usage for every provider connected to omp, not only Anthropic. Its source switched from `plugin:usage/claude` (`omp usage --json -p anthropic`) to `plugin:usage/all` (`omp usage --json`), and its title from `³ claude` to `³ usage`.

- Why: users connect several providers to omp (Anthropic, OpenAI Codex, Google, GitHub Copilot, …); an Anthropic-only panel hid the other quotas, which omp's own `/usage` view already shows.
- Refresh: same 10 min schedule and 20 s deadline as before, in one `omp usage --json` call that reuses omp's 5 min usage cache. No extra polling per provider.
- Layout, inspired by omp's `/usage`: one card per provider account, laid out in 1, 2 or 3 columns depending on the panel width (minimum card width 24, gap 2). A card header shows a status icon (✓ ok, ⚠ warning, ✗ error) for its worst limit and the provider name; each limit shows its label from omp, a bar, the used percentage and a compact reset countdown.
- Percentages are used, not remaining, as in the previous Claude panel.
- An account subtitle (redacted email prefix and plan) appears only when a provider has more than one account, so a single-account setup stays compact. Providers without limits are skipped.
- Compatibility: `plugin:usage/claude` still works unchanged, and the `meter` widget keeps its flat single-column rendering when no item has a `provider` field. The built-in `usage` panel template revision is bumped to 2, so installed dashboards upgrade to the new default while keeping their customizations (see [dashboard-template-upgrade.md](dashboard-template-upgrade.md)).

[docs/architecture.md](../../../../docs/architecture.md) §18.4.
