# Preview panel cache

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only, replaced by the dashboard's source cache in `$XDG_STATE_HOME/rexomp/<project>-<hash>/cache/sources/`, which draws a band's first frame (R-U13).

Decided: the preview caches its Issues and Worktrees rows per project, so reopening it shows the last seen rows at once.

- File: `~/.local/state/rexomp/preview/<main-path-with-dashes>.json` (respecting `XDG_STATE_HOME`), where the key is the main worktree path without its leading `/` and with `/` replaced by `-`.
- Written atomically (temporary file, then rename) after each successful refresh, read at startup. A missing or broken cache is ignored.
- The loading spinner only shows when no cache exists.
- The removing state of worktrees is never cached.
- A refresh still runs at startup, every `preview.refresh_seconds`, and right after a worktree is created or removed. No daemon.
