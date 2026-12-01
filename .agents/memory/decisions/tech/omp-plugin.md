# omp plugin

Decided for rexomp-next (`docs/architecture.md` §14.1): the omp extension, its commands and the `rexomp` skill are embedded in the binary, written to `$XDG_DATA_HOME/rexomp/omp/<version>-<hash>/` only when that dir is missing, and passed to omp with `-e <dir>`. On omp 19.4.0, `--plugin-dir` does not load a TypeScript extension, while `-e` loads it with its sibling commands, without a prefix. Rexomp still installs nothing into the user's omp folders, and a running omp keeps its own copy across updates.

## Superseded: rexomp 0.x

Still how rexomp 0.x works, until the cutover to rexomp-next.

Rexomp gives its omp sessions commands named `/rexomp:<verb>` (starting with `/rexomp:new-worktree`; omp prefixes plugin commands with the plugin folder name) and a `rexomp` skill through `omp --plugin-dir`. The files are embedded in the binary and written to `$XDG_DATA_HOME/rexomp/omp-plugin` at each launch, so they always match the running version. Only the omp processes Rexomp launches (the director, work tabs, setup) see them; Rexomp installs nothing into the user's omp folders.

Rexomp 0.x also passes `-e <dir>` for its omp extension (the subagent panes, see [`subagent-panes.md`](subagent-panes.md)), written next to the plugin folder at each launch so `--plugin-dir` does not scan it.
