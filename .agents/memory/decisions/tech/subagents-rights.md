# Rights of a subagent

Decided ([`mixed-subagents.md`](../product/mixed-subagents.md)): a sub never has more rights than its caller. `write = false` takes rights away; `write = true` never adds any.

- **A rexompTab's sub** may write its worktree, as the tab does; an in-place tab's sub may write the checkout and never commits. **Every other caller's sub is read-only**, whatever `write` says: a master must not change code through a subagent.
- **From the records, never the environment**: the rights come from the state the caller is recorded in, since an agent can change its own environment. A caller without a record is read-only.
- **Enforced by the system on macOS**: a limited sub on omp, Claude Code or agy runs in `sandbox-exec`; Codex uses its own sandbox, since one inside another fails. agy's own `--sandbox` was rejected: git failed in it on a config file included from the user's git config.
- **Linux**: a read-only sub on omp, Claude Code or agy is refused, with a message that points to Codex. Nothing there would stop its shell from writing, and a "read-only" that is only a sentence in a prompt would be a false promise. The same goes for a sub of a sandboxed Codex tab. The accepted cost: on Linux a master, whose subs are all read-only, can only use Codex ones.
- **Ways out closed for a limited sub**: `rex`, `rexomp` commands that act outside it, such as `term`, and omp's named bash.

This is about subs. A definition that runs as a native subagent of its caller has no sandbox of its own ([`native-subagents.md`](../product/native-subagents.md)).

Not covered: it prevents accidents and is not a security boundary. A limited sub still reads every file, uses the network, and writes the temp folders and its harness's own folder. Known ways out, still open: a limited Codex sub can reach Rex's socket, where only checks that a script gets past refuse `rex` and `rexomp term`; every limited sub can reach the core's socket, which its hooks need, and so fake a status or run a plugin's command; an agy one can write the hook files of other agy sessions.
