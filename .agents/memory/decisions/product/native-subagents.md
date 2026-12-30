# Definitions on the caller's own harness are native

Decided: a `[subagents.<name>]` whose `agent` is the caller's own harness is given to that harness as one of its native subagents, with the same name, description, model, effort and `prompt`. `rexomp sub` stays for another harness ([`mixed-subagents.md`](mixed-subagents.md)).

- **Why**: in an omp tab with omp subs, the agent went around the ping: it ran `rexomp sub wait`, and omp nagged about the open todos while it waited. A harness already knows how to wait for its own subagents.
- **Per launch**: nothing is written in the user's harness config or in the repo.
- **Never lose a model, an effort or the instructions in silence.** What a harness would drop stays a sub. So agy has no native ones: its types take a tier, not a model, and no effort. Each of these was found by reading the subagent's transcript, not the docs: omp caps the effort at the caller's, lets a role's own level win over the one asked for, and runs an unknown model on the caller's; Claude Code has a variable that forces one model on every subagent.
- **Read-only is weaker, and accepted**: a read-only native one has no file-writing tool and is told to change nothing, but its shell is not sandboxed, since it runs in the caller's process. A sub's is held by the system ([`subagents-rights.md`](../tech/subagents-rights.md)). The user can still ask for that with `rexomp sub <name>`, which works for every definition.
- **`only`** keeps these types and refuses the harness's other ones. **`native`** lets the agent start them by itself: they are its harness's own subagents now.
- **Without a native one, the prompt is the same text byte for byte.** With only native ones, it does not name `rexomp sub`, so that the agent has one way to delegate.

[docs/architecture.md](../../../../docs/architecture.md) §14.10; [docs/configuration.md](../../../../docs/configuration.md#subagents).
