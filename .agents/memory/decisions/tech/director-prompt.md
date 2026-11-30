# Director and work-tab prompts

Decided: `rexomp` replaces itself with `omp --append-system-prompt <director instruction>`: omp keeps its default prompt and learns that it never codes and starts all work with `rexomp worktree new <branch>`. Each work tab runs `omp --append-system-prompt <work instruction>`, which tells it, when its task is finished, to run `rexomp report` and send `<branch>: <summary>` to the `agent://<pid>` address it prints.
