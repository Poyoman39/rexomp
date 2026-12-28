# Claude Code parity with omp

Decided (`docs/architecture.md` §14.5): the Claude Code adapter offers what the omp one does, so choosing Claude Code does not cost the user rexomp's panes. omp's behaviour does not change.

- **Subagent panes**: each subagent opens a view pane on its own transcript, closed when it ends. `rexomp view` reads both transcript formats.
- **Service panes**: every Bash call with `run_in_background: true` is rewritten to run through `rexomp term`. omp's trigger is the bash call's `name`, which Claude Code's Bash tool does not have.
- **Diff warning**: ask, trigger, setup and dashboard agents get the end-of-turn warning when the main checkout changed.
- **Plugin commands**: `/rx-<plugin>-<name>` are registered as with omp.
- **Screenshots**: the Work pane lists the images named in the agent's last reply that mentions some, since Claude Code has no `write agent://…` report ([`report-screenshots.md`](../product/report-screenshots.md)).

Why every background Bash call, rather than asking the agent in its prompt to call `rexomp term` itself: the rewrite is automatic and cannot be forgotten. The accepted cost is that background builds and tests open a pane too, not only servers.

Permissions: Claude Code's own verdict on the original command decides, not one on the rewritten `rexomp term … -- '<command>'`, so the user's allow, ask and deny rules keep working as written. A deny on either form wins, and an ask rule on either form still asks. A command the model itself wrote as `rexomp term …` is not unwrapped.

Known limit: the prompt for a background command that no rule matches shows the rewritten command, and its "don't ask again" choice does not stop later prompts. The user adds a rule for the original command instead.

Claude Code rejects a mod that registers the same event twice without a matcher (seen on 2.1.358): the whole mod then stays off, write guards included, so run `claude plugin validate claude-mod` after each change.

Usage meters needed no work: the panel runs `omp usage` whatever the tab's agent, so it needs omp installed and signed in to its providers ([`usage-panel.md`](../product/usage-panel.md)).

Known limit: after the user interrupts a turn, a ping is kept and delivered after their next message, not at once (seen on 2.1.358).

Left out:

- Subagents' tokens: a tab's total counts only its main transcript. omp's counts its subagents too.
- Cost in dollars: only tokens are counted, and the cost stays 0.
- Handing a conversation over from one agent to the other: a master or rexompTab keeps the agent it started with.
