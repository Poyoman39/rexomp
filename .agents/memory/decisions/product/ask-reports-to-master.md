# Ask agents report to the master

Decided: `rexomp report "<text>"` goes to whoever is above the caller. From a child rexompTab, its parent's inbox (unchanged); from an ask agent, the masters' inbox, kept there until a master delivers it. Any other role is refused, and so is a rexompTab without a parent.

Decided: the message is `kind: "report"` with `from = "ask:<id>"`, `<id>` being the ask's request id (`asks/<id>.md`, passed to the agent as `REXOMP_ASK`); an ask started without it sends as `ask`. The master's ping reads `REXOMP-PING <id> report from ask <id> (its request: <state>/asks/<id>.md): <text>`, and the master acts on it like a user request (for example `/rx-spawn`).

Decided: the ask prompt hands work over this way when the user wants the master to act, with a self-contained message, never through omp peer messaging.

Decided: one-way, no reply route. An ask has no record in rexomp's state and no inbox delivery, so a `tell` to it would need a new inbox, delivery and cleanup for agents that can close at any time; the hand-off's result (a spawned rexompTab, the master's answer) is already visible to the user.

Since 1.61.0 an ask agent has an inbox of its own, `inbox/agents/<block>/`, only for the answers of its subagents and only when the user defined one ([`subagents-ping.md`](../tech/subagents-ping.md)). A report stays one-way.

Why: an ask agent that found a code change had no way to hand it to the master except asking the user to relay it.
