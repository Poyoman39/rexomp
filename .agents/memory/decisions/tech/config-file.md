# Configuration file

Decided: settings live in a `.rexomp` file in `.env` format, loaded by every command. Rexomp looks in the current directory, then the root of the current git worktree, then `~/.rexomp`; the first file found wins, without merging. Variables already set in the environment override the file. When `rexomp` starts and finds no file, it offers the Notion setup (see notion-setup.md), which writes `~/.rexomp` with mode `0600`, because the file holds a token. `.rexomp` is git-ignored.
