# Modular architecture

Decided for rexomp-next (`docs/architecture.md` §11, §16): modularity goes through traits. The Rex, git, gh and omp ports are traits of the domain with a real adapter and a test fake. Extension points (work sources, data sources, actions, commands, lifecycle hooks, init, personas, setup, memory, layout) are traits that built-in modules and external plugins implement alike; an external plugin is any process speaking JSON-RPC on stdio. Only enabled plugins are loaded, and the core knows no tracker: Notion and Slack become plugins.

## Superseded: rexomp 0.x

Still how rexomp 0.x works, until the cutover to rexomp-next.

Modularity is the guiding principle of the code. Each source or integration (Notion, git, Rex, omp) lives in its own module behind a small interface, so a source can be added, replaced or offered as a choice (for example Notion through its API or its MCP server) without touching the others.

In practice, this means issue sources (Notion databases, GitHub issues, review requests) share one minimal interface: a single neutral issue record with an id, title, url, and source field, plus a small heading-and-list panel view. The preview only talks to this interface and determines the source from the issue's `source` field, never from its URL or context. Git operations run exclusively through the git module, which defines once the five branch config keys Rexomp stores (`rexomp-ticket`, `rexomp-prepared`, `description`, `rexomp-tab`, `rexomp-port`), and the preview refresh reads every worktree's tab and prepared flag with a single `git config --get-regexp` call. Agent prompt texts live in one prompts module, while subprocess execution lives in a separate module. Starting a worktree follows a single pathway in the worktree module, shared by both the CLI and the preview.
