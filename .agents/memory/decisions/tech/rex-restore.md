# Sessions come back after a Rex restart

Decided (2026-12-30, `docs/architecture.md` §9.1): Rex relaunches each master, active rexompTab, and dashboard, trigger or setup agent through `rexomp _restore` or `_restore-pane`, with its Program Resume protocol, on the conversation recorded for that pane.

- **The trust rule** goes into the user's `init.lua` through `rexomp rex-trust`, which shows the line and asks first. The user chose this over a command that only prints it, and over documentation alone.
- **No rexomp setting**, global or per project: Rex's trust rule is the only switch. Rex needs it anyway, and a second one would leave two places to look at when nothing comes back.
- **Dashboard and trigger agents** come back on their conversation, and the setup agent (`/rx-config`) with them, since it opens the same way. Closing them was the alternative, but nothing opens them again: a trigger's event is already marked as seen.
- **The automatic dashboard upgrade** is the exception: its tab closes and the restored master opens it again, because it must finish without the user.
- **Ask agents** are not restored: their tab comes back as a shell, and the answer stays readable above the prompt.
- **Running subagents** end and their caller is told; it can reopen them with their conversation.
- **An agent interrupted in its work** waits for the user, as after a respawn: restoring every tab must not start every agent at once. `rexomp_tab.respawn_note = "message"` changes that for rexompTabs.

Why rexomp reports, and not the agent: an agent relaunched alone has neither rexomp's extension nor its environment. Rex trusts a report only from the program that the command starts, so rexomp stays the parent of the agents it wants restored, instead of becoming them by exec. The cost is one idle rexomp process per tab.

Why a lock and a process identity: after a restart, `_restore`, `resume` and `respawn` can reach the same conversation at the same moment, and an old pid can name another process. The identity is the start time the kernel keeps, not a date rexomp takes: on Linux a corrected clock moves every date computed from it.

Why `respawn` asks Rex what runs in the old pane: a dead agent does not make its pane free, since the user may work in the shell Rex left there.

Why `rex-trust` checks a draft and only appends: it is the user's file, and one bad line keeps Rex from reading any of it.

Why the panes beside an agent are closed and opened again, and not relaunched in place: what they showed (a service, a subagent's transcript) died with the agent, and the dashboard already opens with it. A size the user gave to a dashboard pane is lost.
