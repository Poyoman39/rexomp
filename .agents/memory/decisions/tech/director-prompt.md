# Director and work-tab prompts

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only. Each 1.0 role (master, rexompTab, ask, setup, dashboard) runs omp with `--append-system-prompt` and its prompt from `omp-extension/prompts/<role>.md`; the master starts rexompTabs with `rexomp spawn`, and `rexomp wrap` pings the master's inbox.

Decided: `rexomp` replaces itself with `omp --append-system-prompt <director instruction>`: omp keeps its default prompt and learns that it never codes and starts all work with `rexomp worktree new <branch>`. Each work tab runs `omp --append-system-prompt <work instruction>`, which tells it, when its task is finished, to run `rexomp report` and send `<branch>: <summary>` to the `agent://<pid>` address it prints.
