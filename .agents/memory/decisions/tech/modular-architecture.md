# Modular architecture

Decided: modularity is the guiding principle of the code. Each source or integration (Notion, git, Rex, omp) lives in its own module behind a small interface, so a source can be added, replaced or offered as a choice (for example Notion through its API or its MCP server) without touching the others.
