# Usage panel

Decided: the default `[panels.usage]` shows quota usage for every provider connected to omp, not only Anthropic, and since 2026-12-29 also asks Claude Code, Codex and Antigravity directly. Its source switched from `plugin:usage/claude` (`omp usage --json -p anthropic`) to `plugin:usage/all` (`omp usage --json`), and its title from `³ claude` to `³ usage`.

- Why: users connect several providers to omp (Anthropic, OpenAI Codex, Google, GitHub Copilot, …); an Anthropic-only panel hid the other quotas, which omp's own `/usage` view already shows.
- Direct reads (2026-12-29): someone who works with Claude Code, Codex or agy without omp saw nothing, and omp cannot give agy's limits.
  - Only the CLIs the config uses are asked, as the agent of a role or of an enabled subagent. An omp-only config runs no extra process and shows the same cards as before.
  - Only commands the vendors ship, without a model turn: `/usage` in `claude -p` (structured `usage_report`, never its English text), `codex app-server`, `agy usage --json`. No token read, no private endpoint, no undocumented control request.
  - The direct answer wins over omp's for the same provider and email; another account keeps its own card. If it fails, omp's card shows; with neither, the card says `unavailable`. No number is ever guessed, and an API-key login has no card.
  - Antigravity is a card of its own, beside omp's Google one: that one is a monthly allowance, another quantity.
  - User decision: agy's limits for Claude and GPT models are left out. The card shows only Gemini's, as `Week` and `5h`.
  - omp is no longer required.
- Refresh: same 10 min schedule and 20 s deadline as before, every CLI in parallel in that deadline; omp's call reuses its 5 min usage cache. No other polling.
- Layout, inspired by omp's `/usage`: one card per provider account, laid out in 1, 2 or 3 columns depending on the panel width (minimum card width 24, gap 2). A card header shows a status icon (✓ ok, ⚠ warning, ✗ error) for its worst limit and the provider name; each limit shows its label (omp's wording, for the direct cards too), a bar, the used percentage and a compact reset countdown.
- Percentages are used, not remaining, as in the previous Claude panel.
- An account subtitle (redacted email prefix and plan) appears only when a provider has more than one account, so a single-account setup stays compact. Providers without limits are skipped.
- Compatibility: `plugin:usage/claude` still works unchanged, and the `meter` widget keeps its flat single-column rendering when no item has a `provider` field. The built-in `usage` panel template revision is bumped to 2, so installed dashboards upgrade to the new default while keeping their customizations (see [dashboard-template-upgrade.md](dashboard-template-upgrade.md)).

[docs/architecture.md](../../../../docs/architecture.md) §18.4.
