# Open questions

- `Cargo.toml` license field: `LGPL-3.0-only` or `LGPL-3.0-or-later`.
- How a subagent's output reaches its pane: omp runs subagents inside its own process, so rexomp needs a stream to display, such as the subagent's transcript file followed live.
- Whether to offer the Notion MCP server as a second source next to the API, and how the user picks one.
- How to give prepared worktrees a free dev-server port, so several can run the app at once.
