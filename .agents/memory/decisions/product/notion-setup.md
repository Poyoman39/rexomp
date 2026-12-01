# Notion setup

Status in rexomp 1.0: 0.x only. `rexomp setup` opens the general setup agent ([`onboarding-first-run.md`](onboarding-first-run.md)); Notion is deferred to a Notion plugin.

Decided: `rexomp setup` starts an omp agent whose only job is to configure Notion and write `~/.rexomp`. It first asks where in Notion the user sees their issues, reads that page through Ardia, explains which views and source databases it found, lets the user pick the views that count, and turns their filters into sources. It shows its plan first, announces each step, asks before anything it does in Notion, asks a question whenever information is missing instead of guessing, and never shows the token in full. On first start without `.rexomp`, `rexomp` offers this agent setup (in a `Setup` tab), a manual setup, or skipping. The manual setup lists the databases, people and people properties the integration can see, so the user picks numbers instead of hunting ids.
