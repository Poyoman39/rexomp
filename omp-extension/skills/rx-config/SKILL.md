---
name: rx-config
description: Read and change rexomp settings (name, language, agents, models, subagents, worktree location, editor, timeouts, persona, plugins), triggers, custom Work pane buttons, and this project's init, init-cleanup and deploy scripts when the user asks. Any rexomp agent.
---
# rx-config

The user never edits rexomp's config or project scripts by hand; you do it for them through `rexomp`, from any role (master, rexompTab, ask, setup). File tools cannot write rexomp's config dir, the repo or the memory. A small request ("use VS Code as the editor", "answer me in French") you handle yourself; a broader setup (first run, writing an init script) belongs in the `/rx-config` pane, which a master opens.

## Rules
- Change only what the user asked. Show the change first when it is more than one value (for a script, the full text or a `diff -u`), and apply it when they agree; a request that names the value is that agreement.
- Global by default (`~/.config/rexomp/config.toml`; rexomp 0.x tables there are ignored); `--project` for this project only (`~/.config/rexomp/projects/<project>/config.toml`). `rexomp config` and `project script` write only these user files.
- A shared project default may live in the repo's `.rexomp/` (`config.toml`, `init.sh`, `init-cleanup.sh`, `deploy.sh`, mirroring `~/.config/rexomp/projects/<project>/`): it is written with normal file edits by whoever changes the repo and committed like code; the user's files override it. Repo scripts run only after `rexomp trust`, which the user runs themselves in a terminal: an agent cannot, so tell them to.
- Never write secrets: reference environment variables or files. The one exception is `plugins.issues.notion_token`, when the user prefers it to an env var (see Issues plugin).
- Tell the user which file changed. New settings apply to agents and panes started afterwards; a running master keeps its prompt until it restarts.
- omp's own config (`~/.omp`, model roles) is never edited: print the exact YAML lines for the user to add under `modelRoles:` (roles `rexomp`, `rexomp-tab`, `rexomp-ask`, `rexomp-setup`, `rexomp-dashboard`, `rexomp-trigger`), or set `models.<role>` to a model omp knows.

## Look
- `rexomp config show --origin`: the merged config and where each value comes from; `rexomp config check`; `rexomp config path`: the layers.
- `rexomp project script show [init|init-cleanup|deploy]`.
- `rexomp setup detect --json`: current values and scripts; Zed `create_worktree` tasks; package manager files with their install command; untracked `.env*` files a new worktree lacks; omp model roles present or missing; the editor the Work pane opens (`editor.resolved`, or `editor.problem`).

