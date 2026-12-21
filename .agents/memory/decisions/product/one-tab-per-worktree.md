# One tab per worktree

Decided for rexomp 1.0: each rexompTab has one tab in the project's Rex session, named `[Type] Title` (`rexomp rename` changes it), or `↳ [Type] Title` right after its parent's tab for a child rexompTab ([`child-tabs.md`](child-tabs.md)); the master's tab is named `Master: <project>`. A dashboard row jumps to its rexompTab's Rex tab, `rexomp ls` shows a closed tab and `rexomp respawn` reopens it. Work never opens a new Rex session.

With `spawn.worktree = false`, a rexompTab has a tab but no worktree: it works in the main checkout ([`no-worktree-mode.md`](no-worktree-mode.md)).

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: inside the current Rex session, each tab maps to exactly one git worktree, and each worktree to exactly one tab. The first tab is the main tab: it holds the director and the preview, and works on the main checkout. Work never opens a new Rex session.

Tab names make the roles visible: the main tab is named after the project alone, with its first letter capitalized (for example `My-app` for `my-app`; `[ui] main_tab_prefix` can add a marker), and a worktree tab shows its branch type as a tag followed by the rest of the branch name, for example `[fix] login-redirect` for `fix/login-redirect`; a prepared worktree adds `⚗` in front.

Decided: the mapping can break. A worktree tab can outlive its worktree, for example once its branch is merged and the worktree removed; the preview lists it under `Removed` and can close the tab. A worktree can also have no tab; the preview lists it under `No tab`, and Open tab opens one.
