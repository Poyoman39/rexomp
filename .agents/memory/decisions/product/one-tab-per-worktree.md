# One tab per worktree

Decided: inside the current Rex session, each tab maps to exactly one git worktree, and each worktree to exactly one tab. The first tab is the main tab: it holds the director and the preview, and works on the main checkout. Work never opens a new Rex session.

Tab names make the roles visible: the main tab is named after the project alone, with its first letter capitalized (for example `My-app` for `my-app`; `[ui] main_tab_prefix` can add a marker), and a worktree tab shows its branch type as a tag followed by the rest of the branch name, for example `[fix] login-redirect` for `fix/login-redirect`; a prepared worktree adds `⚗` in front.

Decided: the mapping can break. A worktree tab can outlive its worktree, for example once its branch is merged and the worktree removed; the preview lists it under `Removed` and can close the tab. A worktree can also have no tab; the preview lists it under `No tab`, and Open tab opens one.
