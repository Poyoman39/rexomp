# Rex and omp facts

Observed with Rex `0.1.0-preview.23` (API revision 19) and omp `19.4.0`.

- omp already reports its state to the terminal with OSC 7501 (Program Status: `idle`, `working`, `done`, `blocked`, `error`). `rex block call -b "$REX_BLOCK" program_status` returns it.
- omp does not emit OSC 7577 (Program Resume), so Rex cannot relaunch an omp session after a restart.
- omp finds its pane through the `REX_BLOCK` environment variable.
- `rex block call -b <block> process` returns the block's foreground process (`foreground.pid`). In a Rexomp pane this is the omp pid, since rexomp execs omp.
- omp messages another instance's main agent with `write agent://<pid>` (`agent://peers?all` lists instances). It arrives as a separate message, even mid-turn. There is no CLI to send one from outside an omp agent.
- Rex control surfaces: the `rex` CLI (`run`, `split`, `capture`, `send`, `wait`, `events`, all with `--json`), the server API (`rex api list`, `data.connect` streams a pane's output), Lua in `init.lua` (`rex.on` events such as `terminal.program_status_changed`), and remote hosts with `-S`.
- Rex is in preview and its API may change. Driving it through `rex … --json` is safer than talking to its socket directly.
- Creating a worktree is cheap with git. The slow part is what follows: installing dependencies and picking a free dev-server port. That work should run in the background in a Rex pane.
- A Rex tab icon is not settable by a program. The tab shows a stack of pane icons (Settings > Interface > Tab icons: count, color, shell icon theme), and each pane icon is Rex's own artwork from a fixed bundled set (`SuperBlockIcons`: `block-glyph-omp`, `block-glyph-rex`, `block-glyph-git`, `block-glyph-terminal`, `block-glyph-placeholder`, …), picked from the pane's program: the OSC 7501 `app` key ("a key for grouping, filtering, icons") or else the foreground process name.
- No CLI flag, server API field or Lua hook sets a tab, window or pane icon: `rex window new` has none, `session.new_window` takes only `window_label` and `layout`, `session.set_window_label` only `label` (plain text, no control characters), `session.view` has no icon field, and the Lua `icon` fields exist only for `rex.ui.pick` items and `rex.host` (names such as `star`, `branch`).
- In a Rexomp pane omp is the foreground process and reports `app=omp` through OSC 7501, so every Rexomp tab already shows the omp artwork. Reporting another `app` (such as `rex`) or a `rexomp` name would only reach another bundled icon or the placeholder, not a custom glyph, so Rexomp does not try. OSC 0/1/2 only change the title text.
- A distinct director or worktree icon would need Rex to add an icon field to `session.new_window`/`session.set_window_label`, an `icon` key in OSC 7501, or an `init.lua` mapping from an `app` name to a symbol name.
