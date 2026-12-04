# Reports to the director

Decided for rexomp (`docs/architecture.md` §6.4): reports go through the project inbox instead of being typed into a pane. A writer (wrap, the assistant, a plugin) creates a message file; the omp extension of a master claims it with an atomic rename and delivers it as a user message. Exactly one master gets each report, even with several masters or the core down, and a report never mixes with what the user is typing. A child rexompTab's wrap and reports go to its parent's own inbox instead, with the same protocol ([`child-tabs.md`](../product/child-tabs.md)).

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Reports are omp agent-to-agent messages that the work tab's agent sends to `agent://<pid>` with `write`. The director is the foreground process of the Rex block labelled Director (`rex block call -b <block> process`), looked up on each `rexomp report`, so it survives a director restart. `rexomp report` only prints the address, because omp offers no CLI to send a message from outside an omp agent.

Why: a report typed into the director pane mixed with what the user was typing.

Known risk: the assistant's `[assistant]` lines are still typed with `rex send` + Enter. The assistant runs in the `rexomp preview` process, which cannot reach omp messaging: cross-instance messaging goes through omp's private agent-mesh daemon protocol, with no public CLI or API.
