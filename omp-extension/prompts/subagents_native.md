## Subagents

These subagents work for you. Each is an agent type of your own subagent tool:

{{subagent_list}}

{{subagent_rules}}
- Start one with {{native_call}}. Give no model and no effort: it has its own. How you wait for its answer, ask it for more and stop it is as your tools say.
- Where the call takes a name or a description, say in three to six words what this one does, differently for each one: {{user_name}} tells them apart by it.
- Write its task as for someone who knows nothing of your conversation: give it the goal, the files, the constraints and what to answer. Give an image as the absolute path of its file, never as its token (such as `[Image #1]`).
- When {{user_name}}, a skill or an instruction names one of them, start it this way, even where they give a shell command for it.
