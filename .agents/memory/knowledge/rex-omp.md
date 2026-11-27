# Rex and omp facts

Observed with Rex `0.1.0-preview.23` (API revision 19) and omp `19.2.1`.

- omp already reports its state to the terminal with OSC 7501 (Program Status: `idle`, `working`, `done`, `blocked`, `error`). `rex block call -b "$REX_BLOCK" program_status` returns it.
- omp does not emit OSC 7577 (Program Resume), so Rex cannot relaunch an omp session after a restart.
- omp finds its pane through the `REX_BLOCK` environment variable.
- Rex control surfaces: the `rex` CLI (`run`, `split`, `capture`, `send`, `wait`, `events`, all with `--json`), the server API (`rex api list`, `data.connect` streams a pane's output), Lua in `init.lua` (`rex.on` events such as `terminal.program_status_changed`), and remote hosts with `-S`.
- Rex is in preview and its API may change. Driving it through `rex … --json` is safer than talking to its socket directly.
- Creating a worktree is cheap with git. The slow part is what follows: installing dependencies and picking a free dev-server port. That work should run in the background in a Rex pane.
