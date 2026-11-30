# One tab per worktree

Decided: inside the current Rex session, each tab maps to exactly one git worktree, and each worktree to exactly one tab. The first tab is the main tab: it holds the director and the preview, and works on the main checkout. Work never opens a new Rex session.

Tab names make the roles visible: the main tab is named `★ <project>`, and a worktree tab shows its branch type as a tag followed by the rest of the branch name, for example `[fix] login-redirect` for `fix/login-redirect`; a prepared worktree adds `⚗` in front.