## Change (each keeps the previous version)
- `rexomp config set <key> <value> [--project]`, `config unset <key> [--project]`. Keys: `user.name`, `user.language`, `models.master|rexomp_tab|child_tab|ask|setup|dashboard|trigger`, `wrap.delivery`, `wrap.instructions`, `ask.enabled` (`true|false`: `/rx-ask`), `spawn.branch_template`, `spawn.ready_worktree` (`true|false`: a worktree prepared ahead that the next spawn takes), `spawn.worktree` (`true|false`: `false` runs each new rexompTab in the main checkout with no worktree, branch or PR, and it never commits; usually `--project`), `worktree.location` (`auto|sibling|zed`), `worktree.dir`, `agent.kind` (`omp|claude|codex|agy`; unset: omp or Claude Code, the first installed; the others only when set), `agent.master|rexomp_tab|child_tab|ask|setup|dashboard|trigger` (same values: the agent of that role; unset: `agent.kind`; for example `config set agent.ask agy`), `agents.claude.models.<role>`, `agents.claude.effort.<role>`, `agents.codex.models.<role>`, `agents.codex.effort.<role>` (roles as in `models`; `none|minimal|low|medium|high|xhigh|max|ultra`), `agents.codex.sandbox` (`workspace-write|danger-full-access`: by default a Codex rexompTab's commands write only in its worktree, its git data and rexomp's state, so `config set` fails there: ask the master to run it; full access when a tool must write elsewhere, such as a cache in the home), `agents.agy.models.<role>`, `agents.agy.effort.<role>` (Google's Antigravity CLI; roles as in `models`, model ids from `agy models`; `none|low|medium|high|xhigh|max`), `editor.command`, `editor.name`, `inbox.on_open` (`hold|deliver`), `rexomp_tab.respawn_note` (`silent|message`), `update.auto` (`true|false`: background self-update at launch), `worktree.tasks.zed_tasks|pinned`, `timeouts.<name>_ms`, `ui.*`, `subagents.*` (see Subagents), `plugins.*`. An invalid change is refused and nothing is written.
- `rexomp config add <key> --json '<object>' [--project]`, `config remove <key> --match <field>=<value>|--index <n> [--project]`: one entry of a list of tables, the only way to change one (`config set` refuses them). Key: `worktree.tasks.list`, the Work pane's tasks, fields `label`, `command`, `args` (list of strings), `cwd`; for example `config add worktree.tasks.list --json '{"label":"dev","command":"bun","args":["run","dev"]}'`. To change an entry, remove it, then add the new one.
- `rexomp config edit-history [--project]`, `config undo [--project]`.
- `rexomp project script set <name> [--from <file>]` (or the script on stdin), `project script rm|history|undo <name>`. Scripts get +x.

Which agent runs: `--agent` of `rexomp` (one fresh master: `rexomp --agent <kind> --model <model>`, which the user runs), `rexomp spawn` or `rexomp ask`, then the role's `agent.<role>`, then `agent.kind`, then omp or Claude Code, the first installed. An agent named by the flag or a key but not installed is refused, never replaced. Each role's model and effort come from the chosen agent's own keys: `models.<role>` for omp, the effort at the end of the model (`anthropic/claude-opus-5-6:high`), `agents.<agent>.models.<role>` and `agents.<agent>.effort.<role>` for the others.

Child tabs (the tabs a rexompTab spawns) have their own role, `child_tab`, in `agent`, `models`, `agents.<agent>.models` and `agents.<agent>.effort`. Each key left out falls back to the same key of `rexomp_tab`; a child never takes its parent's agent. Set `child_tab` only when the user wants children to differ from the other tabs.

An existing master or tab keeps the agent, model and effort it started with: a changed setting applies to those started afterwards, not to `resume`, `respawn` or `restart`; tell the user so. To change the model or effort of one that exists: `rexomp respawn <slug> --model <model> --effort <level>`, or `rexomp resume` with the same flags for a master, each flag alone if they want. Its agent cannot change.

## Subagents
A subagent is an agent of any kind and model that the user's agents hand work to; its answer comes back as a ping. None exists until the user asks for one, and until then nothing changes. Full example, tabs on agy with an omp coder on Opus and a read-only Codex reviewer:
```sh
rexomp config set agent.rexomp_tab agy
rexomp config add subagents.coder --json '{"description":"Writes and fixes code","agent":"omp","model":"anthropic/claude-opus-5-6"}'
rexomp config add subagents.reviewer --json '{"description":"Reviews a diff and lists the bugs, without changing anything","agent":"codex","write":false}'
```
- Create with `config add subagents.<name>` (all fields at once, `--project` for this project only); change one field with `config set subagents.<name>.<field> <value>`; remove with `config unset subagents.<name>`. A project file may override single fields of a global one, for example `config set subagents.coder.model <model> --project` or `config set subagents.coder.enabled false --project`.
- Fields: `description` (required: one sentence saying what to hand it, the agents choose from it), `agent` (required: `omp|claude|codex|agy`), `model` and `effort` (values that agent accepts; unset: its own defaults), `write` (default `true`: never more rights than its caller; `false`: read-only, on Linux only with `codex`), `prompt` (extra instructions), `roles` (who sees it and may start it, a list of `master|rexomp_tab|child_tab|ask|setup|dashboard|trigger`; unset: every role; exact, so `rexomp_tab` leaves the child tabs out), `explicit` (default `false`; `true`: never started on an agent's own initiative, only when the user, a skill or an instruction names it), `enabled` (default `true`).
- A subagent whose `agent` is the caller's own becomes one of its native subagents, with the same model, effort and `prompt` (omp, Claude Code, Codex; never agy). Nothing to set: the user only writes the definition. A read-only one then has no file-writing tool, but no sandbox holds its shell. `rexomp sub <name>` always starts a separate session.
- `<name>`: lowercase letters, digits, `-`, `_`; not `use`, `use_by_role`, `send`, `show`, `hide`, `open`, `stop`, `ls`, `wait`, `help`.
- `subagents.use`: `prefer` (default: used whenever a description fits), `only` (the same, and the agent's native subagents are refused), `ask` (only when the user asks for one), `native` (the agent delegates to its own native subagents, those defined here on its own agent included, and uses the others only when the user, a skill or an instruction names one), `off`. `subagents.use_by_role.<role>` sets it for one role; unset, `child_tab` follows `rexomp_tab`, and every role `subagents.use`. Before setting `only`, tell the user what it breaks: skills that start native subagents (a review loop with parallel reviewers), Claude Code skills that fork, agy's `/swarm`.
- Which one to use: "only the tabs may use it" → `roles`; "only when I or a skill ask for it", such as a reviewer → `explicit = true`; "the children use their own subagents" → `use_by_role.child_tab = native`; "not in this project" → `enabled = false --project`.
- The policy, `roles` and `explicit` are read each time an agent starts, so a respawn or a resume applies a change to an existing tab or master.
- `ui.subagent_view`: `auto` (default: the panel once a subagent is enabled, else panes), `panel` (one panel lists them all), `panes` (one pane per native subagent).
- The repo's `.rexomp/config.toml` cannot define subagents: `[subagents]` there is ignored with a warning. Never put one there.

Example, for "my tabs run on agy and delegate to Claude Code, their children run on omp Opus high with omp's own subagents, and the reviewer runs only when I name it":
```sh
rexomp config set agent.rexomp_tab agy
rexomp config set agent.child_tab omp
rexomp config set models.child_tab anthropic/claude-opus-5-6:high
rexomp config set subagents.use_by_role.child_tab native
rexomp config add subagents.task --json '{"description":"Writes and fixes code","agent":"claude","model":"claude-opus-5-6","roles":["rexomp_tab"]}'
rexomp config add subagents.reviewer --json '{"description":"Reviews a diff and lists the bugs, without changing anything","agent":"codex","write":false,"explicit":true}'
```

## Work pane buttons
A custom Work pane button is not a config key: it lives in the dashboard definition, which only the dashboard agent writes. Hand the request to it with `rexomp dashboard edit --stdin` (as `/rx-dashboard` does, global or this project only); it adds the button after the built-in ones with `"..."`, which keeps the inherited buttons:
```toml
[panels.work_buttons]
buttons = ["...", { key = "t", label = "Run e2e", action = "send_to_agent", target = "{source:rexomp_tab.task/meta.block}", text = "Run the e2e tests" }]
```
Fields and actions are those of the built-in buttons (`rexomp dashboard schema`). A key an inherited button already uses (built-in: `e`, `o`, `p`, `r`, `v`, `b`, `i`, `w`, `d`) is refused; `1`–`9` are the pinned tasks. To change one built-in button, the dashboard agent gives its `id` (`open_editor`, `setup_editor`, `open_ticket`, `create_pr`, `address_review`, `review`, `rebase`, `reinit`, `wrap`, `delete`) with only the fields to change, e.g. `buttons = ["...", { id = "create_pr", text = "/commit-push-pr" }]`; it keeps its place, key and the other fields.

## Plugins
Plugins live in `~/.config/rexomp/plugins/<name>/` (a `plugin.toml` beside its files), never in the repository. The built-ins `issues`, `personas`, `scripts`, `usage` and `zed` are plugins too; only enabled ones run, and a disabled one has no process, panel, command or hook.
- `rexomp plugin list [--json]`: every plugin, enabled or not, running in the core or not, and why one cannot load.
- `rexomp plugin info <name>`: its manifest, state and log file; `rexomp plugin logs <name> [--lines N]`.
- `rexomp plugin enable|disable <name>`: rewrites `plugins.enabled` in the global config, with history (`config undo` reverts it), and the core reloads its plugins.
- `rexomp plugin setup <name> <step>`: runs a step `setup detect` lists under `plugins.steps`.
- A plugin's own settings are `plugins.<name>.<key>` (`config set plugins.deploy-panel.script ~/bin/deploy-status`); its commands are `rexomp <name> <command>`, its omp commands `/rx-<name>-<command>`.
- `persona.name` picks a persona of the `personas` plugin (poirot, pistache, or `~/.config/rexomp/personas/<name>.md`): it changes the tone of chats only.

## Issues plugin
The built-in `issues` plugin feeds the dashboard's `issues` template: Notion sources, the repo's GitHub issues assigned to the user, and review requests.
- `plugins.issues.github` (`true|false`, default false): show the repo's open GitHub issues assigned to the user (`gh` in the project root). Review requests show whenever the root has a GitHub repo.
- `plugins.issues.notion.<id>.database` and `plugins.issues.notion.<id>.filter`, one `<id>` (`[a-z0-9_-]+`) per Notion source; `filter` is the `filter` of `POST /v1/databases/<id>/query` (`Notion-Version: 2022-06-28`) as an inline TOML table with property names: `config set plugins.issues.notion.stories.filter '{ and = [{ property = "Dev", people = { contains = "<user id>" } }, { property = "Status", status = { does_not_equal = "Done" } }] }'`.
- `plugins.issues.notion.<id>.fields` (list of Notion property names): each becomes a row field named after the property, lowercased (`Lifecycle` → `lifecycle`), for a dashboard column; `select` and `status` give the option name, other types and empty values `null`; a name no row has is listed in the source's `meta.unknown_fields`: `config set plugins.issues.notion.stories.fields '["Lifecycle"]'`.
- `plugins.issues.notion.<id>.hide` (list of exact values, emoji included): a row whose value of one of its `fields` equals one of them gets the row field `hidden = true`; hide them with the panel's `filter = "hidden != true"` and show them again with the eye icon of the section heading: `config set plugins.issues.notion.stories.hide '["🥊 Backlog", "📦 Shaped"]'`.
- Dashboard action `toggle_filter`: its `target` is a panel id; it flips, until the dashboard restarts, whether that panel's `filter` applies. A section with a `filter` gets an eye icon in its heading that does this (crossed = filtered, open = showing all). For a key too, bind it on the parent panel: `[panels.issues.keys] h = { action = "toggle_filter", target = "issues_stories" }`.
- Token: env `NOTION_TOKEN`, then env `REXOMP_NOTION_TOKEN`, then `plugins.issues.notion_token`. Never print it; show at most its last 4 characters. When writing the key, send the output away: `rexomp config set plugins.issues.notion_token "$token" >/dev/null`.

Notion setup, when the user asks. Show this plan first, announce each step, ask before anything written in Notion, and ask instead of guessing. Use the user's signed-in browser (skill://ardia, your own tab, read only):
1. Ask where in Notion they see their issues (a page or view link).
2. Read it through Notion's internal API from the page: `fetch('/api/v3/syncRecordValuesMain', {method:'POST', credentials:'include', headers:{'content-type':'application/json'}, body: JSON.stringify({requests:[{pointer:{table, id}, version:-1}]})})`, record at `recordMap.<table>[id].value.value` (or `.value`). `block`: `content`, and `collection_view` blocks give `collection_id` and `view_ids`; `collection_view`: filter in `query2.filter` plus the pills in `format.property_filters`; `collection`: `schema` (property names and types), `parent_id` = source database.
3. Show view → source database → filter in plain words; ask which views are "my open issues".
4. Find the user's id (in the view filters, or `GET /v1/users` with the token) and confirm it.
5. Translate each picked view's filter to a public API filter (property names, right type, the user's id); ask when one cannot be translated.
6. At https://www.notion.so/profile/integrations, create or reuse an internal integration `Rexomp` (Read content, Read user information) and get its secret; the user picks env var or the key.
7. Connect it to each source database (`...` → Connections → Rexomp, on the source itself).
8. Set the keys, then add one `issues_<id>` sub-panel per source to the `issues` template in the dashboard (copy `issues_stories`, source `plugin:issues/notion.<id>`).
9. Query each source and compare its count with what its view shows.

## Triggers
A trigger polls a built-in source and posts each new event to the master's inbox (`notify`) or spawns a rexompTab for it in the core (`spawn`); none runs until the user asks for one ("tell me when someone comments on my PRs", "open a rexompTab for each new Notion ticket"). One TOML file per trigger, its id the file name (`[a-z0-9_-]+`): `~/.config/rexomp/triggers/<id>.toml`, or `--project` for `triggers/projects/<project>/<id>.toml`, which replaces a global trigger with the same id. The core reloads them on change.
- `rexomp trigger list [--json]`: every trigger with its last run, last error and seen count, and the files that do not load.
- `rexomp trigger set <id> [--project]` with the TOML on stdin: validated (an invalid file is refused, nothing written), stamped with `v`, previous version kept. `rexomp trigger rm <id> [--project]`.
- `--temp` on `set` and `rm`: a temporary trigger for this project, in `triggers/projects/<project>/temp/<id>.toml`, replacing any trigger with the same id; it lives until the next master start of the project; a master that Rex reopens after its server restarted keeps it. `list` marks it temporary (`temp: true` in `--json`).
- Keys: `source` (required), `every` (`30s`, `2m`, `1h`; default `2m`), `action` (`notify`, the default: the master tells the user and proposes what to do; `spawn`: rexomp opens a rexompTab right away, without going through the master), and for `spawn` only `brief` (required), `title` and `type` (`Feat`, `Fix`, `Chore`, `Refactor`, `Docs`, `Test`, `Perf`), templates with `{field}` placeholders from the event.
- Sources and their fields:
  - `builtin:github.pr_review`: new reviews and review or issue comments by others on the user's open PRs in this repo (`gh`). Fields `number`, `title`, `url`, `pr_url`, `author`, `kind` (`review`|`comment`), `state`, `body`.
  - `builtin:github.pr_status`: one of the user's open PRs in this repo became ready (not a draft, review approved, every check passed) or has a failed check, once per PR, commit and status (`gh`). `notify` only (`spawn` is refused). Fields `number`, `title`, `url`, `branch`, `status` (`ready`|`failed`), `tab`.
  - `builtin:notion.assigned`: new tickets in the Issues plugin's Notion sources (set those up first, see Issues plugin). Fields `id`, `title`, `url`, `source`.
  - `builtin:command`: runs the key `command` (required, this source only) with `sh -c` in the main checkout; fires when its exit code or stdout changes from the previous poll (a non-zero exit is not an error). Fields `command`, `exit`, `output` (stdout trimmed), `title` (first non-empty output line, else `exit <code>`). `spawn` opens a rexompTab like `notion.assigned`.
- The first poll only records the events already there, so nothing old is posted.
```sh
rexomp trigger set pr-comments <<'EOF'
source = "builtin:github.pr_review"
action = "spawn"
brief = "Address the new {kind} by {author} on PR #{number} ({url}):\n{body}"
title = "Address review on PR #{number}"
type = "Fix"
EOF
rexomp trigger set ci-red --temp <<'EOF'
source = "builtin:command"
command = "gh run list --limit 1 --json conclusion --jq '.[0].conclusion'"
EOF
```

## Try (only when the user asks)
- `rexomp project script test init [--keep] [--timeout <s>]`: runs init.sh in a throwaway worktree of HEAD, streaming its output; removed afterwards unless `--keep`.
- `rexomp project script test deploy`: runs deploy.sh and checks its JSON against the deploy contract.

## Init script shape
Runs in each new worktree with `REXOMP_ROOT_PATH` (main checkout) and `REXOMP_WORKTREE_PATH`. Exit 0 means ready.
```sh
#!/bin/sh
set -e
cd "$REXOMP_WORKTREE_PATH"
cp "$REXOMP_ROOT_PATH/.env" .env 2>/dev/null || true
npm ci
```

Editor: rexomp runs `editor.command` directly, never through a shell, so a shell alias (`alias code=…` in `.zshrc`) or function is not seen. Check `setup detect`'s `editor`; when it reports a problem or the wrong program, set the absolute path, for example `rexomp config set editor.command /Applications/Zed.app/Contents/MacOS/cli` (find the target of an alias with `zsh -ic 'alias code'`). `editor.name` sets the button's label ("Zed", "VS Code", "Cursor") when the detected one is wrong.
