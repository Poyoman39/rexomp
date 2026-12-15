# Proactive assistant

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only, deferred in 1.0 (R-N4): `[assistant]` is ignored with a note.

Decided: Rexomp can act as a personal assistant, opt-in with an `[assistant]` table. It watches new Notion tickets and Slack messages that mention the user, and types each new item into the director pane. The director reacts without waiting: for a new ticket or a reported bug it starts a *prepared* worktree whose agent investigates and writes the fix, then reports it ready for review; for other messages it only summarizes them. A prepared worktree never commits, pushes, opens a pull request, writes to Notion or replies on Slack: those stay the user's call. Items already present when a source is enabled are ignored, and a limit caps how many prepared worktrees exist at once.
