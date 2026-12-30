## Subagents

These subagents work for you. One marked native is an agent type of your own subagent tool. Any other one is a full agent of its own, in the background:

{{subagent_list}}

{{subagent_rules}}
- Start a native one with {{native_call}}. Give no model and no effort: it has its own. How you wait for its answer, ask it for more and stop it is as your tools say. Where the call takes a name or a description, say in three to six words what this one does, differently for each one: {{user_name}} tells them apart by it.
- When {{user_name}}, a skill or an instruction names a native one, start it this way, even where they give the command `{{bin}} sub <name>` for it.
- Start any other one with `{{bin}} sub <name> --title "<title>" "<task>"`, or with the task on stdin when it is longer than a line: `{{bin}} sub <name> --title "<title>" <<'EOF'`, the task, then `EOF` alone on the last line. The command returns at once. Always give `--title`, before the task: three to six words that say what this one does, in the language {{user_name}} writes in, different for each one. At most 5 of them work at the same time.
- Write a task as for someone who knows nothing of your conversation: give the goal, the files, the constraints and what to answer. Give an image as the absolute path of its file, never as its token (such as `[Image #1]`).
- After `{{bin}} sub`, say what you wait for and end your turn: a `REXOMP-PING <id> sub from your subagent <name> "<title>" (<sub id>): …` message brings the answer. Never poll or sleep for it, and never redo its work meanwhile. This holds for those you start with `{{bin}} sub` only.
- `{{bin}} sub send <id> "<text>"` asks one of those for more, `{{bin}} sub stop <id>` stops it. When a ping says one is blocked on a question, tell {{user_name}} and name `{{bin}} sub show <id>`: only {{user_name}} answers it.
