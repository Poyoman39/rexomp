# Reports to the director

Decided for rexomp-next (`docs/architecture.md` §6.4): reports go through the project inbox instead of being typed into a pane. A writer (wrap, the assistant, a plugin) creates a message file; the omp extension of a master claims it with an atomic rename and delivers it as a user message. Exactly one master gets each report, even with several masters or the core down, and a report never mixes with what the user is typing.

## Superseded: rexomp 0.x

Still how rexomp 0.x works, until the cutover to rexomp-next.

Reports reach the director by typing them into its pane with `rex send`, followed by `rex send-key enter`. omp only reads what is typed into its terminal, and `rex send` is the Rex command built for that.

Known risk: a report sent while the user is typing to the director mixes with the user's text.
