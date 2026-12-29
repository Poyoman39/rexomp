# A subagent's answer is a ping

Decided ([`mixed-subagents.md`](../product/mixed-subagents.md)): the caller ends its turn after starting a sub, and the end of the sub reaches it as one `REXOMP-PING`, with the start of the answer, the path of the whole answer and how many subs still run. The caller never polls, sleeps or redoes the work; its prompt says so. `rexomp sub wait` exists for scripts and is named in no prompt.

- Why: in the study, the four harnesses waited for two subs each without polling, and one ping started one turn. A poll costs a turn each time and keeps the caller busy.
- **The answer is the last message of the transcript**, not a report the sub has to send: it does not depend on the model obeying.
- **The end is the agent's own record in Rex saying `done`, with no background job of it still working.** `idle` is not an end: the agent just started or was interrupted. This needs Rex's status records kept by id. Before, a background job's record overwrote its agent's status, a bug for every agent.
- **A blocked sub** pings once for each time it blocks, with its question. Nobody answers it but the user.
- **Own inboxes**: a caller that is no rexompTab reads its answers in `inbox/agents/<block>/`, a master too, since any master may take a message of the masters' shared inbox. A sub reads `inbox/subs/<id>/`, never its caller's.
- Events drive it, in the core. With the core down, a sub goes on, and its end is told when a core is back.
