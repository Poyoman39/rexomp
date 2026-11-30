# omp plugin

Decided: Rexomp gives its omp sessions commands named `/rexomp:<verb>` (starting with `/rexomp:new-worktree`; omp prefixes plugin commands with the plugin folder name) and a `rexomp` skill through `omp --plugin-dir`. The files are embedded in the binary and written to `$XDG_DATA_HOME/rexomp/omp-plugin` at each launch, so they always match the running version. Only the omp processes Rexomp launches (the director, work tabs, setup) see them; Rexomp installs nothing into the user's omp folders.
