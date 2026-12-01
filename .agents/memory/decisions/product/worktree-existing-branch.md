# Worktree existing branch detection

Decided: `rexomp worktree new <branch>` detects if the branch already exists locally or on origin. If the branch exists locally, the worktree is created on that branch as is; if it exists only on origin, a local branch tracking origin/<branch> is created first. If the branch doesn't exist anywhere, a new branch is created from main. This eliminates manual repair steps when creating a worktree on a colleague's branch.
