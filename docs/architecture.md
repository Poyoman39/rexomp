# Rexomp target architecture

Status: this document describes rexomp 1.x as built (1.31). Some sections still carry **[INFERENCE]** tags where a claim was never checked against the code or the tools.

Sources:

- **Study**: the rexomp study (v0.9.2, HEAD `e586551`). Code references look like `src/…:line`.
- **Spec**: the eclips porting spec. References look like `Spec §n`.
- **Rex**: `rex __internal skill`, `rex api list`, `rex api describe <method> --json` and `rex events --help`, checked against the installed Rex on 2026-11-30.
- **omp**: `omp://extensions.md`, `extension-loading.md`, `cli-reference.md`, `session.md` and `marketplace.md`, plus a probe run on omp 19.4.0 (§14.1).

Tags: **[verified]** marks a claim checked against the real tool. **[INFERENCE]** marks one that still needs checking.

---

## Table of contents

1. [Context, goals, non-goals](#1-context-goals-non-goals)
2. [Principles](#2-principles)
3. [What we keep, replace, drop](#3-what-we-keep-replace-drop)
4. [System overview](#4-system-overview)
5. [Fluidity and non-blocking](#5-fluidity-and-non-blocking)
6. [Memory](#6-memory)
7. [Spawn](#7-spawn)
8. [Wrap](#8-wrap)
9. [Other lifecycle commands](#9-other-lifecycle-commands)
10. [Sequence diagrams](#10-sequence-diagrams)
11. [Cargo workspace](#11-cargo-workspace)
12. [Errors, timeouts, logging, config, state, IPC](#12-errors-timeouts-logging-config-state-ipc)
13. [Layout engine](#13-layout-engine)
14. [omp integration](#14-omp-integration)
15. [Pane host and pty runner](#15-pane-host-and-pty-runner)
16. [Extension API](#16-extension-api)
17. [UI](#17-ui)
18. [Customizable dashboard](#18-customizable-dashboard)
19. [Onboarding](#19-onboarding)
20. [Testing, CI, release, platforms](#20-testing-ci-release-platforms)
21. [Migration plan and parity checklist](#21-migration-plan-and-parity-checklist)
22. [Risks and open questions](#22-risks-and-open-questions)

---

## 1. Context, goals, non-goals

### Context

There are two tools today:

- **rexomp 0.9.2**: Rust, about 6.1 k lines, 0 tests. It has a director omp agent, a Notion and worktree preview TUI, one tab per worktree with a Work pane, Zed-compatible worktrees and tasks, cargo-dist releases with self-update, and a proactive assistant.
  - Its control plane is weak. Reports are typed into the director pane with `rex send`, every view polls, and omp transcripts are scraped from a guessed path (Study §6, §8).
  - Its stated modular architecture exists only as one trait (Study §3).
- **eclips**: about 1,900 lines of bash plus a TS omp extension of about 400 lines.
  - It has the robust control plane: file inbox with exactly-once pings, extension hooks, a layout engine with column and reuse rules, a pty runner for services, a wrap with a point of no return, and resume (Spec §2–§8).
  - It is not maintainable as bash and not extensible.

Rexomp is rewritten so it **works like eclips** while keeping rexomp's goal of **extensibility**. eclips is archived once rexomp reaches parity (§21.3).

### Goals

1. **Core loop as the backbone**: spawn a rexompTab, it works, wrap writes a summary, a ping reaches the master, the master updates its memory (§6–§8). Each step must be at least as precise as eclips.
2. **Never block the user** (§5).
3. Reach eclips parity for roles, layout, services, inbox, wrap, respawn, reinit, dashboard and ask.
4. Keep rexomp's good parts: install, self-update, Zed compatibility, Work pane, button UX, personas, screensaver.
5. A real extension model: built-in Rust modules and external plugins in any language, behind the same traits (§16).
6. Testable by construction: a pure domain crate, fake adapters, TUI snapshots, and opt-in integration tests against a scratch Rex session.
7. macOS arm64 first; Linux supported (§20.4).

### Non-goals

- Notion, Slack or any tracker in the core. They become optional plugins later (§16.8).
- Replacing the editor, or putting an IDE in the TUI.
- Remote Rex hosts (`rex -S`). The design keeps everything behind the Rex port so they can be added later.
- Syncing config or code: no autosync, no LaunchAgent. Config is plain files the user manages himself (§3.3).
- Windows.
- A sandbox for plugins. Plugins are trusted code (§16.6).

---

## 2. Principles

Every section and sequence diagram is checked against these.

| # | Principle | Consequence |
|---|---|---|
| P1 | **Never block the user. Ultra fluid.** | The core speeds things up but never gates them. Interactive paths never wait on the network, a subprocess without a timeout, the core starting, or a plugin. Contention is never visible as a lock or an error. Details in §5. |
| P2 | **The core loop is the backbone.** | Spawn, wrap and memory get the most precise specs (§6–§8), are built first (§21), and keep their guarantees whatever plugins do (§16.4). |
| P3 | **IDs, never labels.** | Rex block, window and session IDs plus the recorded pane kind (Spec §8 lesson 4). Labels are only for display. `REX_BLOCK` is the only identity, and the session is resolved from it on every use. |
| P4 | **State lives on disk.** | State is schema-versioned with atomic writes, so a core crash or restart loses nothing. The core keeps no state that disk lacks. |
| P5 | **Event-driven, with a sweep as backstop.** | Push from Rex events, omp extension events and filesystem notify. Polling is only a low-rate safety net (for example the 15 s inbox sweep, Spec §8 lesson 11). |
| P6 | **The core knows no tracker.** | No Notion or Slack types, keys or flows in the core, CLI or TUI. Trackers come in through generic extension points (§16). One exception exists: the core's trigger scheduler has a built-in Notion source (`builtin:notion.assigned`, `Source::NotionAssigned` in `rexomp-domain`) that reads the `issues` plugin's Notion sources (`.agents/memory/decisions/product/triggers.md`, §16.9). |
| P7 | **Disabled means free.** | A plugin that is not enabled is not loaded, starts no process, shows no UI and needs no config. |
| P8 | **Zero-config first run.** | `rexomp` in any git repo inside Rex works on defaults. Setup is optional and never in the launch path (§19). |
| P9 | **No silent half-states.** | Every multi-step operation reports its pre-PONR refusal cleanly, reports its post-PONR failures one by one, and can be resumed (Spec §8 lessons 1, 5). |
| P10 | **Rexomp never writes repo files**, except through rexompTabs' normal coding work in their own worktrees, or in the main checkout for an in-place rexompTab (`spawn.worktree = false`, §7.9). | Memory, dashboard definitions, user scripts, prompts, caches and state live in rexomp's config and state dirs. Rexomp never writes the repo's `.agents/`, `.zed/`, `.rexomp/` or any other tracked or untracked repo file. The repo's `.rexomp/` (shared project config and scripts, §12.3) is only read, and its scripts run only once the user trusts them. The master, ask and trigger agents are always guarded from writing the main checkout (§14.4). Repo files are only read. |
| P11 | **No recompilation for user customization, ever.** | Everything a user customizes is data or a runtime-loaded process, hot-reloaded: dashboard definitions, sources, actions, CLI and omp commands, hooks, personas, project scripts, prompts. The widget set and extension points in the binary are generic enough that new panels or integrations never need a Rust change. A request that cannot be expressed is reported as a feature request; no agent ever edits rexomp's source. Only rexomp's own contributors recompile. |

---

## 3. What we keep, replace, drop

### 3.1 From rexomp

| Item | Fate | Evidence and reason |
|---|---|---|
| cargo-dist, shell installer, receipt-gated self-update | **Keep** | Study §7, §8 KEEP. The update check moves off the hot path (§20.3). |
| What's-new notice after an update | **Keep** | Study §7 |
| Thin `rex … --json` CLI adapter | **Keep**, extended with `rex events`, `api call` and `program_status` | Study §4; `knowledge/rex-omp.md` ("safer than the socket") |
| `git.rs`: porcelain-v2 parsing, merge-base fallback, worktree list | **Keep** (port with tests) | Study §8 KEEP |
| Zed compatibility: worktree location and `tasks.json` model with `create_worktree` hooks | **Keep**, as an option and an init source | Study §8 KEEP; §7.3, §16.3 |
| Work pane: task, agent todo, commits, status, PR, tasks runner | **Keep**, rebuilt on the shared TUI shell with event-driven data | Study §5 |
| Button UX: button replays its key, double-click, OSC 22 hover pointer, confirm modals, force escalation, spinner | **Keep** | Study §5, §8 |
| Rule: background work plus a message channel, never block the draw loop | **Keep**, generalized as P1 | `decisions/tech/responsive-ui.md` |
| `assistant::Source` trait, `Seen` dedupe, ignore items present on first enable, `max_prepared`, "prepared never commits" | **Keep** as generic core assistant policy over work sources (§16.3) | Study §3 |
| Ticket workflow as data (`on_start`/`on_finish`/`require`/`guide`/`comment_unless`) | **Replaced** by lifecycle hooks plus item links; the Notion-specific data moves to the Notion plugin | P6; §16.3 |
| Agent-consent protocol: `--yes` only after the user agreed; refuse when stdin is not a TTY | **Keep**, generic for plugin actions with `confirm = true` | Study §6 good #4 |
| Embedded, versioned omp files (no pollution of the user's omp dirs) | **Keep**, but loaded with `-e` instead of `--plugin-dir` | §14.1 (OQ-1, decided) |
| Personas | **Keep** as data files; plugins can add more | Study §3 |
| Screensaver | **Keep** as an optional module (cargo feature plus config) | Study §5 |
| Tab naming | **Replaced** by eclips `[Type] Title` for rexompTabs and `★ master`; every pane title states its kind as `<Type>: <title>` (`Master: <project>`, `rexompTab: <slug>`, `Subagent: …`, `Run: <label>`, `Dashboard agent: …`, `Rexomp: <pane>` for the panes running rexomp itself) | Spec §4.1; one naming scheme |
| `.agents/memory` practice | **Keep**; it becomes the format of the master's memory (§6) | Jonas's decision |
| First-start wizard and `rexomp setup` | **Replaced** by optional, resumable onboarding with plugin-contributed steps (§19) | Too complex to use |
| Notion everywhere (preview panel, `ticket` CLI, first start, config types) | **Moved**: the tickets list to the built-in `issues` plugin; the ticket workflow and `ticket` CLI will be added to it later | P6; §16.8 |
| Slack assistant source | **Moved** to a deferred plugin | §16.8 |
| Typing reports into the director pane (`rex send` + enter) | **Dropped** | Races with user typing; no ack, queue or persistence (Study §6.5); replaced by the inbox (§6.4) |
| Assistant hosted in the preview TUI | **Dropped** | Its lifetime is tied to a pane (Study §6.5); it now lives in the core |
| Polling every 2, 5 and 30 s | **Dropped** | P5 |
| Scraping omp jsonl at a guessed path | **Dropped** | The extension pushes the transcript path, status and todos (§14) |
| `update::run()` on every subcommand | **Dropped** | Latency and network on agent calls (Study §6.5) |
| Per-branch metadata in `git config branch.<b>.*` | **Dropped** | One schema-versioned store, owned by the core |
| "First file wins" config | **Replaced** by a layered merge (§12.3) | Study §4 |
| Single binary crate | **Replaced** by a Cargo workspace (§11) | Updates `decisions/tech/language.md` |
| macOS-only `open` | **Replaced** by `open` or `xdg-open` | Study §6.5 |

### 3.2 From eclips

| Item | Fate | Reference |
|---|---|---|
| Roles master, rexompTab and ask, each an omp with its own prompt and config (rexomp runs it as a child, §9.1; a master closes the panes opened beside it when omp exits) | **Keep** | Spec §2 |
| Gate: the extension does nothing without its role env | **Keep**, with `REXOMP_*` variables | Spec §5.2 |
| Ping delivery: claim by rename, watch plus 15 s sweep, first ping starts a turn and the rest are follow-ups | **Keep**, extended to several masters (§6.4) | Spec §5.2, lesson 11 |
| Subagent view panes keyed by session id; `advisor` excluded | **Keep** | Spec §5.2, lesson 18 |
| Named `bash` call rewritten into a service pane, with env injection and a double-wrap guard | **Keep** | Spec §5.2, lesson 17 |
| Ask write guard and end-of-turn git snapshot diff | **Keep** | Spec §5.2 |
| Layout: agent 60%, columns L and R, equalize, dashboard band 35%, reuse within 12 s, close at 15 s, reclaim by key | **Keep**, as pure functions (§13), with each column's width set once when it opens (an 18% agent column instead of the 60%, the band still 35%) and equal heights | Spec §4 |
| Spawn and wrap semantics, exit codes, PONR, cleanup order | **Keep**, with hooks added (§7, §8) | Spec §1.1, §2.4 |
| Respawn, reinit, init-wait, rename, ls, sync-main, ask | **Keep** | Spec §1.1, §2.6 |
| Model role resolution (only use `@role` if it exists) | **Keep** | Spec §2.1 |
| Prompt rules (master never codes, /rx-spawn is a handful of tool calls, silent start, …) | **Keep** | Spec §2.7, lesson 19 |
| Dashboard panels, width rules, row columns, colors, usage and deploy jobs, the deploy JSON contract | **Keep**, as ratatui panels and the scripts plugin | Spec §7 |
| Project scripts `init.sh`, `init-cleanup.sh`, `deploy.sh` with their JSON contracts | **Keep**, as the built-in `scripts` plugin | Spec §3.2, §7.3 |
| `memory.md`, `sessions/<slug>.md`, briefs, ping → read summary → update memory | **Keep the flow; change the storage** to the structured tree (§6) | Jonas's decision |
| `script -F`, perl shim, `stty` loop, `pgrep` | **Replaced** by the Rust pty runner (§15) | Lessons 2, 6, 7 |
| mkdir lock with a 60 s stale timeout | **Replaced** by queue-only intents with the core as sole committer, so there is no state lock at all (§12.5) | Lesson 14 |
| File signals between processes (`views/*.done`, `handoff/*`) | **Replaced** by core RPC, with a file fallback (§5) | Decision 2 |
| Bash dashboard loop | **Replaced** by the ratatui shell (§17) | |
| Install via `~/.local/share/eclips/<ver>` and a global `omp plugin link` | **Replaced** by cargo-dist and `-e <embedded package>` (§14.1) | Decision 4 |
| `_ECLIPS_TEST_AGENT_CMD` | **Keep** as `REXOMP_TEST_AGENT_CMD` | Spec §0 |
| `eclips-autosync` and its LaunchAgent | **Dropped** | Personal-project hack; config is files the user manages |

### 3.3 Dropped, with reasons

- **Autosync of config or code, LaunchAgent**: personal-project hack, per Jonas. It does not appear in the design, the phases or the parity checklist (except as a "dropped" row).
- **Single-master lock and relaunch refusal**: replaced by several masters per project; `rexomp` always starts one (§5.4).
- **Notion and Slack in the core**: P6. They return later as plugins (§16.8).

---

## 4. System overview

### 4.1 Processes

| Process | Started by | Lifetime | Role |
|---|---|---|---|
| `rexomp core` (one per project) | Any client, lazily, detached; never waited on | Until 10 min with no live session, no client and no running sub (§14.10) | Normal writer of state; event hub (Rex events, extension events, fs notify); layout executor; inbox notifier; scheduler for cached jobs (PR, usage, deploy, work sources); plugin host |
| `omp` with the embedded extension | `rexomp` (master), `_run rexomp_tab`, `_run-agent ask\|setup\|dashboard` (the ask and dashboard agents in their own tab, §18.6) | The pane's lifetime | The agent. The extension is a client of the core (§14) |
| An agent of any kind, as a sub | `rexomp _sub <id>`, in a detached Rex block | Until it is stopped, its caller closes, or a new start needs its place | Work handed over by another agent (§14.10) |
| `rexomp _pane <id>` (pane host) | Layout executor | The pane's lifetime | Runs the pane's child (view, pty runner, TUI), handles idle, handoff and close (§15) |
| `rexomp dashboard`, `rexomp work` | Pane host | The pane's lifetime | TUI clients (§17) |
| `rexomp <cmd>` CLI | User or agent bash | One shot | Client: runs effects, queues state as intents, reads the overlay (§5) |
| External plugin | Core, only if enabled | Supervised by the core | JSON-RPC over stdio (§16) |

### 4.2 Component diagram

```mermaid
flowchart LR
  subgraph Rex["Rex server"]
    RS[(sessions / windows / blocks)]
    RE{{rex events stream}}
  end
  subgraph Proj["one project"]
    CORE["rexomp core<br/>event loop · layout exec · inbox · scheduler · plugin host"]
    STORE[("state dir<br/>schema-versioned files + journal")]
    MEM[("memory tree<br/>markdown")]
    SOCK(["core.sock<br/>JSON-RPC, 0600"])
  end
  subgraph Panes["Rex panes"]
    M["omp master + ext"]
    W["omp rexompTab + ext"]
    A["omp ask + ext"]
    D["rexomp dashboard"]
    WP["rexomp work"]
    PH["rexomp _pane host<br/>view / pty runner"]
  end
  CLI["rexomp CLI<br/>(user / agent bash)"]
  PL["external plugins<br/>stdio JSON-RPC"]
  GIT[(git / gh)]

  CORE <-- "rex … --json<br/>rex events -s S --json" --> Rex
  CORE --- SOCK
  M & W & A & D & WP & PH & CLI -. "RPC: kick, subscribe, layout (fast path)" .-> SOCK
  M & W & A & D & WP & PH & CLI -. "append intents · read state + pending overlay" .-> STORE
  CORE -- "sole committer: apply intents" --> STORE
  CORE --> MEM
  CORE <--> PL
  CORE & CLI --> GIT
```

### 4.3 Roles and environment contract

Rexomp exports these variables. The extension and commands read them; eclips equivalents are noted.

| Var | Meaning | eclips |
|---|---|---|
| `REX_BLOCK` | Pane identity (set by Rex) | same |
| `OSC7577_TOKEN` | Set by Rex in a pane's first process; every `rexomp` command removes it from its environment, so no child has it (§9.1) | — |
| `REXOMP_ROLE` | `master`, `rexomp_tab`, `ask`, `trigger` (§16.9), `dashboard` (§18.6) or `sub` (§14.10) | `ECLIPS_ROLE` |
| `REXOMP_PROJECT` | Project id (§12.4) | `ECLIPS_PROJECT` |
| `REXOMP_STATE` | Project state dir | `ECLIPS_STATE` |
| `REXOMP_SLUG` | rexompTab slug | `ECLIPS_SLUG` |
| `REXOMP_MASTER_BLOCK` | Master anchor of the setup pane (`/rx-config`); its subagents and services open there | `ECLIPS_MASTER_BLOCK` |
| `REXOMP_PARENT` | The parent's slug, child rexompTabs only (§7.7); read by the memory guard | — |
| `REXOMP_ASK` | The ask agent's request id, the stem of its request file `asks/<id>.md`; `rexomp report` sends as `ask:<id>` (§7.7) | — |
| `REXOMP_TRIGGER` | The trigger id of a trigger agent (§16.9); `rexomp report` sends as `trigger:<id>` (§7.7) | — |
| `REXOMP_ANCHOR_BLOCK` | Layout anchor override | `ECLIPS_ANCHOR_BLOCK` |
| `REXOMP_ROOT_PATH`, `REXOMP_WORKTREE_PATH` | Paths given to scripts and the ask and trigger guards | same |
| `REXOMP_CLOSE_ON_APPLY` | Set in the template-upgrade dashboard agent's tab and in the onboarding tab that finishes staged templates: a successful `dashboard apply` with every template upgraded closes that tab (§18.6) | — |
| `REXOMP_BIN` | Absolute path of the running binary | — (eclips used `import.meta.dir`) |
| `REXOMP_SOCKET` | Core socket path | — |
| `REXOMP_RELAY` | Socket of the Codex runner that runs a few commands outside Codex's sandbox (§14.7); unset with any other agent and with full access | — |
| `REXOMP_AGY_PACKAGE`, `REXOMP_AGY_SANDBOX` | Set by the agy runner for its hook: the session's package, and `off` when agy runs without its sandbox (§14.8) | — |
| `REXOMP_SUBAGENTS` | Set for an agent that may start subs: it also delivers the inbox of its block (§14.10) | — |
| `REXOMP_NATIVE_REFUSAL` | What the hooks answer to a call of the harness's own subagent tool; unset where that tool is allowed (§14.10) | — |
| `REXOMP_SUB` | A sub's own id (§14.10) | — |
| `REXOMP_SUB_RIGHTS` | `limited` for a sub with fewer rights than a rexompTab: its `rexomp` commands and its guard read it (§14.10) | — |
| `REXOMP_TEST_AGENT_CMD` | Test hook that replaces omp | `_ECLIPS_TEST_AGENT_CMD` |

Rules (Spec lesson 3):

- The pane env is the Rex login env plus `PATH`, `HOME`, the XDG dirs and the `REXOMP_*` variables only. The config overrides `REXOMP_<SECTION>__<KEY>` of the process that opens the pane are among them, but for those §12.3 keeps out.
- Env is never written to disk.
- The state dir is `0700`.

---

## 5. Fluidity and non-blocking

This section is normative. Each other section names its degraded mode against it.

### 5.1 Rules

1. **The core speeds things up but is never a gate.** Every user-facing command and TUI starts at once and keeps working when the core is down, slow, restarting, or racing another core.
   - **Writes are queue-only** (OQ-4, decided). Clients never commit state themselves, whether the core is up or down.
     - A client appends each state change as an **intent**: an op file in `intents/`, written tmp + `fsync` + `link()`. Files are append-only and never overwritten.
     - The command returns as soon as the intent is on disk.
     - If the core is reachable, the client also sends `intents.kick`, so the core applies the intent within milliseconds. Otherwise the core's watch on `intents/` picks it up when it is back.
       - The kick connects, writes the notification with a 50 ms write timeout and returns. It sends no `hello` and waits for no reply.
       - So a kick never replaces an older core. The calls that wait for the core do (§12.7).
     - The core is the **only** committer (§12.5).
   - **Reads use a read-your-writes overlay**: on-disk state plus every pending intent, folded through the same pure reducer (`domain::reduce`) the core uses.
     - So `rexomp ls`, the dashboards and a `wrap` right after a `spawn` all see the pending change, with or without the core.
     - A read lists `intents/` and parses only the pending ones, usually none.
   - **External effects still run in the client**, immediately: `git worktree add/remove`, Rex tab and pane open and close, layout splits.
     - The intent records the effect **already done** (`RexompTabSpawned{…, worktree, block, window}`); it never asks for one.
     - Only state commits are queued.
   - **Core autostart**: when a client finds no core (socket connect fails), it spawns `rexomp core` detached (`setsid`, stdio to the log) and **never waits** for it.
     - Spawns are rate-limited by a `core.spawn` stamp: at most one per 5 s.
     - Repeated crashes back off up to 5 min (§12.1).
2. **Single writer, invisible to the user.**
   - Only the core commits. There is no state lock, so no client can ever find one frozen.
   - Intent ordering, idempotency and dedup are defined in §12.5.
   - **If the core keeps failing**: intents accumulate and nothing is lost.
     - Reads stay correct through the overlay.
     - Dashboards show `core offline · N pending` in dim in the header.
     - `rexomp core status` prints the pending count, the age of the oldest intent, the last crash and its log tail.
     - Pending intents never expire. The core applies them in order when it comes back.
3. **Two cores converge silently.**
   - Leader election is a non-blocking `flock` on `core.lock`, held for the core's lifetime and released by the kernel on death. This lock elects the leader; it never guards state.
   - The winner removes any stale socket, binds `core.sock` and is the only one to apply intents. The loser exits 0 without output.
   - Clients do not care which core wins: they only append intents.
4. **No network or subprocess call on an interactive path without a timeout and a cached last value.**
   - Every subprocess has a deadline (§12.1).
   - Network-derived data (PR state, usage, deploy, work sources) is always served from cache and refreshed in the background.
5. **Plugins never sit on launch, layout or input paths.**
   - Plugin data is cached. A slow plugin delays only its own panel, which shows its last data with a `stale` mark.
   - Blocking hooks are limited to spawn and wrap (§7, §8). Even there they have deadlines and their failure modes are fixed in advance.
6. **TUIs render from memory.**
   - Input, update and draw is a pure loop over the app state. Every IO goes through background tasks and messages.
   - The first frame comes from the on-disk caches.
7. **The extension never awaits the core in a handler.**
   - Core-bound messages are fire-and-forget, with a bounded in-memory queue (100 messages, oldest dropped) and a fallback to a detached `rexomp` CLI call (§14.3).
   - Everything that must happen in the handler is local: the `tool_call` rewrite, the ask guard, and ping claiming.

### 5.2 Latency budgets (p95, macOS arm64; omp startup and git or network time excluded unless stated)

Measured baseline: a `rex` CLI call takes 10–20 ms and `git rev-parse` about 5 ms **[verified]**.

| Path | Budget | How it is met |
|---|---|---|
| `rexomp` when a session for the project exists → app shows it | 100 ms | Read `masters.json` from disk, `rex session inspect`, then `rex -C <app> do session.select`. No core. |
| `rexomp` → omp as a child in the current pane | 150 ms | Local git, overlay read, `MasterStarted` intent, launch package already written, model roles from `cache/omp-roles.json` (§7.6). The session, tab and pane renames run on a thread of the master process, alongside omp's start. The dashboard panes are opened by a detached helper (`rexomp dashboard _panes`). |
| Dashboard panes visible after master launch | 500 ms | A detached helper measures the panes from the cached sources, runs the splits and queues the pane rows. |
| `rexomp spawn` returns | 500 ms + `git worktree add` + fetch (capped at 3 s) | Effects (worktree, tab) in the client, state as intents; init runs in its own pane |
| Append an intent | 5 ms | tmp + `fsync` + `link()`; `intents.kick` is fire-and-forget. **Measured in phase 4: about 8 ms** (15 ms for the whole CLI, minus about 7 ms of process start), over budget because of the file and directory `fsync`s; accepted for now |
| Overlay read (`ls`, a TUI refresh, preconditions) | 10 ms with ≤100 pending intents | State files + parse pending intents + pure fold |
| Intent applied by a live core | 50 ms | Watch on `intents/` plus `intents.kick` |
| rexompTab visible | 300 ms after `worktree add` | One `rex window new` |
| Subagent pane visible after `agent_start` | 500 ms | Extension fire-and-forget, core layout |
| Key → frame in any TUI | 16 ms | No IO on the UI thread |
| TUI first frame | 50 ms | Rendered from caches |
| Ping delivered to an idle master | 1 s with the core; 15 s by sweep without it | Core push; watch plus sweep fallback |
| Extension handler, synchronous part | 5 ms | Local only |
| `rexomp wrap` total | bounded: 5 s gh deadline + git | Network failure warns and continues (§8) |

### 5.3 Degradation by component

| Component down or slow | Effect on the user | Mechanism |
|---|---|---|
| Core down or restarting | None visible for commands: they append intents, and reads overlay them (§5.1). Dashboard and Work pane show `core offline · N pending` in dim and keep rendering state, intents and caches. Subagent and other panes are opened by the client or a detached helper, and the pane rows are queued. | Queue-only writes, overlay reads, file watch, inbox sweep |
| Core keeps crashing | Same as above, plus `rexomp core status` and `rexomp doctor` show the pending count and the last crash. Nothing is lost; everything applies in order when a core stays up. | Autostart backoff (§12.1) |
| Two cores race | None | `flock` election (§5.1 rule 3) |
| Rex slow | Layout steps are retried by the executor; commands that need a Rex answer (spawn's `window new`) wait up to 3 s, then print a hint and leave the rexompTab `active` with no pane, which `respawn` repairs | Per-call `--timeout 3s` |
| gh or network missing | PR columns show `-`; wrap warns and continues (§8) | Cache plus timeout (Spec lesson 9) |
| Plugin slow or crashed | Its panel shows `stale` or `plugin crashed`; non-required hooks are skipped with a warning | Supervisor (§16.6) |
| omp extension not connected to the core | Pings by sweep; status falls back to Rex `program_status` (§14.3) | |

### 5.4 Several masters, always start one

- A project may have several live masters: tabs in one session, or masters in several sessions.
  - Each master registers in `masters.json` as `{id, block, rex_session, window, pid, session_file, started_at, last_active_at}`.
  - There is no exclusive ownership of the master role and no "already running" refusal.
- **`rexomp [--agent k] [--model m] [--effort e]` always starts a fresh master.** It never focuses an existing one, and refuses only an agent that cannot run (§14.9). The flags apply to this master only.
  1. Inside a Rex pane: turn this pane into a master.
     - It starts a fresh omp session, like omp.
     - omp's session lease moves a second writer to a sibling file anyway (`session.md`).
  2. Outside Rex: run `rex new <project> -c <root> --json -- rexomp master [--agent k] [--model m] [--effort e]`, then select it in the app. `--agent` is also passed when a config key names the agent.
- **`rexomp master [--agent k] [--model m] [--effort e]`** always starts a fresh master in the current pane. This is how to open a second master on purpose.
- **`rexomp resume [--model m] [--effort e]`** is `rexomp` resuming instead: it resumes the session this pane had, else the most recent master session, whose file exists and that no live master holds, whichever pane it was resumed in (§9.1), else starts a fresh one (outside Rex the new session runs `rexomp resume`). In the pane of an ask, dashboard, trigger or setup agent that Rex stopped, it reopens that agent instead. It keeps the master's recorded agent, model and effort; `--model` and `--effort` replace the recorded value, and there is no `--agent` (§14.9).
- Each master tab gets its own stack of dashboard panes (§13.3).
- Subagent, setup and service panes anchor at the master that opened them. The ask and dashboard agents open in their own tab instead (§9, §18.6).
- Pings go to exactly one master (§6.4). A sub's answer goes to the master that started it (§14.10).
- Memory writes from several masters are serialized and merged (§6.5).

---

## 6. Memory

Memory is the product's centerpiece: the master learns from every rexompTab it spawns. The eclips flow stays as it is. Storage moves from one `memory.md` to rexomp's structured layout.

### 6.1 Model

| Kind | File(s) | Writer | Readers | Lifetime |
|---|---|---|---|---|
| Index | `README.md` | **core** (generated after every write) | everyone; injected into the master's prompt | always current |
| Requirements | `requirements.md` | master | all agents | updated in place |
| Open questions | `open-questions.md` | master | all agents | an item is removed when answered (the answer becomes a decision) |
| Product decisions | `decisions/product/<kebab>.md` | master | all agents | one decision per file, rewritten when the decision changes |
| Tech decisions | `decisions/tech/<kebab>.md` | master | all agents | same |
| Knowledge | `knowledge/<kebab>.md` | master | all agents | facts about tools or the codebase ("Observed with …") |
| In flight | `work/in-flight.md` | **core** (generated from the registry) | master, dashboard | one line per active rexompTab |
| Done log | `work/done/<YYYY>-W<ww>.md` | **core** (appends at wrap commit) | master | one line per wrap, one file per ISO week |
| Wrap summaries | `summaries/<slug>.md`; a child's `summaries/<parent>/<child>.md` (§7.7) | rexompTab (before `wrap`) | master (on ping), or the parent for a child; respawn | kept; moved to `summaries/archive/` after 90 days |
| Briefs | `briefs/<slug>.md`; a child's `briefs/<parent>/<child>.md` | master (`/rx-spawn`), or the parent for its children | rexompTab | moved to `summaries/archive/<slug>.brief.md` at wrap |
| History | `.history/<path>/<UTC-ts>-<sha8>.md` | core (on every overwrite or delete) | humans, merge | last 50 versions per file |

File formats follow rexomp's `.agents/memory` conventions (verified in the repo):

- One idea per file, kebab-case file name, no front matter.
- First line `# Title`. For decisions, a paragraph starting `Decided:`. For knowledge, `Observed with <tool> <version>:` or plain facts.
- Facts only: no session narratives and no work logs outside `work/`.
- The README lists every file in sections that mirror the tree, one line each: a link plus the first sentence, truncated to 100 characters. It skips the children's subfolders `briefs/<parent>/` and `summaries/<parent>/`.

The summary format comes from eclips `/wrap` (Spec §1.2):

- Line 1: `Result: success|cancelled|error`.
- Then at most 5 paragraphs: goal, done, decisions, where the work landed, remains.
- Last line: `omp session: <id>`, the current session of the agent, whichever it is: `ANTIGRAVITY_ROOT_CONVERSATION_ID`, `CODEX_SESSION_ID`, `CLAUDE_CODE_SESSION_ID` or `PI_SESSION_ID`.
- `wrap` validates it before the PONR (§8.2).

### 6.2 Location

**Decided: memory lives only in rexomp's private per-project state dir, `$XDG_STATE_HOME/rexomp/<project-id>/memory/`.** It is never in the repository and never committed (invariant P10).

- Rexomp is a local tool. It never writes the repo's own `.agents/` or any other repo file.
- Agents may **read** the repo's `.agents/memory/` like any project file. It is the team's memory, maintained by rexompTabs in their PRs as AGENTS.md requires, and it stays separate from rexomp's memory.
- Side benefits: the main checkout never becomes dirty (a dirty checkout would block `sync-main`, Spec §1.1), and the private memory may hold personal context that a public repo must not (AGENTS.md "no personal information").

### 6.3 How agents consume memory

- **Master**: the prompt rendered at launch appends the memory index and the in-flight list (both small). Files are read on demand with normal read tools.
  - The master still starts silently, with no initial turn (Spec lesson 19).
  - The index is re-injected after each memory write: on `memory.changed` the extension sends a `nextTurn` custom message with `display: false`, the index capped at 2 KB (`capIndex`), so the prompt is not stale **[verified: `reinjectIndex` in `omp-extension/rexomp.ts`, `capIndex` in `omp-extension/lib.ts`]**.
- **rexompTab**: gets its brief. `/rx-spawn` copies the relevant memory lines into it, as in eclips, and the brief gives the memory path for on-demand reads. rexompTabs never write memory, except a parent writing its children's briefs (§7.7); their summary is their contribution.
- **Ask**: reads only. The ask guard (§14.4) blocks writes into the memory dir as it does for the repo.
- **Trigger agent**: reads only, under the same guard as ask (§14.4).
- **Plugins**: `memory/read` and `memory/propose` capabilities (§16.3). A proposal reaches the master as an inbox message. Plugins never write memory directly, so the master stays the only semantic writer.

### 6.4 Flow and pings (exactly-once with several masters)

The inbox is generic. Messages are `inbox/new/<ulid>.json` holding `{id, kind: "wrap"|"item"|"proposal"|"plugin"|"report"|"tell"|"sub", from, text, ref}`. A wrap ping is `kind: "wrap"` with `ref = summaries/<slug>.md`. This inbox is the masters'. A rexompTab with children, or with a parent, also has its own inbox `inbox/tabs/<slug>/` with the same layout and rules, its block in place of the master's (§7.7). With subs, two more kinds of inbox work the same way: `inbox/subs/<id>/`, a sub's, and `inbox/agents/<block>/`, for the answers a caller that is no rexompTab gets (§14.10).

**Delivery rule: claim by atomic rename, with staggered notification.**

1. The writer (wrap, the assistant, a plugin, a trigger, §16.9) creates the message: tmp file, then rename into `new/`.
2. The core notifies the **preferred master** first (the most recently active live one), then the other live masters 2 s later. The notification is `inbox.available`. The delayed one carries the pending count at send time, and is not sent when nothing is pending any more.
3. Each master's extension that sees a message tries `rename(new/X, claimed/<master-id>/X)`. Exactly one rename succeeds. Losers do nothing.
   - The same claim runs from `fs.watch(new/)` and from a 15 s `ctx.setInterval` sweep, so delivery works with the core down (Spec §5.2).
4. The winner calls `pi.sendUserMessage("REXOMP-PING <id> <text>", …)`. Options follow eclips: if `ctx.isIdle()` the first message starts a turn with `attribution: "agent"`; the rest use `deliverAs: "followUp"`.
   - Once the conversation shows the message: rename `claimed/<m>/X` → `done/X`. omp drops what it queued when the conversation changes, so an accepted send is not a delivery.
   - On a send error: rename back into `new/`.
5. **Recovery**: if a claim sits in `claimed/<m>/` and master `m` is dead (pid gone or block closed), the core or any live master's sweep searches that master's transcript (`session_file`) for `REXOMP-PING <id>`.
   - Found → `done/`. Not found → back to `new/`.
   - The core runs it on its sweep thread, one sweep at a time. It lists the claims first and reads nothing when there are none. It searches the last 4 MB of the transcript first, and reads the whole file only for an id it did not find there. Then it removes `claimed/<m>/`.
   - A master's extension recovers its own block's claimed and held messages at open the same way: no read when it has none, then the last 1 MiB, then the whole file only when an id is missing.
   - This closes eclips' gap, where a crash between claim and send lost the ping. The result is effectively exactly-once **[INFERENCE: the user message text is persisted verbatim in the jsonl; verify in phase 4]**.
6. With no master alive, messages wait in `new/` until the next master opens.
7. **Opening starts no turn** (`inbox.on_open = "hold"`, the default): the messages waiting at open are claimed into `held/<m>/` and appended to the context with `sendMessage(…, { deliverAs: "nextTurn" })`, which adds them without a turn; a one-line notice (excluded from the context) says how many. They move to `done/` when the next turn starts. The dashboard header shows `N pending · i deliver`; `i` (`dashboard deliver-inbox`) drops `held/<m>/.deliver`, and the master starts a turn for them. Recovery keeps a held message held when the resumed transcript has it, else returns it to `new/`. Messages arriving after open are delivered live as above. `"deliver"` restores live delivery at open.
8. **A ping follows the conversation the user sees.** `/new`, `/resume` and the like change it inside the agent's TUI. omp and Claude Code handle it in their extension (§14.3, §14.5). For Codex and agy (§14.7, §14.8) the runner follows `sessions/<block>.json`, `{"id", "transcript"}`:
   - The runner writes it at launch and removes it at exit. The hook writes it when the user takes a turn in another main conversation; for agy the runner also writes it from agy's log. It is written tmp then rename, and only when it differs. It needs no core.
   - The runner watches it, and reads it again at each sweep and when the agent exits. On a new id: pings the old transcript shows go to `done/`; those still queued in the old conversation are taken back into `new/`; the new transcript is reported as at launch, so resume, restart, model, tokens and todo use it; then delivery goes on in the new conversation. If taking back fails, every claim goes back to `new/`: a ping twice rather than never.
   - On a new transcript with the same id, only the transcript is reported: the queue belongs to the conversation.
   - A ping a turn took but that the old transcript does not show yet stays claimed, and that transcript is still searched.
   - A subagent's conversation is never followed.
9. **An unread ping is logged.** A ping that stays claimed while the agent is idle for 2 minutes is logged once, in `logs/codex.log`, `logs/agy.log` or `logs/inbox.log` (omp, Claude Code). For Codex and agy, idle comes from the core: without it, no warning.
10. A respawned rexompTab resumes its session with no first message: the respawn note joins its context silently (`rexomp_tab.respawn_note = "silent"`; `"message"` sends it, starting a turn).

**What the master does on `REXOMP-PING <id> wrap …`** (prompt rule, kept from eclips Spec §2.5 and adapted to the tree):

1. Read the summary.
2. Fold durable knowledge into the tree: new or changed decisions, knowledge, requirements, and answered or new open questions. **Never append logs**: the done log is written by the core.
3. Tell the user in one or two lines.

### 6.5 Writes, concurrency, compaction

- Agents write memory only through `rexomp memory`:
  - `get <path>` prints the content with a `rev: <sha8>` header;
  - `put <path> --base <rev>` takes content on stdin;
  - `rm <path> --base <rev>`;
  - `mv <a> <b>`.
- The master's extension blocks `write`, `edit` and `ast_edit` calls targeting the memory dir, with a message pointing to `rexomp memory`. The guard reuses `writeTargets` from the ask guard.
- **Serialization**:
  - `put` appends an intent `MemoryPut{path, base, content}` (§5.1), where `base` is the content the write started from (absent for a new file), so the core can merge without the history. Only the core writes the file.
  - `get` and the rev check read the **overlay**: disk plus pending intents.
  - If `--base` is not the overlay's current rev, the client runs the 3-way merge against the overlay: base = history version `<rev>`, ours = current, theirs = new.
    - A clean merge is queued and printed as `merged with concurrent change`.
    - A conflict exits 2 and prints conflict markers. The agent resolves them and retries with the new rev.
  - The core re-checks the base at apply time. Two clients can queue against the same overlay in the same instant, for example two masters with the core down.
    - If the base moved, the core merges again.
    - If that merge conflicts, the core keeps the current file, saves the losing version as `memory/.conflicts/<path>.<op-id>.md`, and posts an inbox message (`kind: "proposal"`) asking the master to reconcile.
    - Nothing is ever lost.
  - So two masters never overwrite each other's edits. Every overwrite first snapshots into `.history/`.
  - While the core is down, the markdown files on disk lag behind pending puts. `rexomp memory get` and the index the master gets read the overlay, so agents see the current content.
  - `rexomp memory get` and `memory ls` read the generated files (the index, in flight) from disk. They compute them only when a pending intent changes memory or the rexompTabs, or when the file is missing.
- **Create-only files are written by their producer, not queued**: briefs, wrap summaries, asks, inbox messages, intents and logs.
  - They are never read-modify-written, so they need no serialization.
  - The memory guard allows a rexompTab to write exactly `memory/summaries/<its slug>.md` (a child, which the guard knows from `REXOMP_PARENT`: `memory/summaries/<parent>/<its slug>.md`), and nothing else in the memory dir. A parent writes its children's briefs through `rexomp spawn` or `rexomp memory put`.
- **Size control**, enforced by `put` warnings and the prompt:
  - a decision or knowledge file ≤ 1,500 characters;
  - `open-questions.md` ≤ 30 items;
  - `requirements.md` ≤ 60 lines;
  - an index line ≤ 100 characters;
  - done-log files are per week, and the index shows only the last 2 weeks.
- Over budget, `put` still succeeds with exit 0 and a warning, and the next ping prompt adds "memory over budget: compact <file>". There are no ever-growing files.

### 6.6 Migration from eclips

eclips support was removed after the cutover; Jonas was its only user.

### 6.7 Extension points

- `memory/read` and `memory/propose` (§16.3).
- Notification `memory.changed {path, rev}` to subscribed plugins and the dashboard.

---

## 7. Spawn

### 7.1 Command

`rexomp spawn <slug> <brief-file> [branch] [--type T] [--title X] [--agent K] [--model M] [--effort E] [--prepared] [--issue <url>] [--base B] [--parent --yes]`

Role: master or ask (ask may suggest it but not run it; enforced by role check = master). A rexompTab may spawn only its own children, with `--parent` (§7.7); without `--parent` it is refused. Called by `/rx-spawn`, whose rules are kept: a handful of tool calls, no code reading, no research, no subagents and no questions (Spec §1.2). `/rx-spawn` no longer writes the in-flight line, because the core generates it.

`--agent K` (`omp`, `claude`, `codex` or `agy`) chooses the agent of this tab; unset, the config does (§14.9). `--model` is a model of that agent and `--effort` one of its effort levels.

`--base B` takes a local branch as is, else `origin/<B>` (fetched when not cached), and refuses a branch that exists in neither place; this check runs before the `pre_spawn` hooks. The base is recorded and used as the worktree's start.

### 7.2 Preconditions and refusals (exit 1, nothing created)

All of these are local and finish in under 50 ms.

1. Inside a project (§12.4).
2. Slug matches `^[a-z0-9][a-z0-9._-]*$`. The brief file exists and is non-empty.
3. Branch:
   - Default from `spawn.branch_template`, which defaults to `"{slug}"` as in eclips (rexomp used `<type>/<id>-<slug>`; set the template for that).
   - Must pass `git check-ref-format --branch`.
4. Type, case-insensitive and canonicalized, from `Feat Fix Chore Refactor Docs Test Perf`.
   - Else the canonical type of a branch prefix `x/…`, else `Chore` (Spec §1.1).
5. Title gets its first character upper-cased. Default: slug with `-_.` turned into spaces.
6. A master block exists: the caller's `REX_BLOCK`, or the preferred master.
7. Refuse if: slug already `active`, the worktree path exists, or the branch is already checked out in another worktree. With `--parent`, also the parent refusals of §7.7.
   - An existing branch is **reused**, not refused (rexomp 0.15 `worktree-existing-branch.md`): a local branch is checked out as is; a branch only on origin (a colleague's) is fetched and checked out as a local branch tracking `origin/<branch>`. Only a branch that exists nowhere is created from the base.
8. `pre_spawn` hooks (§16.4):
   - They may veto with a reason, or amend `title`, `type`, `links` or extra brief text.
   - Deadline 2 s each. A non-required hook that times out is skipped with a warning. A required hook that times out or fails refuses with exit 1.
9. The chosen agent is installed, when `--agent` or a config key names it, and has the level given with `--effort` (§14.9). These checks come before the `pre_spawn` hooks.

### 7.3 Worktree location (OQ-3, decided)

| Policy | Path | Origin |
|---|---|---|
| `sibling` | `<dirname root>/<project>-<slug>` | eclips |
| `zed` | `<git.worktree_directory or ../worktrees>/<project>/<branch>/<project>`, from `.zed/settings.json` then `~/.config/zed/settings.json` | rexomp `decisions/product/worktree-location.md` |

**Decided**:

- Default `auto`: use Zed's location when the project's `.zed/settings.json` defines `git.worktree_directory`, else the eclips sibling `../<repo>-<slug>`.
- `worktree.location = "auto"|"sibling"|"zed"` (plus an optional explicit `worktree.dir`) can **always** override this in rexomp's config, globally or per project (§12.3).
- The wrap removal guard (§8.3) always compares against the path recorded at spawn, whatever the policy.

### 7.4 Steps (effects in the client, state as intents)

An in-place rexompTab (§7.9) skips steps 2 and 3 and the init of step 7.

1. Copy the brief to `memory/briefs/<slug>.md` unless it is the same file.
2. Fetch, if the base is remote, with a **3 s deadline** each: for a branch that is not local, first `git fetch origin <branch>`; if `origin/<branch>` exists (fetched or cached), it is tracked. Otherwise `git fetch origin <base>`; on failure or timeout, warn and branch from the cached ref.
   - Base: `origin/HEAD`, then `origin/main`, then `origin/master`, else the local default branch (Spec §0).
3. `git -C <root> worktree add --quiet` with `--no-track -b <branch> <wt> <base>` (new), `<wt> <branch>` (local branch reused) or `--track -b <branch> <wt> origin/<branch>` (remote-only branch). On failure, refuse with exit 1 and remove the brief copy.
4. Queue `RexompTabSpawned{slug, type, title, branch, branch_preexisting, base, worktree, links, prepared, model, effort, defaults, created_at, status: active, tab: opening}`. `branch_preexisting` is true when the local branch existed before spawn. It records the worktree effect of step 3.
5. Open the tab, as an effect in the client:
   - `rex window new -s S "[Type] Title" --focus=false --json -c <wt> -- <env…> rexomp _run rexomp_tab <slug> [--model M] [--effort E]`, with what the flags named.
   - Read `.block_ids[0]` and `.window_id`, then queue `RexompTabRexTab{block, window, rex_session}`.
   - The block label `rexompTab: <slug>` is cosmetic (P3).
   - If the Rex call fails, keep the rexompTab `active` with `tab: none`, print `rexomp respawn <slug>` as the fix, and exit 0, because the worktree exists.
6. Print `spawned <slug>: [Type] Title, branch B from BASE, worktree WT` and **return**. Exit 0.
7. Then, still in the CLI and only when the Rex tab opened:
   - init: the CLI resets the init files and opens the Init pane (§7.5);
   - `post_spawn` hooks run synchronously, best effort; their warnings are printed.
   - The rexompTab's info band (Work pane, §13.3) is opened by the rexompTab's own launcher (`rexomp _run rexomp_tab`) when `work_band` is on.

### 7.5 Init

- Init sources run in order, each producing a command for the Init pane:
  - the `scripts` plugin's `init.sh`;
  - Zed `create_worktree` tasks, when enabled;
  - plugin `init` hooks.
- No source means no Init pane, and `init-wait` exits 0 with `rexomp: no init for P`.
- The Init pane is kind `init`, column R, anchored at the rexompTab block. It runs the pty runner (§15) with `REXOMP_ROOT_PATH` and `REXOMP_WORKTREE_PATH` (and the Zed variables for Zed tasks).
- State lives in `inits/<slug>/`: `log`, `log.1`, `exit`, and `meta.json` holding `{retries, restarting, runner_pid, child_pgid}`.
- The rexompTab agent runs `rexomp init-wait` before running anything (prompt rule, Spec §2.7).
  - It waits for `exit` while `restarting` is false, by core notification or file watch.
  - It prints `init exited with N` and the last 30 log lines with `\r` stripped, and exits with the init's code.
  - This is the agent waiting, not the user.

### 7.6 Model role and prompts

- Agent: chosen as in §14.9. The model rules below are omp's; the other agents' are in §14.5, §14.7 and §14.8.
- Model: `--model` override, else the recorded one (§14.9), else `@rexomp-tab`, but only if that role exists in `omp config get modelRoles --json`.
  - The launcher caches the role list in `$STATE/cache/omp-roles.json`. It asks omp again when the working directory, `PI_CODING_AGENT_DIR`, `PI_CONFIG_DIR`, `PI_CONFIG_FILES`, or the size or mtime of the global or project omp config files changed, or after 10 min. A role added through another omp layer can take up to 10 min to be seen.
  - A failed or non-JSON answer is not cached.
  - Config `models.rexomp_tab` can map it to another name, for example `@eclips-tab`; `models.child_tab` does it for children.
- Effort: a level at the end of the model (`opus:high`), or `--effort`, passed as `--thinking`, which wins over it.
- rexompTab first message: the brief itself, read from the overlay, with how to re-read it (`rexomp memory get briefs/<slug>.md`); if the brief is missing, a pointer to that command (Spec §2.2).
- The prompt is the embedded `rexomp_tab.md`, rendered with `{{user_name}}`, `{{language}}`, persona and paths into `$STATE/prompts/rexomp_tab/<slug>.md`, then passed to `--append-system-prompt`. Each tab has its own file, so two that start together never read each other's; the wrap cleanup removes it.
- `--prepared` adds the rexomp rule: never commit, push, open a PR or write to external systems.

### 7.7 Child tabs

A rexompTab spawned by the master can split its work into child rexompTabs, typically one per PR, so the user sees which PR holds what. Tabs without a parent behave exactly as before.

**Creation**

- `/rx-spawn <goal>` run inside a rexompTab (`REXOMP_ROLE=rexomp_tab`) creates a child of that tab, whether the user or the agent starts it. A tab whose prompt names a parent stops there (the CLI's `ParentIsChild` refusal backs this up).
- The agent writes the brief to a draft file, then asks the user's approval with omp's `ask` tool, showing the slug, type, title, branch, base, the agent when the user named one, and a brief summary.
- Once approved it runs `rexomp spawn <slug> --brief <file> --type T --title "…" --parent --yes [--base B] [--agent K] [--model M] [--effort E]`. `--parent` needs role `rexomp_tab`; the parent is `$REXOMP_SLUG`, stored as the child's `parent` field (§12.5). The brief is filed at `briefs/<parent>/<child>.md`.
- The CLI requires `--yes` with `--parent` but cannot verify the consent: the approval is a prompt rule.
- Spawn otherwise follows §7.4. The child's pane gets `REXOMP_PARENT` (§4.3), and its prompt the variables `{{parent}}`, `{{brief}}` and `{{summary}}` (§14.2).

**Agent, model and effort**: those of the settings role `child_tab`, each falling back to `rexomp_tab` (§14.9); a child does not inherit its parent's. The approval shows the agent when the user named one.

**Base**: `origin/main` by default. `--base <branch>` (the parent's or a sibling's branch) stacks the child on it. The base is recorded in the child's `base` field.

**Limits** (refusals of §7.2, exit 1, nothing created):

- the parent is unknown (`ParentUnknown`) or not active (`ParentNotActive`);
- the parent is itself a child (`ParentIsChild`): depth is one level, and the child is told `only a tab spawned by the master can have children; ask your parent with rexomp report`;
- the parent already has 6 active children (`TooManyChildren`);
- `--parent` without `--yes` (`ParentNeedsYes`).

**Inbox routing**

- Each tab's inbox is `inbox/tabs/<slug>/` with `new/`, `claimed/<block>/`, `held/<block>/` and `done/`: the masters' layout and exactly-once protocol (§6.4).
- The tab's extension starts its inbox at `session_start` (§14.3), like a master: recovery, hold at open (`inbox.on_open`, passed to the tab as for a master), watch and 15 s sweep. It acts only on `inbox.available` notifications whose `tab` is its slug. A turn starts when the agent is idle, else the ping is a follow-up. The held notice does not mention the dashboard's `i` key, which delivers only the masters' inbox.
- Ping text in a tab's inbox names the sender: `REXOMP-PING <id> <kind> from your parent tab <p>: <text>` when `from` is `parent:<p>`, `REXOMP-PING <id> <kind> from the master: <text>` when `from` is `master`, else `REXOMP-PING <id> <kind> from your child tab <from>: <text>`. It still starts with `REXOMP-PING <id>`, so recovery is unchanged.
- A child posts to its parent's inbox, never to the masters':
  - its wrap ping (`kind: "wrap"`, `ref = summaries/<parent>/<child>.md`);
  - `rexomp report "<text>"` (`kind: "report"`, `from` = the child's slug): PR opened or merged, blocked or a question, plan change.
- `rexomp tell <child> "<text>"` posts to the child's inbox (`kind: "tell"`, `from = "parent:<slug>"`), shown as coming from the parent. Only the child's parent may run it; it needs no approval.
- The master (`REXOMP_ROLE=master`) may also run `rexomp tell <slug> "<text>"` to any active rexompTab (`kind: "tell"`, `from = "master"`), for example to merge or fix a PR after a `builtin:github.pr_status` trigger (§16.9) and the user's yes.
- From a tab, both run in an active rexompTab's pane. Refused with exit 1: a report from a tab without a parent, or from any role but `rexomp_tab` and `ask` (`report runs in a child rexompTab (to its parent) or an ask agent (to the master)`); a tell from a tab that is not the child's parent (or the master), to an unknown or wrapped tab; empty text.
- The master sees the children (`rexomp ls`, dashboard) but receives nothing from them. Only the parent's wrap pings the master.

**Ask agents report to the master**

- `rexomp report "<text>"` from an ask agent (`REXOMP_ROLE=ask`) posts to the masters' inbox (`kind: "report"`, `from = "ask:<id>"` with `<id>` from `REXOMP_ASK`, or `from = "ask"` for an ask started without it) and prints `reported to the master`. It waits there until a master delivers it, like any master ping. The ask prompt uses it when the user wants the master to act (for example spawn the change), with a self-contained message, never omp peer messaging.
- The master's ping names the ask and its request: `REXOMP-PING <id> report from ask <ask-id> (its request: <state>/asks/<ask-id>.md): <text>` (`from ask` alone without an id). The master acts on it like a user request.
- One-way: there is no reply route. An ask has no record in rexomp's state and its extension delivers no inbox, so a `tell` to it would need a new inbox, delivery and cleanup for agents that can close at any time; the result of the hand-off (a spawned rexompTab, the master's answer) is already visible to the user.

**Images in a text for another agent** (`src/cli/attachments.rs`)

- `ask`, `setup`, `dashboard edit`, `spawn --brief`, `sub`, `sub send`, `report`, `tell` and `memory put summaries/…` check the text before anything is created. The agent that gets it has none of the sender's attachments.
- The refusals below hold where the text starts work. In `report`, a missing image is only a warning on stderr; in `memory put`, a token is too. Agents often name a screenshot they already deleted, and that must not block a report or a wrap.
- Exit 2, with what to do, for a token whose path the text does not give: omp's `$$IMG<n>$$`, `$$VID<n>$$`, `$$AUD<n>$$` and `$$ATT<n>$$` (also as bash writes them between double quotes, where each `$$` is a process id), `[Image #<n>]` of Claude Code and Codex, and omp's `local://` image paths.
- An image (png, jpg, jpeg, gif, webp) named by absolute path in `/tmp`, `/var/folders`, `$TMPDIR`, Claude Code's `image-cache` or agy's `brain` is copied to `attachments/<hash>.<ext>` and the text names the copy: macOS clears those folders. One that does not exist is refused with exit 2. An image anywhere else keeps its path.

**Trigger agents report to the master**

- `rexomp report "<text>"` from a trigger agent (`REXOMP_ROLE=trigger`, §16.9) posts to the masters' inbox (`kind: "report"`, `from = "trigger:<id>"` with `<id>` from `REXOMP_TRIGGER`, or `from = "trigger"` without it) and prints `reported to the master`. The trigger prompt uses it for milestones and a final self-contained summary.
- The master's ping is `REXOMP-PING <id> report from trigger agent <trigger-id>: <text>`. The master relays it to the user in one line, in their language, and neither acts on it nor delegates it unless the user asks.

**Cascade wrap** (§8): wrapping a parent wraps its active children in the same run.

1. Every check of §8.2 runs first on the whole batch, the parent and each active child (a child whose wrap is already committed is resumed instead): summary, PR, uncommitted, unpushed, `pre_wrap` hooks. Every summary, the parent's included, must mention every child slug, wrapped children too.
2. One refusal blocks the whole batch: the output lists one `<slug>: <reason>` line per problem, the exit code is the highest among them, and nothing is touched.
3. Then each child wraps: with its own result when it has a summary; else `cancelled`, with a summary rexomp writes first: `Wrapped with its parent <p>; work not finished here.` Its ping goes to the parent's inbox, like any child's.
4. Then the parent wraps. Its ping to the master covers the batch. Failed post-PONR steps of every tab add up to exit 3.

**Memory** (§6.1): children's files are `briefs/<parent>/<child>.md` and `summaries/<parent>/<child>.md`. The generated index does not list these subfolders. The parent may write its children's briefs. At wrap a child's brief is archived flat, as `summaries/archive/<child>.brief.md`.

**Display** (§17):

- A child's tab is named `↳ [Type] Title`. Spawn and respawn move it right after its parent's tab with `rex window move -s S W --after P`; if that fails, the tab stays where Rex put it.
- The parent's Work pane gets a children panel (`builtin:rexomp_tab.children`, §18.4): title, branch, PR number and state, status (working, waiting, wrapped), last report. Keys `c1`–`c9` jump to a child's open tab, since the digits are the pinned tasks.
- On the master dashboard, children's rows come right after their parent, indented with `↳ `, and take the parent's group so grouping keeps them together; the dot keeps the child's own status.
- `rexomp ls` lists children right under their parent, the slug indented by two spaces; a child whose parent no longer exists stays at the top.

**Edge cases**

- Parent tab closed: reports and wraps wait in its inbox until `/rx-respawn`.
- `rexomp wrap --slug <child>` from anywhere still pings the parent.
- Respawning a child keeps its parent.
- The 30-day prune (§12.5) removes a wrapped parent's wrapped children with it.

### 7.8 Ready worktree

With `spawn.ready_worktree` on (off by default; on globally or per project), each project keeps one worktree prepared ahead, so a spawn skips `git worktree add` and starts in seconds.

- **Location**: the placement policy's path (§7.3) for slug and branch `_ready`, which no real slug can take. It is checked out `--detach` on the default base's commit.
- **State**: `$STATE/ready/meta.json` = `{status: preparing|ready, path, base, commit}`, written atomically; no file means no ready worktree. `$STATE/ready/log` holds the preparation's output. `$STATE/ready/prepare.lock` is held by the running preparer for its whole run: a preparer is live while it is held.
- **Preparation**: at the end of every spawn, when there is neither a `ready` meta nor a live preparer, spawn starts the hidden `rexomp _ready-prepare` detached. The lock elects one preparer: one that cannot take it at once leaves, and so does one that finds meta `ready`; a leftover `preparing` meta, whose preparer is dead, is removed with its worktree. The preparer then writes meta `preparing`, takes `$STATE/inits.lock` exclusive (waiting for every running init), fetches the default base (background deadline), runs `git worktree add --detach`, then runs the init commands one after the other in the worktree, without a pane, output to the log, with the init's environment but an empty `REXOMP_SLUG` and `REXOMP_READY=1`. The commands come from the init sources given a placeholder rexompTab (slug `_ready`, empty branch and title); a command from a plugin other than `scripts` and `zed` gives up, since plugin init hooks receive slug, branch and title. All exit 0: meta `ready`. Any failure removes the worktree and the meta, keeps the log, and nothing retries before the next spawn.
- **Init lock**: every Init pane run (§7.5), reinit's restarts included, holds `$STATE/inits.lock` shared while its commands run: inits still run in parallel with each other, and wait while a preparation holds it, the Init pane printing `waiting for the ready worktree's init to finish`.
- **Take**: a spawn takes it only when meta is `ready`, its path exists, the branch is new (neither local nor on origin) and starts from the default base (no `--base`). After the step 2 fetch (§7.4), `git worktree move <ready> <wt>` then `git -C <wt> switch --no-track -c <branch> <base>` replace step 3, the meta is deleted and spawn prints `rexomp: took the ready worktree`. Any failure removes the ready worktree and the meta, and spawn goes on with `git worktree add`. The init then runs as usual in the Init pane, with the real slug and path.
- **Off**: a spawn with the setting off removes a `ready` worktree, or a `preparing` one whose preparer is dead, with its meta. With a live preparer it removes only the meta, killing nothing: a preparer that finds its meta gone when it finishes removes its own worktree.
- A spawn during a preparation creates its worktree as usual; its init waits on the lock.

### 7.9 In-place rexompTabs (`spawn.worktree = false`)

`spawn.worktree` (default `true`, usually set per project with `rexomp config set spawn.worktree false --project`) set to `false` makes spawn create a rexompTab with no git worktree, branch or PR: a Rex tab running the rexompTab agent in the project's main checkout. The mode is recorded on the tab at spawn (`in_place`, §12.5). Wrap, respawn, reinit, `ls`, `review`, `_pr-refresh`, PR-trigger ownership and the Work pane read that flag, never the config, which may have changed since (and `wrap --slug` runs from anywhere).

- **Recorded tab**: `in_place: true`, `worktree` = the root, `branch` and `base` empty, `location_policy = "none"`, `branch_preexisting = false`. The `pre_spawn` and `post_spawn` hooks get these values.
- **Refused** (exit 1, naming `spawn.worktree = false`): `--branch` and `--base`, children included. The other refusals of §7.2 apply, minus the branch and worktree ones; the type comes from `--type`, else `Chore`.
- **Skipped**: the branch template and `check-ref-format`, the worktree-path and branch-checked-out refusals, the repo script trust check, the base and fetch (§7.4 step 2), `git worktree add` (step 3), the ready worktree (§7.8, neither taken nor prepared), and init (§7.5): no Init pane, `init-wait` returns at once, and `rexomp reinit` refuses with `rexompTab <slug> runs in the main checkout (spawn.worktree = false): it has no init`.
- **Kept**: the brief copy, `RexompTabSpawned`, the hooks, the Rex tab (cwd = the root, no `REXOMP_WORKTREE_PATH`), and children (`--parent`, §7.7). A child's mode, like any tab's, comes from `spawn.worktree` at its own spawn. The printed summary names the main checkout instead of a branch and worktree.
- **Agent rules** (its prompt): it works in the main checkout and never commits or pushes; git is the user's. Several in-place tabs may run at once on the same checkout with no lock: each is told it shares the checkout and never reverts, stashes, resets or reformats files it did not change. It wraps only when the user asks (`/rx-wrap`, the Work pane's Wrap button, or the user says it is done or cancelled). `wrap.delivery` is ignored for it; `wrap.instructions` is still appended.
- **Other commands**: `respawn` reopens it in the root; `ls` shows `-` for its branch and PR and `(main checkout)` for its worktree; `_pr-refresh` and the PR triggers' tab ownership (§16.9) skip it; `rexomp review` refuses it (no branch to review), and its cwd lookup never picks it.
- **Wrap**: §8.2 and §8.3. **Work pane**: §17.3.

---

## 8. Wrap

### 8.1 Command

`rexomp wrap --result success|cancelled|error [--slug S]`

- Run by the rexompTab, following `skill://rx-cli/wrap.md` (`omp-extension/skills/rx-cli/wrap.md`): from `/rx-wrap`, or on its own when the work has landed as `wrap.delivery` says (unless the brief says otherwise), or when the user cancels the work. `--slug` lets it run from the main checkout to finish an interrupted wrap. An in-place rexompTab (§7.9) wraps only when the user asks.
- A parent's wrap cascades to its active children: checks on the whole batch first, then the children, then the parent (§7.7). A refusal prints one `<slug>: <reason>` line per problem and exits with the highest code among them.
- Exit codes:
  - 0: wrapped;
  - 1: error before the PONR; nothing changed, no ping;
  - 2: refusal the agent must resolve with the user;
  - 3: wrapped, but some post-PONR steps failed (listed).
- **No network call blocks**: every `gh` call has a 5 s deadline. On failure it warns and continues, or refuses with a clear "could not confirm" when a safety check depends on it.

### 8.2 Before the point of no return (refusals change nothing)

Each step reports `wrap refused at <step>: <reason>; no ping sent` (Spec lesson 1).

1. Role is rexompTab, or `--slug` is given. Resolve the project without the cwd: a deleted worktree falls back to `masters.json.root` (Spec lesson 5). The rexompTab entry must be `active`. While a sub of the tab runs (§14.10), exit 2 with its name and id: wait for its ping, or stop it.
2. Result: the arg, else a stored pending `wrap.result`. Must be `success`, `cancelled` or `error`.
3. Summary `summaries/<slug>.md` exists and parses:
   - line 1 is `Result: <r>` and matches;
   - non-empty body of at most 5 paragraphs;
   - a last line `omp session: <id>` is recommended, and its absence only warns;
   - a parent's summary mentions every child's slug (§7.7).
4. PR check when the result is `success`: the batched GraphQL lookup `_pr-refresh` uses (`pullRequests(headRefName: <branch>, first: 5)`) in the root, 5 s deadline; it picks the open PR, else the merged one, else the latest. It only acts when the branch has a PR; no PR passes.
   - `OPEN` → refuse, exit 2: `PR #N is still open: merge it, or wrap with --result cancelled`. Never close the PR.
   - `CLOSED` → refuse, exit 2: `closed without merge: use --result cancelled`.
   - gh failure or timeout → warn and continue (Spec §2.4).
5. Worktree checks, when the worktree exists. For projects without PRs, the unpushed check is the guard: commits must reach a remote, or the base branch when the repo has no remote.
   - `git status --porcelain` non-empty → print it and exit 2.
   - Unpushed = `git log --oneline HEAD --not --remotes` (or `base..HEAD` with no remote).
     - Skipped when the PR of step 4 is `MERGED` (by branch, never HEAD; Spec lesson 9).
     - If gh fails and commits look unpushed: exit 2 with `could not confirm the PR is merged (gh: <err>); retry or push`.
   - If the worktree is already gone, or half removed (the path exists without `<wt>/.git`): check the local branch for unpushed commits from the root and print `already gone; finishing the interrupted wrap`.
6. `pre_wrap` hooks (§16.4), with a 5 s deadline each:
   - A veto `{reason, guide?}` gives exit 2, with the guide printed for the agent. This replaces rexomp's `on_finish.require/guide`.
   - A required hook that fails or times out gives exit 2 with `hook <id> did not answer`.
   - A non-required one is skipped with a warning.
7. Queue `WrapStarted{slug, result}`, so the result is stored for a resumed run.
8. Close every child pane anchored at the rexompTab block: services, init, subagent views. Services get the runner's stop escalation (§15.3, at most 5 s), so their processes leave the worktree. Errors are ignored.

An in-place rexompTab (§7.9) skips steps 4 and 5: no PR lookup, no uncommitted, unpushed or branch check. Its changes stay uncommitted in the main checkout, for the user. The other steps run unchanged, in a cascade too.

### 8.3 Point of no return

It is reached once every check above passed, the result is stored and the child panes are closed. The worktree is still there: nothing is lost, since the checks proved it holds no uncommitted or unpushed work.

- Queue `WrapCommitted{slug, result, at, steps: [...]}`.
- From here every step is **best effort, idempotent, and recorded** in `wrap.steps_done`. A failed step prints `wrap step failed: X (continuing)`.
- The core resumes pending steps after a crash, and so does any later `rexomp wrap --slug S` (P9). A wrap committed before the worktree step existed resumes it as a no-op, the worktree being already gone.
- The ping never waits for filesystem cleanup: a worktree removal that is slow or fails cannot keep the master (or a child's parent) from hearing of the wrap.

| # | Step | Detail |
|---|---|---|
| 1 | Registry | `status=wrapped, wrapped_at, result` |
| 2 | Done log | Core appends `- <date> <slug> [Type] Title — <result> — PR #N — summaries/<slug>.md` (the `— PR #N` part only when the branch has a PR; a child cites `summaries/<parent>/<child>.md`) to `work/done/<week>.md` and regenerates `work/in-flight.md` and the README |
| 3 | Ping | Inbox message `kind: "wrap"` (§6.4); a child's goes to its parent's inbox (§7.7), also with `--slug` and during a parent's cascade |
| 4 | Worktree | When the recorded path exists, and passes the Leftovers guard: rename it to `<parent>/.rexomp-trash/<slug>-<millis>` (same filesystem, instant), `git worktree prune` in the root, then a detached `rm -rf` of the trash dir, logged to `logs/trash.log`. **Never `git worktree remove --force`.** A failed rename fails the step. |
| 5 | Leftovers | `rm -rf` only of a directory git no longer knows as a worktree (no `<wt>/.git`), and only if the path equals exactly the recorded worktree path, is not the root by realpath, and is inside the location policy's parent dir. Then `git worktree prune`. (Spec lesson 16) |
| 6 | Branch | `git branch -D <branch>` if it exists, **only for a branch rexomp created** (`branch_preexisting` false; a local branch made to track a remote-only branch counts as created). A reused local branch is the user's and is kept. The remote branch is always kept. After the worktree step: git refuses to delete a branch checked out in a worktree. |
| 7 | State cleanup | Remove `inits/<slug>`, terms owned by the slug, handoffs and pane rows anchored at the block. Move the brief to `summaries/archive/<slug>.brief.md`. |
| 8 | `post_wrap` hooks | 10 s deadline each, logged. This is where tracker transitions run, for example the Notion plugin setting a status. |
| 9 | sync-main | Run by the core, or by a detached `rexomp sync-main` (Spec lesson 15) |
| 10 | Close own pane | Last: `rex block close <rexompTab block>`, which closes the tab with it. When run from the main checkout, close the rexompTab block if it is still alive. |

For an in-place rexompTab (§7.9), steps 4 Worktree, 5 Leftovers, 6 Branch and 9 sync-main do nothing and are recorded as done, so `wrap.steps_done` and resume stay the same; its done-log line has no PR part. Its wrap thus only writes the summary, pings, cleans up its state, runs the hooks and closes its tab.

Only the summary, the registry entry, the done-log line and memory outlive a wrap.

### 8.4 sync-main

Kept as in Spec §1.1:

- `fetch --quiet origin` with a 30 s background deadline.
- Fast-forward only when HEAD is the default branch and the tree is clean, using `merge --ff-only`. Never stash, reset or create a merge commit.
- Writes `sync-main.json {at, result: ok|skipped|failed, reason, old, new}`.
- The dashboard header shows it.

---

## 9. Other lifecycle commands

All of them keep eclips semantics (Spec §1.1). Changes are listed.

| Command | Semantics | Changes |
|---|---|---|
| `rexomp [--agent k] [--model m] [--effort e]`, `rexomp master [--agent k] [--model m] [--effort e]` | Start one fresh master (§5.4) with that agent, model and effort, the config unchanged. The agent is chosen as in §14.9; one that is not installed is refused with exit 1 before anything is registered or, outside Rex, before `rex new`. The flags before another command are a usage error (exit 2) | `--agent` new |
| `rexomp resume [--model m] [--effort e]` | Resume the latest master session (§5.4) with its recorded agent, model and effort. `--model` and `--effort` replace the recorded value, each alone; `--agent` is a usage error (exit 2). With nothing to resume, start a fresh master with the config's agent | — |
| `rexomp respawn <slug>… [--model m] [--effort e]` | Per slug, refuse and continue when it is unknown, not active, its pane is alive, or its worktree is gone (with the `wrap --slug` hint). An open pane counts as alive unless its recorded agent has ended, or was never recorded, and Rex says that a shell at its prompt is in its foreground, or the command is typed in that very shell: that shell is what a restart of Rex left. It is closed with the panes beside it once every slug is done, the caller's own pane last. A pane where a master started since is that master's, and stays. Otherwise open the tab in respawn mode: resume `rexomp_tabs.<slug>.session_file` with the note `rexomp: your tab was reopened (respawn). Continue where you left off; check git status first.`, or send brief + note. It keeps the recorded agent, model and effort; the flags replace the recorded value, each alone (§14.9). Queue the new block, window and session and the pruning of pane rows of the old block. Exit 1 if any slug failed. | Session file pushed by the extension (§14.3). Panes of the old tab died with it; services whose owner died got HUP (§15.3). |
| `rexomp restart [--now]` | Starts a detached `restart --background` (log `$STATE/logs/restart.log`) and returns. It updates like `rexomp update` (only a failed update stops it), then waits while an agent it would restart is `working` (as in `rexomp_tabs.active`) or has a running sub (§14.10; an agent waiting for one looks idle), writing `$STATE/restart.json` (`{waiting, pid}`) every 2 s; `--now` skips the wait, or ends the wait of a restart already waiting (`$STATE/restart-now`). Then it closes the agent block of every active rexompTab whose pane is open and whose init is done, and every live master's block, stops the core, reopens each master in a new tab of its session running `rexomp resume`, or `rexomp master` with its recorded agent, model and effort when it has no session file yet (its old tab's place and focus, old tab closed, old master entry ended), and respawns the rexompTabs, each new tab taking the old one's place, the old one (Work pane, service panes) closed. | Wrapping tabs, tabs with an init running or without a pane, ask, dashboard-agent and trigger tabs are left alone. Agents in a turn when `--now` is used are interrupted and resume their session. |
| `rexomp reinit [slug]` | Set `restarting` → signal the init runner (SIGUSR1 = graceful stop: INT 10 s, TERM 5 s, KILL 3 s on the child's process group) → after a KILL, run the `init-cleanup` hook → wait 3 s for the pane to go idle → `retries++`, rotate the log, relabel `Init (retry N)` → hand off to the idle pane, or open a new one | **No `pgrep`**: the runner knows its child's pgid (Spec lesson 2) |
| `rexomp init-wait` | §7.5 | Event-driven |
| `rexomp rename [--type] [--title]` | rexompTab only: `rex window rename` (effect), then queue the new type and title | — |
| `rexomp ls` | `SLUG NAME BRANCH STATUS PANE PR WORKTREE` from the overlay registry (state + pending intents), Rex liveness from the core view (core down: one `block ls`) and cached PR. Children are listed under their parent, slug indented by two spaces (§7.7) | Never calls gh synchronously |
| `rexomp report "<text>"` | To whoever is above: from a child rexompTab, post `kind: "report"` to its parent's inbox; from an ask agent, to the masters' inbox as `ask:<id>` (§7.7). Exit 1 from a tab without a parent, any other role, or with empty text | new |
| `rexomp tell <child> "<text>"` | The child's parent, or the master to any active rexompTab: post `kind: "tell"` to the tab's inbox (§7.7, `from = "master"` for the master). Exit 1 when the caller is neither its parent nor the master, the tab is unknown or wrapped, or the text is empty | new |
| `rexomp ask [--agent k] [--model m] [--] <text>` or stdin | Master only. Choose the agent (§14.9), refusing before anything is written. Write `asks/<id>.md`; open a new Rex tab at the end of the master's session, focused, labelled `Ask: <first 39 characters>…`; it runs `rexomp _run-agent ask <file>`, using the ask config overlay (approvals `yolo`), cwd = root. No worktree, Work pane or dashboard: the user closes the tab. rexomp only records it to reopen it after a restart of Rex (§9.1). Its subagents and services open inside that tab, and it stays open when the master's omp quits | Opened from the calling master, not "the" master |
| `rexomp pane open --kind … --label … [--key K] -- cmd…`, `rexomp pane done <key>`, `rexomp pane stop <term dir>`, `rexomp pane restart <term dir>` | Public, as in eclips; `stop` ends a service as `term.stop` does, `restart` stops it then reruns its command in a fresh service pane | layout by the core, or in the client when the core is down; the pane row is queued |
| `rexomp sub <name> [--title "<title>"] "<task>"` or stdin, `rexomp sub send\|show\|hide\|open\|stop\|wait <id>`, `rexomp sub ls [--json]` | Hand work to a subagent of any harness, and follow it (§14.10) | new |
| `rexomp view <transcript> [--done-key K]` | §15.4 | — |
| `rexomp term --label L -- <cmd>` | §15.3 | — |
| `rexomp memory get/put/rm/mv` | §6.5 | new |
| `rexomp doctor [--json] [--reset-tty]` | One read-only pass, each probe with its own deadline, side by side (about 1 s at worst, core down or hung): versions (rexomp, omp, the Rex CLI), install kind (release receipt or dev) with update channel and auto-update state; core status (as `core status`); every plugin's state (running, stopped, crashed, broken by the breaker, not loaded, disabled) with why one is not loaded (manifest error, API major, command missing, not installed) and a crashed plugin's last stderr line; the last 20 `warn`/`error` lines of `core.log`; the config files loaded and invalid values (`file:line:col`); whether Rex may reopen the agents after its server restarts, and what to do when not (§9.1); whether the terminal was left raw, with the `--reset-tty` hint; the state, config, log and socket paths. `--json` for machines. Exit 0 when healthy, 1 when something is wrong now (rejected intents and the last error are shown, not counted). `--reset-tty` puts a terminal left raw back (echo, line editing, cursor, main screen) and changes nothing else | new |
| `rexomp core status` | Pending intents (count, oldest age), rejected intents, core pid and version, last crash and log tail; works with the core down | new |
| `rexomp rex-trust` | Adds rexomp's trust rule to Rex's config file, once the user agrees in a terminal and `rex config check` accepts a draft of the result beside it, and has Rex reload it (§9.1). It only appends: what the file has is never written again. It refuses a config that stops with an error, a Rex without trust rules, and another rule of that name | new |

### 9.1 After a restart of the Rex server

When its server restarts (an app update does it), Rex brings back every tab, pane, id and label, but every program is gone. Its Program Resume protocol (OSC 7577, https://www.superlogical.com/rex/docs/build/program-resume) runs a command again in a pane, when a program of the pane reported it and a trust rule of the user's `init.lua` allows it. `crates/rexomp-rex/src/resume.rs` does both sides.

- **Report**: at start, before anything else, a master, a rexompTab and `_restore` report `rexomp _restore`; a pane host, a sub, an ask or dashboard agent and `_restore-pane` report `rexomp _restore-pane`.
  - Rex refuses a command that is not the one of the process that reported it, and one whose process runs under another program than a shell. So rexomp stays the parent of the agent, and reports for itself. Rex picks the record of an ancestor before that of its child (omp and Claude Code report too).
  - The command names `rexomp`, not its path: Rex 1.0.1 matches a path only with a rule that has that path, and looks the name up on the PATH of the restored shell. Later versions look it up on the PATH the program was started with and save the file they find, says Rex's documentation.
- **Trust**: the rule allows these two commands, without any other argument, and keeps `REXOMP_STATE`: Rex drops every variable that a rule does not name. The config overrides of the environment (§12.3) are therefore lost. `rexomp rex-trust` adds it; `rexomp doctor` says whether it is there.
- **`_restore`** finds what `REX_BLOCK` was: a master, else an active rexompTab. A tab always opens in a new pane, so a master in a tab's pane started there since. It closes the panes recorded beside it, which died with Rex, then starts the agent as `respawn` or `resume` do: on the session recorded for this pane, with its recorded agent, model and effort, and no first message (`rexomp_tab.respawn_note`). The Work pane or the dashboard opens again with it. It leaves the pane of a side agent, which comes back by itself. Any other pane, of a wrapped or unknown tab or of one that moved, says so and stays a shell.
  - A restored program is a job of the pane's shell: once the agent of a rexompTab is quit, `_restore` closes the pane itself. An agent that failed leaves its error there.
- **Side agents** are the ask, dashboard, trigger and setup agents. `_run-agent` records each in `side-agents.json` while it runs, with its session file, and drops it once it is quit; one that failed or that Rex stopped stays recorded. `_restore-pane` finds the one of its pane, records it again with its pane row, and starts it on its session in its folder, with no first message. The pane closes once it is quit. When the folder is gone it says so and stays a shell.
  - The dashboard agent that a master opens to upgrade templates (`--transient`, §18.6) is not recorded: its tab closes, and the restored master opens another one, since the upgrade is still due.
  - By hand, `rexomp resume` in its pane does the same.
  - The next `_run-agent` drops the records of agents that ended with their pane.
- **`_restore-pane`** closes any other pane. The core then ends a sub as it does when its block closes: its caller gets a ping, and `rexomp sub send` reopens it on its session.
- **One agent per conversation**: whoever starts an agent takes `locks/agents.lock` (`flock`). `_run`, `_restore`, `_restore-pane` and `resume` hold it from the check that no live process has the conversation until their own is recorded; `spawn` and `respawn`, until the new pane is. A new master has a conversation nobody else knows: it takes the lock only to read the state.
  - `_run`, `_restore`, `respawn` and `resume` give the agent recorded for their tab or pane 10 s to end, then refuse. `resume` passes over a conversation that another pane holds.
  - The lock itself is waited for 10 s, then the start is refused: a suspended holder never lets go.
  - A process is its pid and its start time as the kernel has it (`Process::started`), so a later process with the same pid, as after a reboot, is not taken for it, and a change of the date changes nothing. Rexomp's own pid is recorded first, then the agent's.
- **Quit or stopped**: when Rex stops, an agent may only see the end of its input and exit 0, as if the user had quit it (a pane host gets the hangup in its place). So an agent whose terminal is gone counts as hung up, whatever its exit code (`Attached::run`): its record stays, and nothing is closed.
- A pane host that is hung up leaves its row in `panes.json`: it cannot tell a closed pane from a stopping Rex. Whoever reads the layout next removes the row of a closed pane (§13.5). A master that starts in a pane by hand closes the panes recorded beside it that show only a shell.
- No Rex call starts a server (`--autostart=false`), but the one of `rexomp` outside Rex that opens a session: the core's next sweep would undo a `rex server stop`, with every agent.

To test it without touching the user's server: `rex server run --listen unix:///tmp/x.sock --state-dir <dir> --config <file>`, and a `rex` first on the PATH of its panes that passes `-S unix:///tmp/x.sock`. SIGTERM stops it as an update does, SIGKILL as a crash.

---

## 10. Sequence diagrams

Each diagram is checked against P1: user-visible steps never wait on the core, a plugin or the network beyond a stated deadline.

### 10.1 Launch master (with lazy core)

```mermaid
sequenceDiagram
  actor U as User
  participant CLI as rexomp (pane)
  participant FS as state dir
  participant Rex
  participant Core as core (maybe absent)
  participant Omp as omp + ext
  U->>CLI: rexomp
  CLI->>CLI: resolve project (git rev-parse, 2 s deadline)
  CLI->>FS: read masters.json (no lock)
  CLI->>FS: read overlay (state + pending intents)
  CLI->>FS: append intent MasterStarted (≤5 ms)
  CLI->>Core: connect core.sock (50 ms)
  alt core down
    CLI--)Core: spawn detached `rexomp core` (never awaited)
    CLI--)CLI: spawn detached helper `rexomp _layout ensure-band` (effect, then queues the pane row)
  else core up
    CLI--)Core: intents.kick + ensure_band (fire and forget)
  end
  CLI->>FS: ensure launch package (version-hashed dir exists?)
  CLI--)Rex: rename session, tab and pane (thread, alongside omp's start)
  opt a dashboard template is outdated
    CLI--)Rex: new tab at the end, unfocused: the dashboard agent upgrades the templates (§18.6)
  end
  CLI->>Omp: run omp -e <pkg> --append-system-prompt <master.md> [--resume f] as a child
  Note over Omp: silent start, ext session_start → master.attach, sweep inbox
  Core->>Rex: split dashboard band (async)
  Omp-->>CLI: exit
  CLI->>Rex: close the panes anchored to the master pane (the ask and dashboard tabs stay), print the `rexomp resume` hint
```

### 10.2 /rx-spawn rexompTab with init

```mermaid
sequenceDiagram
  participant M as master omp
  participant CLI as rexomp spawn
  participant Git
  participant FS as intents/ + state
  participant Core
  participant Rex
  participant Pl as pre/post_spawn hooks
  participant W as rexompTab omp
  participant I as Init pane runner
  M->>CLI: rexomp spawn slug brief branch --type --title
  CLI->>FS: read overlay (state + pending intents)
  CLI->>CLI: validate on the overlay (≤50 ms)
  CLI->>Pl: pre_spawn (2 s deadline, non-required timeout = skip)
  Note over CLI,Pl: hooks run via the core, or in-client when it is down (same host library, same deadlines)
  CLI->>Git: fetch origin base (3 s, timeout = warn, cached ref)
  CLI->>Git: worktree add --no-track -b
  CLI->>FS: append intent RexompTabSpawned (records the worktree)
  CLI->>Rex: window new "[Type] Title" --focus=false -- rexomp _run rexomp_tab
  CLI->>FS: append intent RexompTabRexTab{block,window}
  CLI--)Core: intents.kick (if reachable, no reply awaited)
  CLI-->>M: spawned … (exit 0)
  par async (core, or a detached helper when the core is down)
    Core->>Rex: open Init pane (kind init, col R) → pty runner, then queue its pane row
    I->>I: run init.sh / zed tasks
    Core->>Rex: open Work band
    Core->>Pl: post_spawn (logged)
  and
    W->>CLI: rexomp init-wait (blocks the agent, not the user)
    I-->>Core: exit N (file + notify)
    CLI-->>W: init exited with N + tail
  end
```

### 10.3 Subagent pane lifecycle

```mermaid
sequenceDiagram
  participant Ext as omp ext (parent)
  participant Core
  participant L as layout engine
  participant Rex
  participant H as pane host
  Ext->>Ext: agent_start, ctx.agent.kind=="sub", name≠advisor
  Ext--)Core: pane.open{kind:agent,key:sessionId,label,argv:[rexomp view file --done-key sid]} (fire-and-forget, fallback detached CLI)
  Core->>L: plan_open(view, panes, anchor, req, now, fit)
  alt same key alive & running
    L-->>Core: noop
  else reusable (same key or oldest agent pane done_at > now-12s)
    L-->>Core: Handoff(pane, argv)
    Core->>H: pane.handoff{argv}
  else
    L-->>Core: Split(...) + Equalize
    Core->>Rex: split / session.new_split / resize_pane
  end
  Ext--)Core: agent_end or session_shutdown → pane.done{key}
  Core->>H: done → view prints "── done ── closing in 15 s"
  H->>Core: pane.idle (done_at=now)
  alt handoff within 12 s
    Core->>H: pane.handoff{argv} → exec next child
  else 15 s elapse
    H->>H: exit → Rex closes block
    Core->>L: equalize(anchor)
  end
  Note over Core: parent block_closed or extension disconnect → mark its sub panes done (fixes Spec lesson 22)
```

### 10.4 Service pane, Ctrl-C and stop

```mermaid
sequenceDiagram
  participant O as omp bash tool
  participant Ext as ext tool_call
  participant T as rexomp term (omp job)
  participant Core
  participant R as pty runner (pane)
  participant C as service child
  O->>Ext: bash{name:"dev", command}
  Ext->>Ext: rewrite → env … REXOMP_BIN term --label dev -- 'cmd' (local, no core)
  O->>T: run (job)
  T->>Core: term.start{label,cmd,cwd,owner_pid} (core down: the client opens the pane and queues PaneOpened)
  Core->>R: open service pane (col R) → `_pane` → runner
  R->>C: openpty, setsid, TIOCSCTTY, SIG_DFL INT/QUIT, exec $SHELL -c cmd
  R->>R: tee master→pane stdout + log, SIGWINCH → TIOCSWINSZ
  T->>T: follow log → stdout (omp sees output / notify regex)
  alt user presses Ctrl-C in the pane
    R->>C: byte 0x03 through pty → SIGINT to fg pgrp
    C-->>R: exit 130
  else omp stops the job
    O->>T: SIGTERM
    T->>R: stop (via core, or SIGTERM to runner pid)
    R->>C: INT, 3 s, TERM, 2 s, KILL
  else omp SIGKILLs T
    R->>R: owner exit seen (kqueue NOTE_EXIT / pidfd)
    R->>C: SIGHUP pgrp
  end
  R->>R: write exit (code | 129 HUP | 143 stop)
  T-->>O: exit with same code
  R->>R: "── exited (N) ──", close after 15 s or any key
```

### 10.5 Inbox ping, exactly-once with two masters

```mermaid
sequenceDiagram
  participant W as wrap (post-PONR)
  participant FS as inbox/
  participant Core
  participant M1 as master 1 ext (preferred)
  participant M2 as master 2 ext
  W->>FS: write tmp → rename new/<ulid>.json
  FS-->>Core: notify
  Core--)M1: inbox.available
  Core--)M2: inbox.available (after 2 s)
  M1->>FS: rename new/X → claimed/m1/X ✓
  M2->>FS: rename new/X → claimed/m2/X ✗ (ENOENT, ignore)
  M1->>M1: sendUserMessage("REXOMP-PING id …")
  alt ok
    M1->>FS: rename claimed/m1/X → done/X
  else error
    M1->>FS: rename back to new/
  end
  Note over FS,M2: core down: fs.watch + 15 s sweep do the same claim
  Note over Core: m1 dead with claimed/m1/X → grep its transcript for id → done/ or new/
```

### 10.6 /rx-wrap with point of no return

```mermaid
sequenceDiagram
  participant W as rexompTab omp
  participant CLI as rexomp wrap
  participant GH as gh (5 s)
  participant Git
  participant Pl as hooks
  participant FS as intents/ + state
  participant Core
  participant Rex
  W->>CLI: rexomp wrap --result success
  CLI->>FS: read overlay (entry active? pending WrapStarted/Committed?)
  CLI->>CLI: role, entry, summary format
  CLI->>GH: graphql pullRequests(headRefName: branch)
  alt OPEN / CLOSED
    CLI-->>W: exit 2 (no ping)
  else timeout
    CLI->>CLI: warn, continue
  end
  CLI->>Git: status --porcelain / unpushed (worktree without .git: branch from the root)
  CLI->>Pl: pre_wrap (5 s each, veto → exit 2)
  CLI->>FS: append intent WrapStarted
  CLI->>Rex: close child panes (effect)
  CLI->>FS: append intent WrapCommitted (PONR)
  loop best-effort, each step = effect + intent StepDone
    CLI->>FS: intents: registry wrapped, done-log line
    CLI->>FS: ping: inbox/new/<ulid>.json (create-only)
    CLI->>Git: rename worktree to .rexomp-trash, prune, detached rm -rf
    CLI->>Git: branch -D
    CLI->>FS: intents: cleanup
    CLI--)Pl: post_wrap (10 s, logged, via core or in-client)
    CLI--)Core: sync-main (core, or detached `rexomp sync-main`)
  end
  CLI--)Core: intents.kick (if reachable)
  CLI->>Rex: block close own block (last)
```

### 10.7 Respawn

```mermaid
sequenceDiagram
  participant M as master
  participant CLI as rexomp respawn
  participant Rex
  participant Core
  participant W as rexompTab omp
  M->>CLI: rexomp respawn slug
  CLI->>Rex: session inspect <old block> (3 s)
  alt pane alive / not active / worktree gone
    CLI-->>M: refuse slug (continue others), exit 1 at end
  else
    CLI->>Rex: window new "[Type] Title" -- rexomp _run rexomp_tab slug --respawn
    CLI->>Core: queue RexompTabRexTab{new block} + prune rows of old anchor (intents)
    W->>W: omp --resume <session file> -- <respawn note>
    W--)Core: ext: transcript path, master/rexompTab status
  end
```

### 10.8 Core crash and recovery (and two cores racing)

```mermaid
sequenceDiagram
  participant C1 as core A
  participant C2 as core B
  participant FS as state dir + intents/
  participant Cl as clients
  participant Rex
  C1->>C1: crash
  Cl->>FS: keep appending intents, reads = state + pending overlay (users see nothing)
  Note over Cl: dashboards: "core offline · N pending" (dim)
  par two clients autostart (never awaited)
    Cl--)C1: spawn core
    Cl--)C2: spawn core
  end
  C1->>FS: flock core.lock ✓ → unlink stale sock, bind
  C2->>FS: flock core.lock ✗ → exit 0 silently
  C1->>FS: load state, migrate schema, replay journal past each file's rev
  C1->>FS: apply pending intents in id order (idempotent, dedup by op id), delete each after commit
  C1->>Rex: session.view snapshot → prune dead panes, adopt panes opened by clients, equalize
  C1->>Rex: rex events -s S --json (resubscribe)
  C1->>FS: inbox: requeue orphan claims, resume WrapCommitted steps, restart enabled plugins
  Cl->>C1: reconnect (backoff 100 ms→2 s), hello{protocol}, subscribe
```

---

## 11. Cargo workspace

```
Cargo.toml                (workspace + the `rexomp` bin package, whose code is `src/`)
crates/
  rexomp-domain/          pure: ids, Op reducer and state, layout planner, wrap/spawn state machines, naming rules, inbox, memory and trigger rules, expressions, ports (`Git`, `Gh`, `Rex` traits and `PortError`)
  rexomp-proto/           serde types: client↔core JSON-RPC, protocol and plugin API versions
  rexomp-store/           state dir, intents (append, overlay read), core apply loop + journal + applied index, schema migrations
  rexomp-memory/          memory tree, index generation, rev/3-way merge, history, budgets
  rexomp-config/          layered TOML, typed views per module
  rexomp-exec/            subprocess with deadlines, process groups, kill-on-drop, detached spawn, atomic file writes
  rexomp-pty/             pty runner (§15), terminal check and reset for `doctor --reset-tty`
  rexomp-rex/             Rex port: CLI driver, `rex events` stream, View parser
  rexomp-git/             git port: porcelain v2, worktree, merge-base, fetch, ff
  rexomp-gh/              gh port: pr list/view (cached)
  rexomp-agent/           agent adapters: `Agent` trait, kind resolver, role prompts; `omp` adapter (argv, model roles, launch package of embedded TS + md); `claude` adapter (argv, transcript reader, plugin package); `codex` adapter (the `_codex` argv, transcript reader, §14.7); `agy` adapter (the `_agy` argv, transcript reader, §14.8); no domain trait
  rexomp-plugin/          `Plugin` trait, registry, catalog, manifest, external host (stdio JSON-RPC), built-ins (issues, personas, scripts, usage, zed)
  rexomp-core/            daemon: actor loop, socket server, supervisors, scheduler, inbox notifier, the life of subs (§14.10); the CLI `Session` (project, config, ports, `Ctx`) shared by the binary and the trigger poller
  rexomp-client/          core client (kick, subscribe, layout fast path) + client-side effects: worktrees, Rex, hooks, and layout when the core is down (the P1 facade)
  rexomp-tui/             app shell, generic widgets, dashboard definition engine (schema, merge, layout, hot reload), theme, onboarding, screensaver
omp-extension/            rexomp.ts, lib.ts, commands/rx-*.md, skills/rx-*/SKILL.md, prompts/*.md (embedded)
src/                      the `rexomp` bin: clap CLI, dispatch, self-update, what's new, doctor, the Codex runner and its hook (`_codex`, `_codex-hook`, §14.7), the agy runner and its hook (`_agy`, `_agy-hook`, §14.8), subs and their sandbox (`sub`, `_sub`, §14.10)
tests/                    dependency_rules.rs
```

**Dependency rules**, enforced by a test that reads `cargo metadata` (`tests/dependency_rules.rs`: `RULES` lists the internal crates each crate may depend on, `PURE_EXTERNAL` the only external crates of the pure layers):

- `domain` depends on no internal crate and does no IO: no `std::fs`, `std::process` or tokio. Its only external crates are `serde`, `semver` and `thiserror`. It takes a `Clock` parameter where time matters.
- `proto` depends on no internal crate; its only external crates are `serde` and `serde_json`.
- `exec` depends on no internal crate; `pty` depends only on `exec`.
- Ports `rex`, `git` and `gh` depend on `domain` and `exec`, and implement the traits of `domain::ports` (`Rex`, `Git`, `Gh`); tests implement the same traits with fakes. `agent` depends only on `exec` and has no trait in `domain`.
- `store` and `config` depend only on `domain` and `exec`; `memory` depends only on `domain`.
- `plugin` depends on `domain`, `proto` and `exec`.
- `core` depends on `domain`, `proto`, `store`, `memory`, `config`, `exec`, `rex`, `git`, `gh`, `plugin` and `client`; not on `pty`, `agent` or `tui`.
- `client` depends on `domain`, `proto`, `store`, `memory`, `config`, `exec`, `pty`, `agent` and `plugin`, and **not** on `core`, `rex`, `git` or `gh`: it reaches git, gh and Rex through the `domain::ports` traits its caller passes in (`lifecycle::Ctx`). Writes are queue-only, so the client performs worktree and Rex effects and runs hooks itself, whether or not the core is up.
- `tui` depends on `domain`, `config` and `exec`; it does not depend on `client` or `proto` (§17.1).
- The `rexomp` bin depends on every internal crate.
- Only `tui` and the bin may depend on `ratatui` or `crossterm`.
- No tracker crate exists in the workspace (P6).
- No workspace crate depends on `dinoculus`, a `dinoculus-*` crate or `gpui`; dinoculus lives in its own repo, https://github.com/Poyoman39/dinoculus.

**Async**:

- The core, client and plugin host use plain threads, channels and `poll`; no workspace crate depends on an async runtime. The bin builds a current-thread tokio runtime only around `axoupdater` for the self-update.
- Domain traits are synchronous, port traits included (`domain::ports::{Git, Gh, Rex}`): every adapter call already has a deadline (§12.1) and only blocks its caller, the one-shot CLI has no runtime, and the domain stays free of async crates. The core runs port calls on blocking threads.

---

## 12. Errors, timeouts, logging, config, state, IPC

### 12.1 Errors and timeouts

- **Error types**:
  - Every port call returns the single `domain::ports::PortError`: `Timeout{cmd, after_ms}`, `Failed{cmd, code, stderr}`, `Unavailable{cmd, reason}`, `Parse{cmd, reason}`, `Refused(reason)` and `RemoteControlOff`. Other library crates have their own `thiserror` enums (for example `ExecError`, `StoreError`, `PluginError`, `ManifestError`).
  - The messages are user-facing; the bin prints them as `rexomp: <msg>` on stderr.
  - Exit codes: 1 error, 2 refusal (wrap, memory conflict), 3 partial (wrap after the PONR), or the child's code (`term`, `init-wait`).
- **No panics** in library code (`clippy::unwrap_used`, `expect_used` set to deny), keeping rexomp's practice (Study §6 good).
- **Subprocess deadlines**, in `rexomp-exec`:
  - `Cmd::new(..).deadline(d).run()` kills the whole process group on expiry.
  - stdout and stderr are capped at 4 MB.
  - Every Rex call also passes `--timeout`.

| Call | Deadline | On expiry |
|---|---|---|
| `rex` (any) | 3 s | Retry once after 200 ms if stderr says `cannot execute` (Rex self-update, Spec lesson 20), then error |
| `git` local (status, log, rev-parse, config) | 5 s | error |
| `git worktree add/remove` | 60 s | error |
| `git fetch` interactive / background | 3 s / 30 s | warn, cached ref |
| `gh` | 5 s | warn or `-` |
| `omp config get`, `omp usage` | 5 s / 20 s | cached |
| Usage read from `claude`, `codex`, `agy` | 20 s, in parallel with `omp usage` | omp's card, else `unavailable` |
| `deploy.sh` | 60 s | stale |
| Plugin `initialize` / call / render | 2 s / 2 s / 5 s (manifest may override up to 30 s) | §16.6 |

- **Background loops** never print into panes and never die on one error: log, back off and continue (Spec lessons 1, 2).

### 12.2 Logging and tracing

- `tracing` with `tracing-subscriber`, written by the core only to `$STATE/logs/core.log`, plain text, appended, with no rotation. The level is `info`; `REXOMP_LOG=debug` or `trace` raises it. The core, the store's apply loop and the Rex event stream log there; plugins' `log` notifications go there at their level.
- The CLI and TUI have no log file: they print warnings and errors to stderr or show them in the UI.
- stderr gets only user-facing messages.
- An external plugin's stderr goes to `logs/plugins/<name>.log`.
- `rexomp config show` redacts values whose key contains `token`, `secret`, `password` or `key`.
- `rexomp doctor` prints the last 20 `WARN`/`ERROR` lines of `core.log`.
- Detached helpers log to their own file: `logs/band.log`, `logs/pr-refresh.log`, `logs/layout.log`, `logs/sync-main.log` and `$XDG_STATE_HOME/rexomp/updates/update.log`. A helper log is emptied once it passes 256 KB, before the next run appends to it.

### 12.3 Config (layered merge)

**Layers, in order, later wins:**

1. built-in defaults;
2. repo `<root>/.rexomp/config.toml`, the project's shared default (`<root>` the main checkout, label `repo`);
3. global `$XDG_CONFIG_HOME/rexomp/config.toml`;
4. the global per-project table `[projects."<root path>"]` in the same file;
5. project dir `$XDG_CONFIG_HOME/rexomp/projects/<project>/config.toml`, `<project>` being the display name (§12.4);
6. env `REXOMP_<SECTION>__<KEY>`.

**Overrides in new panes** (1.63.1): every pane rexomp opens (master, rexompTab, sub, ask, dashboard, respawn) gets the overrides of the process that opens it, unchanged, so a tab and its children follow the same settings. `Sources::passed_on` picks them: a known key with a valid value, except, since an agent sets variables in its own shell and a pane's command is visible in the process list and in files:

- `agents.codex.sandbox`: an agent could start another one outside the sandbox;
- `editor.command` and `worktree.tasks`: programs the dashboard runs, outside any sandbox;
- `plugins`: free-form, so it may hold a secret, and it names the plugins that run;
- a key whose name `config show` redacts;
- `subagents`, never read from the environment.

An override that sets a whole table is kept out when it holds one of these keys. A new pane reads them from the files. Nothing is recorded: a respawn or a restart takes the overrides of whoever runs it. An external plugin's environment stays filtered (§16.6).

**Repo dir `<root>/.rexomp/`** mirrors the user's project dir `$XDG_CONFIG_HOME/rexomp/projects/<project>/`: `config.toml`, `init.sh`, `init-cleanup.sh`, `deploy.sh`, committed like code. The user's files override it: a user script, when present, replaces the repo one. A `projects` key in the repo file is ignored with a warning. rexomp 0.x's `<root>/.rexomp.toml` is ignored by rexomp. This reverses the earlier "no config in the repo" decision.

**`[subagents]`** (§14.10) comes from the user's own files only, layers 3 to 5. In the repo file it is ignored with a warning, since a cloned repo would send the user's code to a provider and spend their money; so are `REXOMP_SUBAGENTS__*` variables. The definitions merge field by field like any table, and what one lacks is reported once every layer is merged. A definition with a wrong value or an unknown field is off, and read-only, so a mistyped `write` never gives write access.

**Trust for repo scripts:**

- The repo `config.toml` always applies. Repo scripts never run until the user runs `rexomp trust`.
- `rexomp trust` prints each repo script (path and content), asks `Trust these scripts? [y/N]` and on yes stores a sha256 of the repo scripts in the project's state dir (`trusted-scripts`). It needs stdin and stdout on a terminal, else it refuses, so an agent cannot trust on its own. It says so and exits 0 when there is nothing to trust or the scripts are already trusted.
- Any change to a repo script changes the hash, so the user is asked again.
- Spawn refuses, creating nothing, while the effective `init.sh` or `init-cleanup.sh` is an untrusted repo script. An untrusted repo `deploy.sh` is not run: the deploy panel says to run `rexomp trust`.

**Merge rules:**

- Tables deep-merge. Scalars and arrays replace.
- Modules are turned on and off with `plugins.enabled`.
- Unknown keys warn once and are ignored.
- This replaces "first file wins" and "table-level replace" (Study §4).

**Security:**

- The repo layer can set config values but cannot make rexomp run code without the user's trust: its scripts wait for `rexomp trust`, and plugins come only from the user's config dir (§16.5).
- Missing config is never an error (P8).
- An invalid value is ignored with its file, line and column, and the lower layers keep the key. Only an unknown agent name in an `agent.*` key is kept, so that starting that agent is refused (§14.9). A file that does not parse is skipped, or replaced by its last good version in a long-lived process. Reading is bounded by a 500 ms deadline, past which the defaults apply. A bad file never blocks a launch.
- Rexomp writes the user's config only on request, through `rexomp config set|unset|undo`, `rexomp plugin enable|disable` and `rexomp project script set|rm|undo`, validated and with history. These never write the repo's `.rexomp/`.

**Versioning (`v`)**:

- Every config file carries a root key `v`, the rexomp version (`"major.minor"`) it was written for. A file without `v` predates versioning. `v` is not a user setting: not settable, not listed.
- A file whose `v` is absent or older gets `v` set to the current version, through `toml_edit`, so comments and layout survive. A current or newer `v` is left untouched.
- Each interactive launch (`rexomp`, `rexomp master`, `rexomp resume`) stamps `v` on the global and `projects/*/config.toml` files in place (old text kept as `.bak`) and prints a one-line warning per failure. The repo `.rexomp/config.toml` is never migrated.
- Every rexomp write (`config set|unset|undo`, `plugin enable|disable`) stamps `v`.

**Sharing the file with rexomp 0.x**: the global file is the one rexomp 0.x read.

- Its 0.x settings (`notion`, `assistant`, `screensaver`, `work`, `preview`, `run`, `github`, `templates`, `prompts`, `worktree.init`, `worktree.init_pane_percent`, `ui.main_tab_prefix`) are ignored with a note, not a warning. `editor.command`, `ui.icons`, `persona.name` and `worktree.tasks` mean the same in both (a 1.0 task has only `label`, `command`, `args` and `cwd`). `ui.button_style` `two-tone` and `outline` mean the same in both.
- 0.x per-project tables (`[projects."<root>"]`) replace whole tables; rexomp deep-merges them, so an empty table no longer turns a 0.x feature off there.

```toml
[user]
name = "Jonas"                  # prompt {{user_name}}; default "the user"
language = "English"

[agent]
# kind = "claude"               # omp | claude | codex | agy; default: the first of omp and claude installed, else omp
# ask = "agy"                   # per settings role: master, rexomp_tab, child_tab, ask, setup, dashboard, trigger; unset = kind (§14.9)

[models]                        # omp only; used only if the omp role exists
master = "@rexomp"
rexomp_tab = "@rexomp-tab"
# child_tab = "anthropic/claude-opus-5-6:high"   # unset = rexomp_tab, here and in agent.* and agents.* (§14.9)
ask    = "@rexomp-ask"
trigger = "@rexomp-trigger"

[agents.claude.models]          # Claude Code only, per role; unset = Claude Code's default
# master = "opus"
[agents.claude.effort]          # low | medium | high | xhigh | max, per role
# master = "high"
[agents.codex]
# sandbox = "workspace-write"   # workspace-write | danger-full-access (§14.7)
[agents.codex.models]           # Codex only, per role; unset = Codex's default
# master = "gpt-5.5"
[agents.codex.effort]           # none | minimal | low | medium | high | xhigh | max | ultra, per role
# master = "high"
[agents.agy.models]             # Antigravity CLI only, per role; unset = agy's default
# master = "gemini-helium"
[agents.agy.effort]             # none | low | medium | high | xhigh | max, per role
# master = "high"

[subagents]                     # §14.10; global and project files only
use = "prefer"                  # prefer | only | ask | native | off
# [subagents.use_by_role]       # the same for one settings role; unset = use
# child_tab = "native"
# [subagents.coder]             # one table per subagent; none by default
# description = "Writes and fixes code"
# agent = "omp"                 # omp | claude | codex | agy
# model = "anthropic/claude-opus-5-6"   # and effort; unset = the agent's default
# write = true                  # false: read-only
# prompt = ""                   # extra instructions
# roles = ["rexomp_tab"]        # settings roles that see it and may start it, exact; unset = every role
# explicit = false              # true: only when named, never on an agent's own initiative
# enabled = true

[spawn]
branch_template = "{slug}"
ready_worktree = false          # true keeps one worktree prepared ahead for the next spawn (§7.8)
worktree = true                 # false: rexompTabs run in the main checkout, no worktree, branch or PR (§7.9)

[worktree]
location = "auto"               # auto | sibling | zed
# dir = "~/worktrees"           # optional base dir of either layout, `~` or relative to the root

[timeouts]                      # §12.1 deadlines, in ms: rex_ms, git_ms, git_worktree_ms, fetch_interactive_ms,
rex_ms = 3000                   # fetch_background_ms, git_status_ms, gh_ms, omp_config_ms

[ui]
button_style = "two-tone"       # two-tone | left-bar | outline | marker
button_compact = "auto"         # auto | always | never
button_images = true            # buttons as images where kitty graphics work; text otherwise
icons = true
tab_pr_emoji = true             # PR state emoji in rexompTab tab names (🔀 merged, ⏳ checks running, ✅ ready to merge)
screensaver = { enabled = true, idle_minutes = 10 }
work_band = true
subagent_pane_percent = 18      # agent column width, % of the tab (10–50); never under 30 columns
subagent_layout = "auto"        # column | top (a strip above the agent pane) | auto: top under 240 columns
subagent_view = "auto"          # panel | panes | auto: the panel once a subagent is enabled, else a pane per native one (§14.10)

[editor]
# command = "/Applications/Zed.app/Contents/MacOS/cli"   # run directly (no shell, so no aliases);
# name = "Zed"                    # unset: zed on PATH, else Zed.app's cli; the label follows the real program

[inbox]
on_open = "hold"                # pings waiting when a master opens join its context, no turn; "deliver" starts one

[wrap]
delivery = "pr"                 # pr: open a PR, wrap once merged | trunk: merge into main with --no-ff, push, wrap
instructions = ""               # free text added to the rexompTab's delivery rule

[rexomp_tab]
respawn_note = "silent"         # a reopened rexompTab resumes with no first message; "message" sends the note

[plugins]
enabled = ["scripts"]           # built-ins and external names
[plugins.deploy-panel]
env = ["DEPLOY_TOKEN"]          # env allowlist passed to the process
```

### 12.4 Project identity and paths

- Root:
  - `git rev-parse --git-common-dir`; if its basename is `.git`, the root is its parent, else the toplevel of that dir (Spec §0).
  - With no git dir and `REXOMP_STATE` set, fall back to `masters.json.root` (Spec lesson 5).
- Project id: `<basename>-<first 6 hex of sha256(realpath root)>`. Two clones with the same basename no longer collide; the display name stays `<basename>`.
- Paths:
  - state: `$XDG_STATE_HOME/rexomp/<id>/` (`0700`);
  - config: `$XDG_CONFIG_HOME/rexomp/`;
  - launch packages: `$XDG_DATA_HOME/rexomp/omp/<version>-<hash8>/`.
- Socket: `$STATE/core.sock`. If the path exceeds 100 bytes (the macOS `sun_path` limit is 104), use `/tmp/rexomp-<uid>/<id>.sock` in a `0700` dir.

### 12.5 State schema

- Every JSON file has `{"schema": N, "seq": <n>, ...}`. `seq` is the core's commit counter at the file's last write.
- The **core is the only committer** (OQ-4, decided). There is no state lock.

**Intents**: the only write path for clients.

- File: `intents/<op-id>.json` = `{id, at, client: {kind, pid, role?, block?}, op}`.
- Written as tmp + `fsync`, then `link()` into place. `link` fails if the name exists, so an intent is never overwritten. Then the dir is fsynced.
- **Op ids** are ULID-like, `<48-bit ms><80-bit random>`, with two ordering rules:
  - **Monotonic per client**: an id is greater than the client's previous one.
  - **Causal across clients**: a client that read pending intents makes its id greater than the largest id it saw. An op made after seeing another op always sorts after it.
  - Independent ops from different clients sort deterministically by id.
- **Effects first, intent second**: the intent describes an effect that already happened (`RexompTabSpawned{worktree,…}`, `PaneOpened{block,…}`, `WrapCommitted{…}`). An intent never asks the core to perform an effect.
- Not intents:
  - create-only files (briefs, summaries, asks, inbox messages and claims, logs; §6.5);
  - ephemeral status (`agent.report`), which lives in the core's memory and cache. Without a core it is dropped and the Rex `program_status` fallback applies (§14.3).

**Apply**, in the core only, in id order. Triggered by the `intents/` watch, `intents.kick` and the startup drain:

1. If `op.id` is in the **applied index** (`applied.idx`, the ids of the last 100 k applied ops, rebuilt from the journal), delete the intent: done.
2. Append `{seq: n+1, op}` to `journal.jsonl` and `fsync` (rotated at 1 MB; the index keeps the ids).
3. Apply `domain::reduce(state, op)`, a pure function, and write each touched file (tmp + `fsync` + `rename`) with `seq = n+1`.
4. Unlink the intent.

**Idempotency and dedup:**

- **Every op is idempotent by construction.** Ops set keyed entity fields to absolute values: `RexompTabRexTab{slug, block, window}`, `InitRetry{slug, retries: 3}`. There are no increments or appends without a key. Applying an op twice gives the same state.
  - The overlay can therefore fold an intent the core has just applied, and nothing breaks.
- Exact duplicates are dropped by op id (step 1).
- On startup, journal entries with `seq` greater than a touched file's `seq` are replayed (a crash between steps 2 and 3). A crash between steps 3 and 4 leaves an intent whose id is in the index, so it is deleted.
- Ids order the apply, but a late-linked intent with an older id is still applied, never skipped. Causality holds because a client only derives a larger id from intents it has seen linked (rule above).
- The reducer also dedups by **semantic key**. For example, a second `MasterStarted{block}` for the same block, or `StepDone{slug, step}` already recorded, is a no-op.
- An op that conflicts with the state at apply time is **rejected, never half-applied**. Example: `RexompTabSpawned` for a slug that became active in between, which git's own refusals make unlikely.
  - It moves to `intents/rejected/` with the reason and is logged. The core keeps the newest 100 rejected intents.
  - `rexomp core status` and `rexomp doctor` list it.
  - Its effect is already done, so the rejection message says how to reconcile it (for example `rexomp wrap --slug S --result cancelled`).

**Overlay reads** (read-your-writes, every client):

1. Read the state files.
2. List `intents/` and fold every pending intent, in id order, through the same reducer. Idempotency makes it harmless to fold an intent the core applied between steps 1 and 2.
3. If a file's `seq` changed during the read, read again, at most 3 times. This gives a consistent snapshot without a lock.

A typical read parses 0–3 small files and takes well under 10 ms (§5.2).

A reader that needs no memory, such as the dashboard's state sources, reads the state files without the memory tree. Pending memory writes are then left out.

**Backlog**: pending intents never expire. `rexomp core status` shows `N pending, oldest <age>`, the last core crash and the log tail. Dashboards show `core offline · N pending` (§5.1 rule 2).

| File | Shape (abridged) | Normal writer | Readers |
|---|---|---|---|
| `project.json` | `{schema,seq,id,name,root,created_at,imported_from?}` | first launch | all |
| `masters.json` | `{schema,seq,masters:[{id,block,rex_session,window,pid,pid_started?,session_file,agent?,model?,effort?,defaults?:{model?,effort?},started_at,last_active_at,dashboard_block?}]}` (`agent`: `omp`, `claude`, `codex` or `agy`, the agent the master was started with; absent = omp; `model`, `effort`: the last `--model` and `--effort` it was started or resumed with, absent without one; `defaults`: what the config gave it at its first start for what no flag named (an omp `@role` by its name, §14.9), a missing field being the harness's own default; no `defaults` = a record from before 1.63.0, which follows the config; a later register without `agent` keeps them all) | core (from intents by the launcher and the extension) | launcher, core, inbox |
| `rexomp-tabs.json` | `{schema,seq,rexomp_tabs:[{slug,type,title,branch,base,parent?,in_place?,worktree,location_policy,rex_session,block,window,tab,status,model,effort?,defaults?:{model?,effort?},prepared,links:[{source,id,url,title}],session_file,agent?,created_at,wrapped_at?,result?,wrap?:{result,started_at,committed_at?,steps_done:[]},pr?:{number,url},agent_process?:{pid,started?}}]}` (`agent_process`: what its agent runs in, §9.1; absent while its pane starts and in a record from before it existed; `parent`: the parent's slug, child tabs only, §7.7; `in_place`: true for a tab spawned with `spawn.worktree = false`, absent otherwise, §7.9; `agent`: the agent resolved at spawn, absent = omp, used by respawn and the transcript readers; `model`, `effort`, `defaults`: as for a master, the flags being those of spawn and respawn; `pr`: the tab's last PR seen by `_pr-refresh`, which `rexomp review` uses when gh fails) | core (from intents) | everyone, via the overlay |
| `panes.json` | `{schema,seq,panes:[{pane_id,block,anchor,col:L\|R,kind:agent\|service\|ask\|onboarding\|init\|band\|panel\|sub,label,key,rows?,state:running\|idle\|closing,done_at,host_pid,runner_pid?,child_pgid?,owner_pid?,created_at}]}` (`rows`: the content rows a band asks for; `panel` and `sub`: §14.10; a row of a kind this version does not know is left out) | core (its own layout, or `PaneOpened` intents from clients) | layout, wrap, reinit |
| `intents/<op-id>.json`, `intents/rejected/` | §12.5 | clients (append-only) | core (apply), every reader (overlay) |
| `journal.jsonl` | applied ops | core | core (replay) |
| `inbox/{new,claimed/<m>,done}/<ulid>.json` | message (§6.4) | writers / ext | ext, core |
| `inbox/tabs/<slug>/{new,claimed/<block>,held/<block>,done}/<ulid>.json` | a rexompTab's own inbox (§7.7) | children, parent / ext | ext, core |
| `subs.json` | `{schema,seq,subs:{<id>:{id,name,title?,caller:{block,role,slug?},agent,model?,effort?,write,cwd,rex_session,block?,status:starting\|working\|blocked\|done\|failed\|stopped,session?,transcript?,started_at,resumed_at?,ended_at?,answer?}}}`; absent until the first sub (§14.10) | core (from intents, and its own) | `rexomp sub`, panel, wrap, restart, `_codex` |
| `subs/<id>/` | `task.md`, `instructions.md` (the definition's `prompt` when it started), `prompt.md`, `answer.md` | `rexomp sub`, `_sub`; the core for `answer.md` | `_sub`, the caller |
| `side-agents.json` | `{schema,seq,side_agents:[{id,role,block,pane?,cwd,trigger?,close_on_apply?,agent,model?,effort?,defaults?,session_file?,process}]}`: the ask, dashboard, trigger and setup agents that run (§9.1), `id` naming `asks/<id>.md`; absent until the first one | core (from intents) | `_restore-pane`, `resume`, `_run-agent` |
| `views/<key>.json`, `views/<key>.done` | a native subagent the panel lists, `{key,anchor,name,harness?,agent_type?,transcript,started_at,ended_at?}` (§14.10), and the done mark of a view (§15.4) | `rexomp pane open`, `pane done` | the panel, `rexomp view` |
| `native/<harness>-<hash>/` | the subagent types a harness got at launch (§14.10); removed once no launch used it for 30 days | launcher | omp, Codex |
| `inbox/subs/<id>/…`, `inbox/agents/<block>/…` | as a rexompTab's: what a sub gets, and what its caller gets when it is no rexompTab (§14.10) | caller, core / ext | ext, core |
| `sessions/<block>.json` | `{id,transcript}`: the conversation a Codex or agy TUI shows (§6.4) | `_codex`, `_agy`, their hooks | `_codex`, `_agy` |
| `terms/<id>/` | `meta.json {label,cmd,cwd,owner_pid,slug?,pane_id}`, `log`, `exit` | term, runner | term, wrap |
| `inits/<slug>/` | `meta.json`, `log`, `log.1`, `exit` | runner, reinit | init-wait, dashboard |
| `attachments/<hash>.<ext>` | an image of a temporary folder that a text handed to another agent names, kept like `asks/` and `drafts/` (§7.7) | the command that hands the text over | the agent that gets it |
| `asks/<id>.md`, `prompts/<role>.md`, `prompts/rexomp_tab/<slug>.md` | text; a rexompTab's prompt goes at its wrap | ask, launcher | the agent |
| `cache/` | `pr.json` (branch → PR, or `null` when looked up and none found; pruned after each refresh to the branches of rexompTabs in state), `omp-roles.json` (§7.6), `sources/<view>/`, `plugins/<plugin>.panels.toml`, `dinoculus/<sha>/…` | `pr.json` by `_pr-refresh`; `omp-roles.json` by the launcher | TUIs (first frame), CLI |
| `assistant/seen/<source>.json` | ≤500 ids per source | core | core |
| `triggers/<id>.json` | `{schema, seen?: [≤500 event ids], last_run_ms?, last_error?, fired, fired_since, events: [≤3 {at_ms, title, target}]}` (§16.9) | core | core, `rexomp trigger list` |
| `sync-main.json` | `{at,result,reason,old,new}` | sync-main | dashboard |
| `codex-hooks/<session>/` | what `_codex-hook` keeps between two events of a Codex session (checkout baseline, last memory index, open subagent panes); removed after 30 days untouched (§14.7) | `_codex-hook` | `_codex-hook`, `_codex` |
| `agy-hooks/<session>/` | the same for `_agy-hook`, and the session's `package/` (hooks, rules, skills); removed after 30 days untouched (§14.8) | `_agy`, `_agy-hook` | agy, `_agy-hook`, `_agy` |
| `memory/…` | §6 | §6 | §6 |
| `memory.json` | `{schema,seq,done:{<week>:{<slug>:line}}}`: commit point of every memory op; the markdown under `memory/` is written just before it | core | core, overlay |
| `core.lock` (leader election only), `layout-<session>.lock` (advisory, effects only), `locks/pr-refresh.lock` (one `_pr-refresh` at a time), `core.spawn`, `core.sock`, `applied.idx`, `logs/` | — | — | — |

**Retention**: rexomp removes what nobody reads any more.

- At start, then every 24 h, the core:
  - queues `RexompTabsPruned{wrapped_before}`, which removes the wrapped rexompTabs whose `wrapped_at` is more than 30 days old, and with a removed parent its wrapped children. `rexomp ls` and `rexomp-tabs.json` no longer show them, and `rexomp wrap --slug` can no longer retry them. The done log keeps their history;
  - deletes the `inbox/done/` messages last modified more than 30 days ago (the time they were posted). A message posted again after that is delivered again.
- `intents/rejected/` keeps the newest 100.
- On the same schedule, a sub that ended more than 30 days ago and has no block left is removed, with its `subs/<id>/` and its inbox. `inbox/agents/<block>/` goes when that block closes.
- `terms/<id>/` is deleted 7 days after its `exit` file was written, the next time a term is created. A term with no `exit` file is kept.
- Helper logs are emptied past 256 KB (§12.2).
- `masters.json` and the done log are kept on purpose: `rexomp resume` reads `masters.json`, and the done log is the history.

**Migrations**: `store::migrate` upgrades each file N→N+1 in order at load, keeping a `.bak` of the previous version. A newer schema than the binary knows makes it read-only, with one warning; it never crashes.
- Before loading or replaying anything, the core renames `workers.json` to `rexomp-tabs.json` when the new file does not exist yet.
- Schema 1 → 2 renames the `workers` key of `rexomp-tabs.json` to `rexomp_tabs`; other files are unchanged.

### 12.7 IPC protocol (clients ↔ core)

- Transport and auth:
  - JSON-RPC 2.0, newline-delimited, over the Unix socket.
  - The socket is `0600` inside the `0700` state dir.
  - The core checks the peer uid with `getpeereid` (macOS) or `SO_PEERCRED` (Linux) and drops other uids.
- Handshake: `hello {protocol: {major, minor}, client: {kind, version, pid, role?, block?}}` → `{protocol, core_version, project}`. The protocol is at major 2 (`PROTOCOL_MAJOR` in `rexomp-proto/src/lib.rs`), minor 2 (`PROTOCOL_MINOR` in `rpc.rs`).
  - With a different `major`, the client stops using RPC: it keeps appending intents and reading the overlay, which do not depend on the protocol. A core of an older `major`, or of the same `major` and an older build version (`core_version`), is stopped by the newer client at the handshake: it sends SIGTERM, waits up to 3 s, starts a core from its own binary, which migrates the state at open, waits up to 2 s for it to answer and goes on with it; if the old core does not stop, the client keeps using it when its `major` matches (self-update skew, §20.3). A newer core is never touched.
  - The check runs only in calls that do the handshake: `rexomp core status`, `rexomp doctor`, the dashboard (its core link and agent status) and the master's inbox link. `intents.kick` sends no `hello` (§5.1), so a write command never replaces an older core. After an update, the new core runs from the next master launch, or from the next `core status` or `doctor`. Until then the old core keeps applying kicked intents.
  - `minor` versions are additive: unknown methods return `-32601` and the client falls back.

| Method (client → core) | Params → result | When the core is unreachable |
|---|---|---|
| `hello` | see above | the client stops using RPC |
| `subscribe` | `{topics, master?, tab?, agent?, sub?}` → `null`, which is an answer like any other (only a missing result or an error is not), then keeps the connection open for notifications. Topics: `state`, `inbox`, `memory`, `plugins` | the master's inbox link polls the inbox, the extension watches `inbox/new/`, the dashboard retries with backoff |
| `intents.kick` (notification, no reply) | no params: apply now | the core's `intents/` watch on its next start |
| `master.register` (notification) | `{id, block, pid, session_file?}` | the extension runs `rexomp _ext master.register …` |
| `agent.report` (notification) | `{block, role?, slug?, state?, activity?, todo?, transcript?, session?, sub?}` | dropped, except the transcript path, which the extension hands to `rexomp _ext agent.report …` |
| `agent.status` | → `{reports, statuses}`: the last reports and Rex program states, by block (each agent's own record, §14.3) | the dashboard gets `null` |
| `plugin.call` | `{plugin, method, params, deadline_ms}` → the plugin's answer; `-32001` when the core does not host the plugin, `-32002` for the plugin's own failure | the client runs the plugin itself |
| `plugin.command` | `{plugin, name, args, tty, deadline_ms}` → `{code, output}` | the client runs the plugin itself |
| `plugin.status` | → the core's plugins: running, crashes, broken (read by `rexomp plugin` and `doctor`) | no core view of the plugins |
| `plugin.reload` | → the core rebuilds its plugins (sent by `rexomp plugin enable\|disable`) | nothing to reload |
| `core.status` | → `{version, pid, pending, masters, subscribers}` | `rexomp core status` reads the state dir directly |

| Notification (core → client) | Payload |
|---|---|
| `state.changed` | `{topic, rev}` |
| `inbox.available` | `{count, tab?, agent?, sub?}`: the inbox of the one named, the masters' when none is |
| `memory.changed` | `{path, rev}` |
| `plugin.invalidate` | `{plugin, source}`: a plugin's `data/invalidate`; dashboards showing `plugin:<plugin>/<source>` refetch |

---

## 13. Layout engine

### 13.1 Model

The model is built from `rex api call -s S session.view`, which returns windows → layers → layout tree, with each node either a leaf `{block_id, rect}` or a split `{split_id, direction, before, after}` **[verified schema]**. The core keeps it fresh by refetching on `session_view_changed` (the event carries a monotonically increasing `revision`) **[verified]**.

```rust
pub struct RexView { pub session_id: String, pub revision: u64, pub windows: Vec<ViewWindow> } // ViewWindow: every block + the tiled layout
pub enum Node { Leaf { block: String, rect: Rect }, Split { id: String, dir: Dir, ratio: f64, before: Box<Node>, after: Box<Node> } }
// Pane rows are `state::Pane` (§12.5); `col` is set at open from the kind and the arrangement, and the planner reads it: agent → L (the agent column right of the anchor, or the strip above it), ask (the setup agent, `/rx-config`) → Stack (the anchor's own column: above the anchor in `column`, below it in `top`), onboarding → L in `column`, R in `top`, service → Command (the command column between the agent area and the right area), init → R, band → none (top of the right area).
pub struct OpenReq { pub anchor: String, pub kind: PaneKind, pub key: Option<String> }
pub enum LayoutOp {                            // geometry only: the executor adds the label and the host command
    Split { target: String, side: Side, ratio: u8 },
    NewSplit { anchor: String, dir: Dir, side: Place, ratio: Option<f64> },
    Handoff { pane: String },
    Resize { before: String, after: String, dir: Dir, ratio: f64 },
    Noop { pane: String },
}
impl Layout {                                  // times are Unix ms from the `Clock`
    pub fn plan_open(v: &RexView, panes: &[Pane], req: &OpenReq, now: u64, fit: Fit) -> Result<Vec<LayoutOp>, PlanError>; // band kind → plan_band
    pub fn plan_equalize(v: &RexView, panes: &[Pane], anchor: &str, fit: Fit) -> Vec<LayoutOp>;
    pub fn fit_agent_column_percent(configured: u8, tab_columns: Option<u16>) -> u8; // ≥ 30 columns, ≤ 50%
    pub fn fit_strip_percent(tab_rows: Option<u16>) -> u8; // ≈ 6 rows, ≤ 50%; unknown rows count as Rex's 24
    pub fn fit_arrangement(configured: SubagentLayout, tab_columns: Option<u16>) -> Arrangement; // auto: top under 240 columns, else or unknown column
    pub fn arrangement(v: &RexView, panes: &[Pane], anchor: &str, wanted: Arrangement) -> Arrangement; // the anchor's L panes keep theirs, else its Stack panes
    pub fn column(kind: PaneKind, arrangement: Arrangement) -> Option<Column>;
    pub fn plan_band(v: &RexView, panes: &[Pane], anchor: &str, key: Option<&str>) -> Result<Vec<LayoutOp>, PlanError>;
    pub fn prune(v: &RexView, panes: &[Pane]) -> Vec<String>; // rows of this session (anchor alive) whose block is gone
    pub fn reusable(v: &RexView, panes: &[Pane], req: &OpenReq, now: u64) -> Option<LayoutOp>;
}
```

### 13.2 Rules (Spec §4.2, kept except the sizes: each column's width is set once, when it opens, and every height share is equal)

A tab is laid out as `[ stack / anchor | agent column | command column | right area (band on top, column R below) ]`. The band keeps the full height; subagent views and the onboarding pane (column L) stack in one narrow column directly right of the anchor, `ui.subagent_pane_percent` (18%) of the tab width, never under 30 columns and at most 50%. Service panes (column Command: Work pane Tasks, the dashboard's tasks, an agent's service commands through `rexomp term`: omp's named bash calls, Claude Code's background ones, §14.5) stack top to bottom in their own full-height column, right of the agent column (of the anchor without one) and left of the right area. The omp extension blocks an agent's own `rex split` bash calls and points it to a named bash call, which becomes a service pane in that column, so a command never stacks under the agent. Ask panes (kind `ask`: the setup agent, `/rx-config`) stack in the anchor's own column, above it (Stack): the anchor keeps half of that column's height and they share the other half equally; without them the anchor keeps the full height. The ask and dashboard agents (`/rx-ask`, `/rx-dashboard`) are not panes of this tab: each opens in its own Rex tab (§9, §18.6). The executor measures the tab once per open, equalize or plan: the anchor's columns and rows (`rex block call size`) over its width and height fractions in `session.view`; when that fails, the configured percent applies.

`ui.subagent_layout` picks that arrangement: `column` (the layout just described), `top`, or `auto` (default): `top` when the tab is under 240 columns, `column` when it is wider or its width is unknown. A tab Rex has not shown yet reports 80x24 for the anchor; that size counts as unknown for the arrangement, the column width and the strip height. In `top`, subagent views (column L) sit side by side in a strip about 6 rows high (`ceil(600 / tab rows)` percent, at most 50%; 24 rows when unknown) directly above the anchor, spanning its width: `[ strip / anchor / stack | command column | right area ]`. Ask panes then stack below the anchor, in its column under the strip: the anchor keeps half of the height under the strip and they share the other half. The onboarding pane joins column R with the init, under the band, which keeps the full height on the right. The choice is made for an anchor without L or Stack panes only: once it has some, their place (L panes above the anchor or right of it, else Stack panes above or below it) wins, so a resize or a config change never moves panes; it applies when they are all closed. Equalize measures again, so the strip gets its real height once the tab is shown; a column opened while the tab was unshown keeps the width it got then. When Rex's "Autobalance splits" setting is on, `rexomp config show` and the onboarding settings step show a warning on the `ui.subagent_layout` line, since Rex then evens out the splits rexomp places.

Column widths are fractions of the tab. A new column's width is measured against what it splits (the rects of that area's leaves, `max(x + w) − min(x)`) and turned into the op's ratio, at most half of it: a `NewSplit` after the area gets `ratio = 1 − width / area`, a `Split` gets `round(100 × width / target)`. The agent column gets `percent` of the tab; the command column and a first R pane without a band get a narrow share computed like the agent column's default (18%, never under 30 columns, at most 50%); a band opening the right area gets 35%. Opening a column takes its width from every column it splits, in proportion; after that rexomp never resizes a width, so a width the user set stays. The Rex app may resize a new split after rexomp's call, so the plan follows a new column's placement with a `Keep` op and the executor puts that one split back to its planned ratio right after the open and again 300 ms later.

1. **Agent reuse**, only for `kind=agent`:
   - Same key, block alive and running → `Noop`.
   - Same key, done within 12 s → `Handoff`.
   - Else the oldest agent pane of this anchor with `done_at > now−12 s` → `Handoff`.
   - Other kinds always get a new pane.
2. **Own column exists** (L, Command, R or Stack) → `Split{target: last block of the column by rect.y, side: below, ratio: 50}`; in the strip, `side: right` from its last pane.
3. **No own column yet**:
   - Agent, or onboarding in `column` → `Split{target: anchor, side: right}`, with the ratio giving it `percent` of the tab; with a stack, `NewSplit{anchor: split holding exactly the anchor and its stack, direction: horizontal, side: After, ratio}` instead, so the stack stays in the anchor's column. In `top`, an agent → `Split{target: anchor, side: above, ratio: strip percent}`, or with a stack `NewSplit{that split, vertical, Before, strip percent}`, so the strip spans the anchor and its stack.
   - Ask → `Split{target: anchor, side: above, ratio: 50}` in `column`, `side: below` in `top`.
4. **No command or R column yet**:
   - Service, with agent or stack panes: the split whose leaves are exactly the anchor, its stack and the agent column (or strip) → `NewSplit{anchor: split, direction: horizontal, side: After, ratio}`, right of them and so left of the band and column R; if no such split exists, `Split{target: first agent pane (else the anchor), side: right, ratio}`. The ratio gives it the narrow share.
   - Init, or onboarding in `top`, when the anchor has a live band → `Split{target: band, side: below, ratio: 50}`.
   - Init, or onboarding in `top`, without a band, with agent, stack or command panes: the split whose leaves are exactly the anchor, its stack, the agent column (or strip) and the command column → `NewSplit{anchor: split, direction: horizontal, side: After, ratio}`, right of them; if no such split exists, `Split{target: first command pane (else the first agent pane, else the anchor), side: right, ratio}`. The ratio gives it the narrow share.
   - Else → `Split{target: anchor, side: right, ratio}` with the narrow share.
5. **Equalize** after every open or close:
   - Width: never resized. In `top`, the split between the strip and the anchor's column gives the strip its percent, and every horizontal split inside the strip gets `|before leaves| / |all leaves|`, so its panes are equally wide.
   - Height: every vertical split inside a column gets `Resize{ratio = |before leaves| / |all leaves|}`, so its panes are equal. In the right area, the bands (top to bottom) and column R form one column: a band with `rows` keeps `(rows + 4) / tab rows` of the height (4 rows of Rex chrome, measured) when the tab's rows are known, and every other pane shares the rest equally; with unknown rows, or fixed bands taking the whole height, all its panes are equal. In the anchor's column, the anchor keeps half and its stacked panes share the other half equally (1 pane: 50/50, 2 panes: 25/25); in `top`, that is the height under the strip. Rex rounds to whole cells; any spare cell goes to the first pane.
   - `resize_pane` takes `before_block_id`, `after_block_id`, `direction` and `ratio` **[verified]**. Its `ratio` is the before part's fraction, matching eclips' formula **[verified schema description]**.
6. **Auto-close**: done → `done_at = now` → handoff window of 12 s → the host exits at 15 s → `plan_equalize` 1 s later (the delay covers Rex's close animation; Spec §4.2). The 12 s reuse limit stays under the 15 s close, so a handoff never races the close (Spec lesson 12).
   - The panel of subagents and a sub on show (§14.10) have no such close.
7. **Reclaim on respawn**:
   - Rows anchored at a dead block are pruned.
   - A resumed subagent reclaims its view by key (rule 1).
   - A rexompTab whose tab died gets fresh panes in the new tab.

**rexomp 0.15 places subagent panes differently** (`subagent-panes.md`): in the tab's right column under the Work pane, sized by `work.subagent_pane_percent` (30). rexomp gives agent views and the onboarding pane their own column right next to the anchor, 18% of the tab by default (`ui.subagent_pane_percent`), never under 30 columns, capped at 50%, stacked and equalized; the setup pane stacks in the anchor's own column; services stack in the command column right of the agent column; the init goes to column R under the band, right of the command column. Why: the anchor and the Work pane (the band) keep their full height however many subagents or commands run, the subagent views stay together beside the agent that runs them instead of stacking under one pane, and the panes are planned from IDs by tested pure code.

### 13.3 Bands (dashboard panes or Work pane)

A band is a pane of kind `band`, at the top of the right area, right of the command column (else of the agent column, else of the anchor). An anchor's bands stack top to bottom; alone, they are the whole right area at full height; with R panes below the last one, they are panes of column R (equalize, §13.2). Agent and service panes never go below them. A band is placed by `plan_band`, following Spec §4.3, around the R panes only; a band of the same key already there needs nothing:

- Another band of the anchor: `Split{last band, below, 50}`.
- No R pane: like a first R pane (§13.2 rule 4), with 35% of the tab: `NewSplit{split holding the anchor, its stack, the agent column and the command column, horizontal, After, ratio}` with agents, a stack or services, else `Split{anchor, right, 35}`.
- One R pane: `Split{pane, above, 50}`.
- Several R panes: `NewSplit{split holding exactly the R panes, vertical, Before}`, then equalize.

Where bands go:

- **Master tab**: the dashboard panes, one Rex pane per entry of `[views.master] panes` (§17.2), created at launch by a detached `rexomp dashboard _panes` (log `band.log`), labelled `Rexomp: <pane label>`. Each is keyed `band-<block>-<index>-<panels>` and asks for its measured `rows` (none for a pane that shares the height). `LayoutExec::open_stack` reclaims the stack when every key and rows match the master's live bands, else closes them all and opens the stack again, top to bottom. Wrap never closes them.
- **rexompTab**: the Work pane band (rexomp's Work pane, labelled `Rexomp: Work`), created after spawn, keyed `band-<block>`. Configurable with `ui.work_band`.

### 13.4 Executor

- Runs ops one at a time per session.
- Each `Split` returns `.block_ids[0]` (`rex split … --json`) **[verified]**. `NewSplit` returns the created block ids.
- Refetches the view right after a placement and plans the equalize on it. If the new block is not in that view, it reads the view once more at once; if the block is still missing, it skips that equalize, and the next one catches up. Plans are always made against a fresh view. A placement Rex refuses (a block or split that just went away) is planned once more on a fresh view.
- Each pane's command waits in `handoff/<pane_id>.json` (written tmp + rename) before the split, so the host's first start and a handoff are the same read.
- Panes start as `rexomp _pane <pane_id>`. The real argv lives in the pane's spec file and is handed over through the host. This makes every pane reusable and handoff uniform.
- Rex calls go through `rex split`, `rex api call -s S session.new_split|session.resize_pane` and `rex block close` (all used by eclips, Spec §4.1).

### 13.5 Concurrency

- Layout **effects** for one session are serialized. State is never locked; pane rows are committed by the core alone (§12.5).
  - With the core up, its actor serializes them.
  - With the core down, the client takes an advisory `flock(layout-<session>.lock)` around plan + execute.
    - The lock covers Rex calls only, never state. The wait is bounded at 1 s, after which the step goes ahead anyway: equalize is idempotent, and the core's next view snapshot reconciles everything.
    - The client plans against a fresh `session.view` plus the overlay `panes.json`, then queues `PaneOpened`.
- **Rex sweep**: every 15 s, the core lists the blocks of each Rex session of the project (`rex block ls`) on a thread, one sweep at a time. A pane row or a rexompTab's tab is marked closed only when its block is missing from every session's list. If any session's list fails, that sweep marks nothing.

### 13.6 Tests

- Table-driven fixtures of `session.view` JSON, plus a `FakeRex` that simulates splits in memory.
- Property tests with `proptest` over random open and close sequences check these invariants:
  - the anchor is the leftmost and keeps full height, or the bottom half below its stacked ask panes, which share the other half and its width; its column shares the width left by the agent column equally with the command column and the right area;
  - the agent column sits directly right of the anchor, 18% wide by default, full height, its panes stacked;
  - the command column sits right of the agent column (of the anchor without one), full height, its panes stacked;
  - the band and column R sit right of the command column (else of the agent column) and reach the right edge;
  - each column's heights are equal within ±1%;
  - the bands stay on top of column R, those with `rows` at their height when the tab's rows are known;
  - reuse happens only within 12 s.

---

## 14. omp integration

### 14.1 Loading the embedded extension

The validated decision said to load the extension with `--plugin-dir`. A probe on **omp 19.4.0** shows that does not work for extensions **[verified]**:

- `--plugin-dir <pkg>` with `package.json#omp.extensions` **did not load the TS extension**. The factory never ran.
- It did load `commands/*.md`, but only when `.claude-plugin/plugin.json` was present, and then namespaced as `/probe:probemd`.
- `-e <pkg dir>` (an explicit extension package) **loaded the extension and its sibling `commands/`**, un-namespaced (`/probemd`).
- `extension-loading.md` confirms that explicit package dirs authorize sibling commands, skills, rules, prompts and hooks. `cli-reference.md` documents `--plugin-dir` only as "local plugin directory to discovery". `--no-extensions` still honors `-e`.

**Design**: the binary materializes `omp-extension/` into `$XDG_DATA_HOME/rexomp/omp/<version>-<hash8>/`, writing it only if that dir is missing (atomic dir rename). It then passes **`-e <that dir>`**.

- The dir contains `package.json` (`omp.extensions: ["./rexomp.ts"]`), `rexomp.ts`, `lib.ts`, `ask.yml`, `sub.yml` and `only.yml` (config overlays, §14.10), `commands/rx-{spawn,wrap,ask,respawn,reinit,config,dashboard}.md` and the skills `skills/rx-cli/` (with `wrap.md`, the wrap steps shared by `/rx-wrap` and the rexompTab prompt) and `skills/rx-config/`.
- **Every slash command and skill rexomp ships is prefixed `rx-`**, including plugin-contributed ones (§14.3). omp's built-in commands are dispatched before extension commands, so an unprefixed name can be shadowed: omp 19.4's built-in `/setup [providers]` hid a rexomp `/setup` **[verified]**. No omp 19.4 built-in starts with `rx-`.
- There is still no global plugin link and nothing in the user's omp dirs, so the intent of decision 4 is kept.
- Decided (OQ-1 closed).

The extension finds the binary through `REXOMP_BIN` and the socket through `REXOMP_SOCKET`. It uses Bun's `Bun.connect({unix})`.

### 14.2 Gate and roles

- The extension returns without doing anything unless `REXOMP_ROLE`, `REXOMP_STATE` and `REX_BLOCK` are set (Spec §5.2).
- Prompts: embedded `prompts/{master,rexomp_tab,ask,trigger,dashboard,sub}.md` are rendered by the launcher and passed as `--append-system-prompt <file>`. The ask, trigger and dashboard roles also get `--config <pkg>/ask.yml` (`tools.approvalMode: yolo`).
- `rexomp_tab.md` also gets `{{parent}}` (the parent's slug, `none` without one), `{{brief}}` and `{{summary}}` (the tab's brief and summary paths, nested under the parent for a child, §7.7). Its `{{delivery}}` is the delivery rule of `wrap.delivery` (`pr` or `trunk`), then "Wrap only when the task is 100% done", then `wrap.instructions`; for an in-place tab (§7.9) it is instead: never commit nor push, tell the user the work is uncommitted in the main checkout with the files changed, wrap only when the user asks, then `wrap.instructions`.
- Mode placeholders, shown below as (worktree text | in-place text), take the in-place text for an in-place tab (from its recorded `in_place`) and for a master whose project has `spawn.worktree = false`:
  - `rexomp_tab.md`: `{{checkout}}` (owns its worktree, commits and pushes, `init-wait` and `/rx-reinit` | works in `{{root}}` with no worktree, branch or PR, never changes git state, no init); `{{reviews}}` (PR report and review pings, fixed in the worktree | shares the checkout with other tabs: never revert, stash, reset or reformat others' files, check `git status` first); `{{children}}` (children one per PR, tracked by branch and PR | one per part, same checkout, tracked by files changed); `{{milestones}}` (a PR opened or merged | the work ready for review, with the files changed).
  - `master.md`: `{{tab_home}}` (its own git worktree and Rex tab | its own Rex tab in the main checkout); `{{spawn}}` (the `/rx-spawn` line: worktree + rexompTab | a rexompTab in the main checkout that never commits or pushes and wraps when the user asks).
  - A user override (`<config>/prompts/rexomp_tab.md` or `master.md`) without these placeholders keeps its own worktree wording in in-place mode; only a `{{delivery}}` it contains switches.
- Prompt overrides (P11): a file `$XDG_CONFIG_HOME/rexomp/prompts/<role>.md` replaces the embedded one, and `<role>.append.md` is appended to it. They are rendered with the same variables, need no rebuild, and are read at each launch.

### 14.3 Hooks and what they send

All core-bound messages are fire-and-forget (§5.1 rule 7).

| Event | Condition | Action |
|---|---|---|
| `session_start` | main, master | `master.register{block,pid,session_file: ctx.sessionManager.getSessionFile()}`; start the inbox watch and the 15 s sweep with `ctx.setInterval`; deliver pending messages |
| `session_start` | main, rexompTab | `agent.report{transcript}` → `rexomp_tabs[].session_file`; start the tab's own inbox (§7.7) as a master does: recover, hold, subscribe with `{topics:["inbox"], tab: slug}`, watch and 15 s sweep |
| `session_switch`, `session_branch`, `session_tree`, `session_clear` | main | `/new`, `/resume`, `/fork`, `/branch`, `/tree` and `/clear` send no `session_start`: record the transcript again, put back in `new/` the claimed and held pings the new context lacks, then, 1 s later (omp still restores the model and the context after the event), hold again those that were held and deliver the others. `session_before_switch` and `session_before_branch` stop delivery until then |
| `message_start` | main, user message | Each `REXOMP-PING <id>` in it is delivered: `claimed/` → `done/` (§6.4) |
| 15 s sweep | main, idle for 2 min | A ping sent over 2 min ago that no turn showed is logged once in `logs/inbox.log` (`rexomp _inbox unread`) |
| `agent_start` / `agent_end` | main | `agent.report{state: working\|idle}` |
| `tool_execution_start` / `_end` | main | `agent.report{activity: input.i ?? intent ?? name}` (Spec §7.2 activity rules) |
| `tool_approval_requested` / `_resolved` | main | `agent.report{state: waiting}` |
| `tool_result`, `toolName == "todo"` | main | `agent.report{todo: phases}`, for the Work pane. This replaces jsonl scraping (Study §4) **[verified: the `tool_result` handler in `omp-extension/rexomp.ts` sends `event.details` as `todo`]** |
| `tool_result`, `toolName == "bash"` with `input.command` containing `gh pr create` | any agent | detached `rexomp _pr-refresh`, so a new PR's badge shows in seconds rather than on the next minute's refresh |
| `agent_start` | `ctx.agent.kind == "sub"`, name ≠ `advisor` | detached `rexomp pane open --kind agent --label "Subagent: " + sentenceCase(agent.id) --key <sessionId> -- <bin> view <file> --done-key <sessionId>` |
| `agent_end`, `session_shutdown` | sub, viewed | detached `rexomp pane done <sessionId>` |
| `tool_call` | `bash` with non-empty `input.name` and no existing `'<bin>' term ` | Rewrite to `env <FORWARD K='v'…> '<bin>' term --label '<name>' -- '<cmd>'`, escaping single quotes as `'\''` (Spec §5.2). FORWARD = `PATH` + the `REXOMP_*` variables + `REX_BLOCK`. |
| `tool_call` | master, ask, trigger, setup or dashboard role (main checkout, P10), or the memory dir for any role | Write guard (§14.4) |
| `session_start` / `agent_end` | ask, trigger, setup, dashboard | Git snapshot baseline and diff warning (Spec §5.2), both asynchronous (§14.4) |

- **Core link**: the queue holds at most 100 messages, oldest dropped. `hello` is written directly on connect, so the cap never drops it.
  - When the connect fails (no core, or the stale socket of a dead core), the queue is cleared, the queued messages that have a CLI fallback (`master.register`, the rexompTab's transcript report) go to `rexomp _ext`, and the next try waits 1 s.
  - A link that drops after it was up reconnects on the next event.
- **Fallback status**: omp already reports `idle`, `working`, `blocked` and so on with OSC 7501, and Rex exposes it through `com.superlogical.terminal.program_status` **[verified: an omp pane returns `{"state":"blocked","kind":"question","app":"omp",…}`]**.
  - The core reads it for blocks with no connected extension.
  - It is refreshed on block events from `rex events -s S`: `block_event` with `name: "program_status_changed"` (payload `record.state`), and `program_status_removed` when the child exits **[verified, preview.25]**.
  - A block has several records, told apart by their `id`: the agent's own has none, and each of its background jobs has one. The core keeps them apart, so a job's record, or its removal, never changes the agent's status. `program_status_removed` lists the ids it removes.
  - This retires the transcript-tail activity heuristics (Spec §7.2), which stay only as a last fallback in `domain`.
- **Slash commands contributed by plugins**: at load time the factory reads `$REXOMP_STATE/omp/commands.json`, written by the launcher from enabled plugin manifests (static, so no plugin process is involved). It calls `pi.registerCommand("rx-<plugin>-<name>", {description, handler})`, so plugin commands carry the `rx-` prefix too.
  - The handler either sends the rendered template with `pi.sendUserMessage`, or runs `rexomp <plugin> <cmd> <args>` through `pi.exec` and shows the result with `ctx.ui.notify`.

### 14.4 Write guards

- The ask guard is kept exactly (Spec §5.2) and also covers the trigger role, whose writes inside its PR worktree (outside the main checkout) pass: `writeTargets` per tool, `insideRoot` with realpath and scheme rules, block messages, and the git snapshot diff with a follow-up message.
  - The snapshot runs asynchronously: `git status -z` (async, 30 s deadline, no `-uall`) at session start, then again after each turn. Entries are compared by status, size and mtime, with no file reads or hashes.
  - So the warning comes a little after the turn ends. Saving a file without changing it can trigger it. A new file inside an untracked dir is seen only if it changes that dir's mtime. A write made before the starting snapshot finishes can land in it and not be reported.
- **It now also applies to the master role** (P10). eclips relied on the master's prompt alone ("never edits code"); now a repo write by the master is blocked with `master: no changes in the main checkout; code changes go to a rexompTab (/rx-spawn)`.
- The rexompTab role has no repo guard: an in-place rexompTab (§7.9) writes the main checkout. The master, ask and trigger guards are unchanged.
- A memory guard for all roles reuses `writeTargets`. Targets inside the memory dir are blocked with the message `memory is written with rexomp memory put (keeps concurrent masters consistent)`.
- A dashboard guard works the same way: only the dashboard agent role may write `$XDG_CONFIG_HOME/rexomp/dashboard/` and `…/sources/`, and it may write nothing else (§18.6).

### 14.5 Claude Code adapter

The `claude` agent, chosen as in §14.9 (automatically when omp is not installed), runs Claude Code instead of omp. It needs 2.1.348 or later; no code checks the version. The kind is recorded on each master and rexompTab (§12.5): resume, respawn and the dashboard's transcript readers use the recorded agent, not the current config.

- **Launch**: `claude --plugin-dir <pkg> --append-system-prompt-file <prompt> [--model m] [--effort e] [--agents <json>] [--permission-mode bypassPermissions] [--resume <uuid>] [<first message>]` (`--agents`: §14.10). The ask, setup, dashboard and trigger roles get `bypassPermissions`. The model and effort come from `agents.claude.models.<role>` and `agents.claude.effort.<role>` (or `--model` and `--effort`, or the record, §14.9); unset, no flag. `[models]` stays omp's.
- **Package**: `$XDG_DATA_HOME/rexomp/claude/<version>-<hash8>/`, written like omp's (§14.1) from `claude-mod/` plus the shared `commands/*.md` bodies and `skills/`.
- **Session**: the mod reports the transcript path as `session_file`; `--resume` takes its file stem.
- **Change of conversation**: `/clear`, `/resume` and `/branch` send no `session.start`, and during `classic.SessionStart` `session.info` can still name the old transcript. The mod compares `session.info` with the transcript it recorded after each `classic.SessionStart` and command, at each turn's start and in the sweep. When it differs, it records the new one and runs `_inbox recover` on it: the held pings are held again, the refused ones are submitted again. A prompt Claude Code has queued moves to the new conversation by itself.
- **Background**: `/background` moves the session to Claude Code's daemon with the block's environment (`CLAUDE_CODE_SESSION_KIND=bg`). There the mod only keeps the write guards and the native subagents' refusal: it neither records itself as the block's session nor takes its pings. `/fork` is refused by Claude Code, because of the appended system prompt.
- **Unread pings**: as with omp, a ping claimed over 2 minutes ago while the agent is idle is logged once in `logs/inbox.log`.
- **Prompts**: the same templates as omp; `{{agent_session}}`, `{{ask_with}}`, `{{ask_forms}}`, `{{wrap_doc}}`, `{{peer_messaging}}` and `{{models_help}}` are filled by the adapter, so omp's rendered prompts are unchanged. Claude's prompts name the `AskUserQuestion` tool and the plugin's `skills/rx-cli/wrap.md`, and point model settings to `agents.claude.*`.
- **Mod**: a thin module that leans on the CLI: inbox through `rexomp _inbox claim|done|hold|release|recover|requested`, write guards through `rexomp _guard` (§14.4 rules, path-based; any failure of `_guard` refuses the call), the core link through `rexomp _link` with `rexomp _ext` as fallback. Commands `/rx-spawn`, `/rx-wrap`, … are registered by the mod and send the omp commands' bodies. Status comes from Claude's OSC 7501 through Rex, plus `agent.report` (working, idle, activity, todo rebuilt from `TaskCreate`/`TaskUpdate`, transcript).
- **Subagent panes**: on a `turn.start` with an `agentId`, the mod runs `rexomp pane open --kind agent --label "Subagent: <name>" --key <agentId> -- <bin> view <transcript> --done-key <agentId>`, then `rexomp pane done <agentId>` on that agent's `turn.complete` (or on `session.end`). The transcript is `<main transcript path without .jsonl>/subagents/agent-<agentId>.jsonl`; `rexomp view` waits for it to exist (§15.4).
- **Service panes**: every Bash call with `run_in_background: true` is rewritten to `'<bin>' term --label '<label>' -- '<cmd>'` (§15.3). The label is the call's `description`, else the command's first words. omp's trigger is the bash `name` instead (§14.3), so with Claude Code background builds and tests open a pane too, not only servers.
  - **Permissions**: Claude Code's own verdict on the original command decides, so the user's allow, ask and deny rules keep working as written. A deny on either form, original or rewritten, wins, and an ask rule (or a settings hook that asks) on either form still asks. If the original cannot be checked, the verdict on the rewritten form stands. A command the model itself wrote as `rexomp term …` is not unwrapped: the rules see it as is.
- **Pings after an interrupt**: when the user interrupts a turn, Claude Code keeps a submitted ping and delivers it after the user's next message, not at once (seen on 2.1.358).
- **Diff warning**: the ask, trigger, setup and dashboard roles get the same end-of-turn warning as with omp when the main checkout changed (§14.4).
- **Plugin commands**: the mod registers the enabled plugins' `/rx-<plugin>-<name>` commands, as the omp extension does (§16.1), in the background after `session.start`.
- **Transcript**: the model of assistant lines (not `<synthetic>`), and usage tokens (input, output and cache) counted once per `message.id`, since Claude writes one line per content block of a response. A tab's total leaves its subagents out, as with Codex and agy; only omp's counts them. The Work pane's screenshots are the `.png`, `.jpg` and `.jpeg` paths in the agent's last reply that mentions some.
- **Usage meters** do not depend on the tab's agent: the panel asks Claude Code itself when the config uses it, and omp (§18.4).
- **Not supported with Claude Code**: cost in dollars. Only tokens are counted; the cost stays 0.

### 14.6 Command adapter (removed)

The `command` adapter (`agent.kind = "command"`, any terminal agent behind a pty proxy) was removed in 1.60.0; a config or a recorded tab that still names it is refused with a message (§14.9).

### 14.7 Codex adapter

`agent.kind = "codex"` runs OpenAI's Codex CLI, 0.180.0 or later: `codex` on `PATH`, else the one bundled in the ChatGPT app (`/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex`). It is never picked automatically (§14.9). The kind is recorded like Claude's (§14.5).

- **Launch**: every role runs `rexomp _codex --role <role> --prompt <file> --package <dir> [--model m] [--effort e] [--resume <uuid>] [--message <text>] [--config <key=value>]…` (`--config`: the subagent types, §14.10). `Codex::argv` only builds that line; the runner (`src/cli/codex/`) does the rest. The model and effort come from `agents.codex.models.<role>` and `agents.codex.effort.<role>` (or `--model` and `--effort`, or the record, §14.9); unset, no flag.
- **Version**: read from the app-server's answer and compared on major.minor.patch, so the 0.180.0 pre-releases the ChatGPT app ships are accepted. An older one is refused with the version found.
- **Package**: none of its own; it reuses Claude's package dir (§14.5) for the command files and skills.
- **Session**: Codex has no flag to choose a session id, and an idle TUI writes no transcript, so the runner creates the session first. One short `codex app-server` call runs `hooks/list` (below), `thread/start` and `thread/name/set`: naming the thread is what writes its rollout (`<codex home>/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl`), without which `codex resume` finds nothing. With `--resume`, the same call runs `hooks/list` and reads the thread (`thread/read`) instead of creating one. A session with Codex's older history format still opens, with a warning that its model, tokens and todo cannot be shown. The rollout path is reported as `session_file` (`master.register`, or `agent.report {transcript}` for a rexompTab, with the CLI fallback of §14.3 when the core is down).
- **Change of conversation** (§6.4): Codex runs no hook at the switch, only at the next turn.

  | Action | Session | Rollout |
  |---|---|---|
  | `/new`, `/clear` | new id | written at its first turn |
  | `/resume` | the id resumed | its own |
  | Esc Esc (go back) | same id | a new file, `rollout-<time>-<uuid>_<revision>.jsonl`; the session id is the first uuid |
  | `/compact`, `/review` | same id | same; a review's events carry the session's id with the review's own rollout |

  - **Hook**: `SessionStart` (except after a compaction) and `UserPromptSubmit` write the session file when the first line of the rollout describes a main conversation with the event's id. The rollouts of subagents and reviews (`thread_source: "subagent"`) and of side chats (`attached_thread`) do not count.
  - **Hidden turns**: for about a minute after the user leaves a thread, Codex still runs what is queued on it, out of sight, and its hooks look like the main conversation's. So a turn that starts with rexomp's own message never changes the session file.
  - **Pause**: `thread-writer-locks/<uuid>.lock` in Codex's home appears as soon as Codex opens a thread, before its first turn. The runner watches that folder and asks `lsof` whether its own Codex holds the new lock, so another Codex in the same folder is never taken for it. If so, and the thread is not a subagent's or a side chat's, the runner takes queued pings back into `new/`, sends nothing and logs one line. Delivery resumes with the user's first message, in the new conversation or in the one they came back to (dated by `codex-hooks/<uuid>/turn`). The runner does not deliver earlier: a thread without a rollout refuses `codex queue`.
  - **A session opened inside the TUI** gets the role prompt, the sandbox and the hooks from the command line. The hook gives it the memory index, and the whole role prompt to a session rexomp did not create. The runner names it like the first one unless it has a name; the running TUI's footer does not show that name.
  - **Limits**: Codex 0.180.0 refuses `/fork` and `/side` ("Cannot verify custom launch rules on a saved fork") when its permission profile comes from the command line, as for a master (see Sandbox). With `-s workspace-write`, as in a rexompTab, `/fork` works: a new id, whose rollout is written at once. A ping Codex takes between `/new` and the withdrawal runs in the old thread. Without `lsof`, or when `codex` is a wrapper that starts Codex as another process, there is no pause: only the hook tells, at the first turn.
- **Child**: `codex resume --no-daemon <flags> <uuid> [<message>]`, on the pane's own tty: rexomp types nothing into it. Its exit code is forwarded. Ctrl-C is left to it; a closed pane (SIGHUP, SIGTERM) is passed on, then Codex is killed if it has not left after 5 s. The runner's problems go to `logs/codex.log`, since Codex owns the screen.
  - **`--no-daemon`**: plain `codex` shares one background server between terminals, and the commands of one tab then see the environment of another. `rexomp` calls would act as the wrong pane.
  - **Flags**: `-c developer_instructions=…` (the role prompt), `-c hooks=…`, `-c tools.update_plan.enabled=true`, `-c tui.disable_paste_burst=true` (else Codex takes a dashboard button's text and its Enter for a paste, and sends nothing), `-c projects={"<cwd>"={trust_level="trusted"}}` (no trust dialog), `-m`, `-c model_reasoning_effort=…`, the sandbox flags below, `-a never`. Values are TOML with raw UTF-8, not JSON: Codex reads JSON's surrogate escapes and a raw DEL wrongly, without an error. The role prompt is visible in `ps`.
  - Nothing is written in the user's Codex config. The app-server gets the `projects` flag too, since without it `thread/start` writes the trust into the user's `config.toml`. The rollouts and the queue Codex keeps in its home are its own.
- **Hooks**: one command for every event, `'<bin>' _codex-hook`, with the event's JSON on stdin. Codex runs a hook only when its hash is trusted, and otherwise opens a review dialog: the runner reads the hashes with `hooks/list` and passes them back in `-c hooks=…`, so a change of hash format needs no change in rexomp. A launch where Codex does not list all eight hooks fails, rather than run without guards. The hook inherits the pane's `REXOMP_*` and `REX_BLOCK`.

  | Event | Action |
  |---|---|
  | `SessionStart` | fires at the first turn, not when the TUI opens; a new session reads `source: "resume"` too. Writes the session file. Adds the lines of the role prompt that changed since the session got it (Codex keeps a resumed session's first `developer_instructions`), the master's memory index or a rexompTab's respawn note to the context, and shows the master's notices |
  | `UserPromptSubmit` | writes the session file; working; marks a delivered ping done; adds the body of `rx-<name>`, the held pings and a changed memory index (`additionalContextLimit = 0`, or Codex cuts them to a preview) |
  | `PreToolUse` | write guards (§14.4); activity (a Bash call shows the start of its command) |
  | `PostToolUse` | todo, from `update_plan`; `_pr-refresh` after `gh pr create` |
  | `SubagentStart`, `SubagentStop` | subagent pane opened, then done |
  | `Stop`, `Interrupt` | idle; diff warning on `Stop` |

- **Guards**: the §14.4 rules on `apply_patch`, and the refusal of `rex split` on Bash. What other shell commands write is limited by the sandbox alone. A patch's targets are read from its `*** Add File:`, `*** Update File:`, `*** Delete File:` and `*** Move to:` lines, and a patch with no readable target is refused. `PreToolUse` has `onFailure = "block"` and a 5 s timeout: a hook that crashes, times out or is missing blocks the call. Every other hook fails open.
- **Pings** (§6.4, §7.7): a master delivers the masters' inbox, a rexompTab its own, woken by `inbox.available` and the 15 s sweep, which alone remains while the core is down.
  1. The runner claims the ping and runs `codex queue --thread <uuid> --message <ping text>`. Codex starts a turn with it when idle, else after the running turn; it looks for queued messages every 10 s. A half-typed draft is kept.
  2. The ping stays claimed, as queued: the exit of `codex queue` only says Codex stored it.
  3. `UserPromptSubmit` carries the exact text; the hook then marks the ping done.
  - A ping `codex queue` refuses goes back to `new/` for the next sweep, unless `thread/queue/list` shows it was queued anyway.
  - Codex keeps its queue on disk. When a session opens again, and when Codex exits, the runner removes every rexomp message still queued on it, then recovers its claims as in §6.4 (found in the rollout: done; else back to `new/`). A ping is queued or waiting, never both.
  - After the user interrupts a turn, Codex keeps its queue closed until the next turn ends: pings wait claimed until then, and nothing outside the TUI can open it.
  - At open, `inbox.on_open = "hold"` starts no turn: the pings that were waiting are held, and the first turn's hook adds them to its context. The dashboard's `i` queues a short message that starts that turn.
- **Commands**: typed as `rx-<name> <args>`, the first word of the message, plugin ones included. Codex refuses unknown slash commands, and `$` opens its skill list, where Enter without a match closes the list and it opens again: `$rx-<name>` is accepted but cannot be sent without arguments. The hook adds the command's body to the turn as context; the user sees only what was typed. A bare name must be a known command, in lower case, at the very start, and the rest must fit for the commands that take no free text (`rx-wrap`: a result; `rx-respawn`, `rx-reinit`: slugs of known tabs), so a sentence that starts with a command's name is not taken for it. A dashboard button that sends `/rx-<name>` types the bare form in a pane recorded with Codex, and the text as is in any other. A closing note of the role prompt says how `/rx-<name>` is typed here.
- **Subagent panes**: `SubagentStart` gives the child's rollout in `transcript_path`, opened with `rexomp view` as for Claude (§14.5); `SubagentStop`, or Codex's exit, marks the pane done.
- **Service panes**: Codex has no background flag to rewrite, so the prompt asks the agent to run servers through `rexomp term` (§15.3).
- **Diff warning**: for the ask, trigger, setup and dashboard roles, from a baseline taken at the first turn; the same change is reported once. `Stop` answers `decision: "block"` with the warning, which continues the turn once; never when `stop_hook_active` is set, since Codex itself does not limit such a loop.
- **Transcript**: model and tokens from the rollout's `token_usage_record` lines. The Work pane's screenshots are the image paths in the last reply that mentions some, as with Claude.
- **Sandbox**: `agents.codex.sandbox`, default `workspace-write`. What the agent's commands may write then depends on the role; `/tmp`, `$TMPDIR`, the network and unix sockets (the core's, Rex's) are open to all.

  | Role | Flags | Writable |
  |---|---|---|
  | rexompTab in a worktree | `-s workspace-write` | the worktree, the state dir, and its git data: the worktree's own git dir, and `objects`, `refs`, `logs`, `packed-refs` and `packed-refs.lock` of the main `.git` |
  | in-place rexompTab (§7.9) | `-s workspace-write` | the checkout except its `.git`, and the state dir: it cannot commit |
  | trigger with a PR worktree | `-s workspace-write` | as a rexompTab in a worktree, plus rexomp's config dir |
  | master, ask, setup, dashboard, trigger without a worktree | a permission profile, `-c permissions={rexomp=…}` and `-c default_permissions="rexomp"` | the state dir and rexomp's config dir; the main checkout is read-only |

  - **Git**: Codex adds a read-only rule for the worktree's own git dir unless that exact path is listed, so listing the main `.git` alone would not allow a commit. Its `hooks` and `config` stay read-only: git runs the programs they name, later and outside the sandbox. `git push -u` therefore cannot save the upstream, and the prompt asks for `git push origin HEAD`. With `wrap.delivery = "trunk"` the main checkout is read-only, so the prompt asks for a rebase and `git push origin HEAD:main` instead of a merge there.
  - **Relay**: `spawn`, `wrap`, `respawn`, `reinit` and `sync-main` write what the sandbox refuses. Run by the agent, they go to the runner through a private socket (`relay/<pid>` in a `0700` folder beside the core's socket, `REXOMP_RELAY`), and the runner runs its own binary with these arguments, outside the sandbox and without a shell. Every other command runs in place, in the sandbox, and the runner refuses it if asked.
  - **Core**: a core started by a sandboxed command would be sandboxed too, so such a command never starts it; the runner checks every 15 s and does.
  - **`danger-full-access`**: `-s danger-full-access` for every role, no relay.
  - It prevents accidents and is not a security boundary: `rexomp term` and `rex` start commands outside it.
- **As a sub** (§14.10): one with its caller's rights has the flags of a rexompTab in a worktree. A limited one has a permission profile of its own, `danger-full-access` or not: its folder read-only, or writable with the git data above, nothing of the state dir, and no relay.
- **Limits**: `/rx-*` slash commands under that name, automatic service panes and cost in dollars are not supported. In the default sandbox, `rexomp config set` from a rexompTab, `rexomp project script test init` from the setup agent, and tools that write caches outside the writable paths are refused.

### 14.8 agy adapter

`agent.kind = "agy"` runs Google's Antigravity CLI, 1.6.4 or later: `agy` on `PATH`. It is never picked automatically (§14.9). The kind is recorded like Claude's (§14.5). It follows the Codex adapter (§14.7) and shares its code: `src/cli/mailbox.rs`, `src/cli/delivery.rs` (claims, withdrawal and recovery of pings), `src/cli/codex/rpc.rs` (the JSON-RPC child) and `src/cli/hook_kit/` (the hook's pane and reports, session files, subagent viewers, diff warning).

- **Launch**: every role runs `rexomp _agy --role <role> --prompt <file> --package <dir> [--model m] [--effort e] [--resume <uuid>] [--message <text>]`. `Agy::argv` only builds that line; the runner (`src/cli/agy/`) does the rest. The model and effort come from `agents.agy.models.<role>` and `agents.agy.effort.<role>` (or `--model` and `--effort`, or the record, §14.9); unset, no flag.
- **Session**: agy cannot be told the id of a new session, and an unknown id in `--conversation` silently opens another session. The runner therefore creates the session first, with a short `agy acp` call (`initialize`, `session/new`), which runs no turn. The version is read first with `agy --version`; an older one is refused, as is an agy that is not signed in. A resume is refused when the session has neither a transcript nor a conversation file. The transcript, `~/.gemini/antigravity-cli/brain/<uuid>/.system_generated/logs/transcript_full.jsonl`, is reported as `session_file`, as with Codex.
- **Change of conversation** (§6.4): `/new`, `/clear`, `/fork`, `/resume` and opening a conversation in the Agent View change it. `/rewind`, `/compact`, `/btw` and viewing a subagent do not.
  - **Hooks alone cannot tell**: a message sent to a conversation the user left starts a hidden turn there, and `/btw` runs under an id of its own; the hooks of both look like a main conversation's.
  - **Log**: agy writes `conversation_manager.go:…] Streaming conversation <id>` at each switch, before any turn. The runner gives it `--log-file agy-hooks/<session>/cli.log`, new at each launch, and writes the session file from the last such line at every wake, before it sends anything.
  - **Wake**: macOS reports no write to a file that stays open, so the runner watches two files of agy's `cache/` folder, `last_conversations.json` and `agent_view_working_set.json`, which agy writes after most switches. A `/resume` may write neither: the next turn or the 15 s sweep catches it. A pane without an inbox has no sweep.
  - **Hook**: it records only the conversation the log names. In a hidden turn it takes no held ping and reports no status, activity or todo; the write guards still apply.
  - **Before the first turn** of the new conversation, pings stay in `new/`, a fork's too: agy has no transcript of it yet. The respawn note and the notices the old one did not show yet move to it.
  - **If agy's log format changes**: only `SessionStart` is followed. `/new` and `/clear` work after one turn; `/fork` and `/resume` are not followed.
  - **Limits**: a `/new` between the check and the send can leave a ping in the old conversation. A resume after a switch to a conversation that never had a turn reopens the last one that had.
- **Child**: `agy --no-server --csrf_token=<random> --add-dir <pkg> --settings <json> --dangerously-skip-permissions --log-file <file> [--sandbox] [--model m] [--effort e] --conversation <uuid> [-i <message>]`, on the pane's own tty: rexomp types nothing into it. Exit code, Ctrl-C and a closed pane are handled as with Codex (§14.7). The runner's problems go to `logs/agy.log`. `PI_SESSION_ID` is set to the launched session's id; after a switch, `wrap.md` reads agy's own `ANTIGRAVITY_ROOT_CONVERSATION_ID` instead.
  - **`--no-server`**: agy otherwise attaches to a server shared between terminals. Its own process loads the package's hooks and gives them the pane's `REXOMP_*` and `REX_BLOCK`.
  - **`--settings`** holds for this session only and is never saved. It sets `trustedWorkspaces` (the cwd and the package, so no trust dialog) and `permissions`. A key given here replaces the user's whole key for the session, so the runner reads the `permissions` of `~/.gemini/antigravity-cli/settings.json` and adds its deny rules to them, `write_file(<path>)`: the package for every role, the main checkout for the sandboxed ones. The sandboxed ones also get `read_file(<path>)` allow rules for the folders of the user's git config, `~/.config/git` and `$XDG_CONFIG_HOME/git`, since agy's sandbox hides `~/.config` and git fails on a file there that `~/.gitconfig` includes; the `credentials` file in each is denied, and a deny wins. A git include that leads elsewhere under `~/.config` still fails. A settings file that is not valid JSON refuses the launch, rather than drop the user's rules. `statusLine` is not passed: it would replace the user's. Nothing is written in the user's agy or Gemini settings.
- **Package**: one per session, `agy-hooks/<session>/package/` in the state dir (§12.5), rewritten at each launch. agy ignores links that leave the folder, so it holds real files, made from Claude's package dir (§14.5):
  - `.agents/hooks.json`;
  - the role prompt, as always-on rule files. agy cuts a rule above 24,000 bytes, so a longer prompt is split on line boundaries, in order. agy reads rules again at each turn, so a resumed session follows the current prompt;
  - `.agents/skills/rx-*/SKILL.md`, one per command, plugin ones included, with `disable-model-invocation: true`: only the user can start them. For the agent itself, the role prompt points to the command files of Claude's package.
- **Hooks**: one command for every event, `'<bin>' _agy-hook`, with the event's JSON on stdin.

  | Event | Action |
  |---|---|
  | `SessionStart` | only when agy's log names no conversation: writes the session file. It does not fire again on resume |
  | `PreInvocation`, first of a turn | writes the session file; adds to the context, one system message each: a rexompTab's respawn note and the master's notices (first turn after a launch), the master's memory index when it changed, the held pings. For a subagent (`conversationId` differs from `rootConversationId`), opens its pane |
  | `PreToolUse` | write guards (§14.4), sandbox escape, service pane and subagent type rewrites, activity |
  | `PostToolUse` | todo, from `update_steps`; `_pr-refresh` after `gh pr create`; a subagent's name, from `invoke_subagent` |
  | `Stop` | idle; diff warning; for a subagent, ends its pane |

- **Guards**: the §14.4 rules on the one `Path` each `write_file` and `edit_file` call carries, the package and `~/.gemini` included, and the refusal of `rex split`. File-writing tools of other agy versions, whose arguments the hook does not know, are refused. agy's hooks fail open: a crash, a non-zero exit, a timeout or unreadable output lets the call through. So `PreToolUse` is declared as `'<bin>' _agy-hook || printf '%s' '<deny JSON>'`: a program that is missing, killed or failing blocks the call. The program also has its own deadline, 3 s against agy's timeout of 5 s, and exits with an error when it passes. The deny rules of `--settings` are a second layer for the file tools. `run_workflow` is refused for the sandboxed roles, since it runs Python that neither the sandbox nor the deny rules hold.
- **Pings** (§6.4, §7.7): woken as with Codex.
  1. The runner claims the ping and runs `agentapi send-message <conversation id> <text>` against the session's own local API. It finds the port in agy's `~/.gemini/antigravity-cli/daemon/cli_<port>.json`, matched on its child's pid, and uses the token it chose in `--csrf_token`. agy starts a turn with it when idle, else reads it at the running turn's next step, also after an interrupt. A half-typed draft is kept.
  2. The ping stays claimed: the send only says agy stored it.
  3. It is done when the transcript shows its `REXOMP-PING <id>` line. The hooks' payload does not carry it.
  - Until agy listens and the session has a transcript, pings stay in `new/`. One agy refuses goes back there for the next sweep, unless agy stored it anyway.
  - A turn the user interrupts can leave a stored message behind. At the next sweep, when one is more than 10 s old and Rex reports agy idle, the runner withdraws it and sends it again, which starts a turn.
  - agy keeps undelivered messages on disk and delivers them after a reopen. The runner withdraws them when agy exits and before opening the session again, removing only the message files it created, then recovers its claims as in §6.4. A ping is stored in agy or waiting, never both.
  - agy presents a ping as a system message the user did not send, so a rule of the role prompt says that those starting with `REXOMP-PING` are real rexomp messages to act on.
  - A resumed agy loads its models after its API is up, and a message sent before that breaks every later one: the runner sends nothing until a turn has run or 10 s have passed.
  - agy starts no turn for a message sent to a session that has had none yet. On a new master, a live ping stays in `new/`, where another live master may take it, and is delivered right after the user's first turn starts. The dashboard's `i` waits the same way.
  - `inbox.on_open = "hold"` starts no turn, as with Codex.
- **Commands**: `/rx-<name> <args>`, native, under their real names.
- **Status**: working comes from agy's OSC 7501 through Rex (§14.3), and idle from both it and `Stop`. No hook fires when the user interrupts a turn, so a hook that reported working would leave the tab working.
- **Subagent panes**: opened with `rexomp view` on the child's transcript when its turn starts, done at its `Stop` or at agy's exit. A child woken again opens its pane again. agy runs hooks only in subagents of type `self`: elsewhere there would be no guard, no forced sandbox and no pane. So the hook rewrites `invoke_subagent`: `research` becomes `self` with a read-only instruction before its prompt, for every role, and for the sandboxed roles any other type becomes `self` too. `define_subagent` is refused to them.
- **Service panes**: a `run_command` with `IsDaemon: true` is rewritten to `'<bin>' term --label '<label>' -- '<command>'` (§15.3). The label is the call's `toolSummary`, else the command's first words. The guard judges the original command first, and a command that already runs `rexomp term`, or is a plain `rexomp` or `rex` one, is left as is.
- **Diff warning**: as with Codex; `Stop` answers with a continuation once, never when `continuationActive` is set.
- **Transcript**: model, tokens and todo from the session's transcript. The Work pane's screenshots are the image paths in the last reply that mentions some, each once, as with Claude.
- **Sandbox**: by role, with no setting.

  | Role | Flags | Effect |
  |---|---|---|
  | rexompTab, trigger with a PR worktree | none | as with Claude Code. agy's sandbox refuses commits in a worktree |
  | master, ask, setup, dashboard, trigger without a worktree | `--sandbox` and a deny rule on the main checkout | the checkout is read-only for file tools and commands; other folders stay writable; unix sockets are refused |

  A sub (§14.10) never runs in agy's sandbox: rexomp's holds it when it is limited.

  - **Escape**: `rexomp` and `rex` need sockets. For the sandboxed roles, the hook sets `BypassSandbox: true` on one plain command whose program is `rexomp` or `rex`, with no `;`, `&`, `|`, newline, backtick, `$(`, `<(`, redirection or environment assignment before it; quoted, these characters are plain text. Two more forms are accepted: `$NAME`, and one heredoc with a quoted delimiter (`<<'EOF'`, `<< 'EOF'` or `<<"EOF"`; not `<<-` nor an unquoted one) that ends the text, which feeds the command its stdin. A path is accepted only for the running binary, since a file named `rexomp` elsewhere may be the agent's own. A daemon rewritten to `rexomp term` leaves the sandbox too: `term` needs the core's socket. The hook sets `BypassSandbox` to false on every other command that asks for it.
  - It prevents accidents and is not a security boundary: `rexomp term`, daemons and `rex` run outside it. The prompt tells the agent to use them only to run things, never to change the main checkout.
- **Limits**: cost in dollars is not supported. A new session has to have its first turn before a ping can start one. The todo depends on the model: some rarely call `update_steps`. A rexompTab's subagents of a type the user or the agent defined run without rexomp's guards and open no pane; `/swarm` workers are untested. The agent sees the package as a second workspace folder. The token, new at each launch, is visible in `ps`; rexomp neither stores nor logs it, and agy keeps it in its own `0600` `daemon/cli_<port>.json`.

### 14.9 Choosing the agent

One function, `AgentChoice::resolve(config, role, flag)` (`crates/rexomp-client/src/agent.rs`), decides which agent a role starts and where the choice came from. Every new launch goes through it: master, spawn, ask, setup, dashboard, and the core's trigger agents and trigger spawns. The first of these that is set wins:

1. `--agent` (`rexomp` and `rexomp master` for one fresh master, `rexomp spawn`, children too, and `rexomp ask`);
2. `agent.<role>`, by settings role: `master`, `rexomp_tab`, `child_tab`, `ask`, `setup`, `dashboard` or `trigger`; for `child_tab`, `agent.child_tab`, then `agent.rexomp_tab`;
3. `agent.kind`;
4. automatic: omp, else Claude Code, the first installed; omp when neither is.

- **Settings roles**: a child rexompTab (one with a `parent`) takes its settings from `child_tab`, every other role from its own name. `child_tab` exists only in the config: `REXOMP_ROLE`, the records, the hooks and the commands say `rexomp_tab` for a child. Each setting falls back alone, `child_tab`, then `rexomp_tab`, then `agent.kind` for the agent, `subagents.use` for the policy (§14.10), the harness's default for the model and effort. A child does not inherit its parent's agent.
- **Layers**: each key is merged on its own (§12.3), so a role's key wins over `agent.kind`, and `child_tab` over `rexomp_tab`, even when the other comes from a later layer.
- **Never a silent fallback**: a named agent that is not installed is refused with exit 1: ``the agent codex is not installed (chosen by `--agent`): install it or choose another one``, the source being `--agent`, the role's key or `agent.kind`. An automatic choice is never refused. `REXOMP_TEST_AGENT_CMD` skips the installed check. An unknown `--agent` value is a usage error (exit 2).
- **Before any side effect**: spawn and ask refuse before any hook, git change, Rex call or file; setup and dashboard open no pane or tab; a master refuses before it registers, and outside Rex before its session is created. The automatic template-upgrade tab only prints a warning, and the master starts.
- **Triggers**: the core reads the config again for each event. A refusal opens nothing, is the trigger's last error, and the event is tried again at the next poll.
- **Unknown names**: an `agent.*` key with an unknown value, the removed `command` included (§14.6), is not ignored like other invalid values: starting the agent it names is refused, with the file and position of the key and the `rexomp config set` line that fixes it.
- **Recorded agent**: once started, a master or rexompTab keeps the agent recorded on it (§12.5) for respawn, resume, `rexomp restart` and the dashboard's readers. A changed `agent.master` applies to the next fresh master only.
- **Models and effort**: `--model`, `--effort` and the role's model and effort belong to the chosen agent (`models.*`, `agents.<agent>.*`). Each is the flag, else the settings role's with its fallback, else the harness's default. An `--effort` the agent does not have (`AgentKind::efforts`) is refused before any side effect, naming the flag or key that chose the agent. `StartSettings` in the same file holds the result, from `choose` for a new agent and `recorded` for a reopened one.
- **Recorded model and effort**: a master or rexompTab records what the flags named in `model` and `effort`, and what the config gave for the rest in `defaults` (§12.5). An omp `@role` is recorded by name, or left out when omp does not have it: the model behind it is omp's to change. A recorded `--effort` still wins over the level of a later `--model x:high`. A master restarted before it had a session gets its `defaults` back through a hidden `rexomp master --defaults <json>`. The dashboard shows `model`, else the one in the transcript, as before. Resume, respawn, restart and the dashboard's reopening use the record, whatever the config says since; `--model` and `--effort` on resume and respawn replace the recorded value for good, each alone. A record made before 1.63.0 has no `defaults`: its explicit `--model` is kept and the rest is read from the config at each start. A model changed inside the agent is not recorded.
- **Not recorded**: the subagent policy and definitions (§14.10), read at each start.
- **Subs** (§14.10) are not chosen here: `subagents.<name>` names their agent and model, and an agent that is not installed is refused the same way.
- **Prompts**: the master's `{{agent_session}}` names the session of the rexompTabs' agent (`agent.rexomp_tab`), not its own.

### 14.10 Subagents of any harness (subs)

An agent of any kind can hand work to a **sub**: another real, interactive agent, of any harness and model, in a detached Rex block, whose answer comes back as a ping. The subagents a harness runs itself are called **native** here. A definition that names the caller's own harness becomes one of its native types instead of a sub (below). The settings are in [Configuration](configuration.md#subagents).

**Opt-in**: a sub exists only once the user enables a definition `[subagents.<name>]`. Without one, or with the policy `off` for every role, agents get the same prompts, hooks, tools, inboxes and panes as if this section did not exist. An agent is told of its subs when it starts, so a change of the definitions reaches its prompt at its next start.

**Per role**: `subagents.use_by_role.<role>` replaces `subagents.use` for one settings role, with the fallback of §14.9, and a definition's `roles` lists the settings roles that see it, exactly, without fallback: `rexomp_tab` leaves the children out. A role that sees no definition, or whose policy is `off`, starts as if no sub existed. Both are read at each start and never recorded, so a respawn applies a change.

**Definitions of the caller's own harness** (`crates/rexomp-agent/src/native.rs`): at each start, `Launch::natives` gives the harness one type per definition its role sees, with the same name, description, model and effort, and a prompt made of `prompts/native_sub.md`, the rights below and the definition's `prompt`. The user's overrides of the `sub` prompt apply to it too. Nothing is written in the harness's config or in the repo, and a resume, respawn or restart makes them again from the config.

| Harness | How | Model and effort | No file tool when read-only |
|---|---|---|---|
| omp | a second `-e <dir>` with `agents/<name>.md`, and `--config <dir>/settings.yml` | in the file; the settings pin the model over the user's `task.agentModelOverrides`, turn prewalk off for these names, and set `task.capEffortAtParent = false` when one names an effort (its own, the model's `:level` or a `@role`, which may have one), else omp lowers it to the caller's | the file's `tools`: `read`, `grep`, `glob`, `find`, `bash`, `web_search` |
| Claude Code | `--agents <json>` | `model`, `effort` | `disallowedTools`: `Write`, `Edit`, `NotebookEdit` |
| Codex | `-c agents.<name>={description, config_file}` with `<dir>/<name>.toml`; `_codex` takes it as `--config` | `model`, `model_reasoning_effort` | the hook refuses `apply_patch` to that `agent_type` |
| agy | none: a type's `model` is only a tier (`flash`, `pro`; a model id makes the type unusable) and it has no effort, seen on 1.6.6 | — | — |

- **Files**: `native/<harness>-<hash>/` in the state dir, named by their content and never changed: omp reads them again at each call, so another launch with other definitions must not touch them. A folder no launch used for 30 days goes when another one is written.
- **What stays a sub** (`Agent::takes`), since the harness would drop its model, effort or instructions without a word: an effort the harness does not have; an omp `@role` omp does not know; a name the harness keeps for itself (`main` and `sub` in omp, `fork` in Claude Code, the settings of `[agents]` in Codex); in omp, a name that an agent file of the user or the project already has, since that file wins; in Claude Code, a model while `CLAUDE_CODE_SUBAGENT_MODEL_FORCE` is set.
- **At the call**, the hooks drop the model and the effort the caller passes for one of these types (omp, Claude Code; Codex's file wins by itself). omp runs a subagent whose model it does not find on the caller's: the extension refuses that spawn in `before_subagent_spawn`, naming the model.
- **Unset model or effort**: what the harness gives its own subagents, usually the caller's, where a sub gets the harness's default.
- **Read-only is weaker than for a sub**: no file tool, and a prompt that forbids changes, but its shell runs in the caller's process, so no sandbox of its own holds it. What limits the caller limits it: the write guards (§14.4) and, on Codex, the caller's sandbox. A caller that is no rexompTab only gets read-only ones.
- **No nesting**: `spawns: []` (omp), `disallowedTools` (Claude Code), the hook (Codex). Only the prompt keeps its shell from `rexomp sub`.
- `rexomp sub <name>` still starts any definition as a sub, for scripts and the user.

**What a caller is told**: its prompt gets the list of the subs it sees (`prompts/subagents.md`), how to start one, to end its turn and wait for the ping, and the rule of its policy.

- `prefer` and `only`: "When a piece of the work fits one of these descriptions, you MUST hand it to that subagent, however small it is."
- `ask`: only when the user asks for one.
- `native`: delegate with the harness's own subagents; a sub only when the user, or a skill or instruction the agent is running, names it.
- A definition with `explicit = true` is listed apart in `prefer` and `only`, under the by-name rule of `native`: the "MUST" sentence never covers it, and is left out when every sub seen is explicit. Then `only` refuses no native subagent, since nothing would replace it. The refusal names only the subs usable on initiative. `ask` and `native` are by name already, so `explicit` changes nothing there.
- `only` also turns off the native subagents: the hooks refuse `task` (omp), `Agent` and `Task` (Claude Code), `collaborationspawn_agent` and `spawn_agent` (Codex), `invoke_subagent` and `define_subagent` (agy) with a message naming the subs (`REXOMP_NATIVE_REFUSAL`), and `only.yml` sets omp's `task.maxRecursionDepth: 0`, which also covers `agent()` in its eval.
- **Native types** are called with the harness's own tool, which the text names (`task`, `Agent`, `spawn_agent`), and nothing is said of pings for them. With only native types, the section never names `rexomp sub` (`prompts/subagents_native.md`); with both, it marks the native ones (`prompts/subagents_mixed.md`); with none, it is the text above, byte for byte. The rules are the same. A type that a skill or the user names is called natively, even where they give the command `rexomp sub <name>`.
- With `only`, these types stay allowed and every other native one is refused: `REXOMP_NATIVE_SUBAGENTS` tells the hooks their names, rights and models, `only.yml` is left out, and omp's `before_subagent_spawn` covers `agent()` in its eval. With `native`, the agent also starts them on its own initiative, except the `explicit` ones.
- To a caller that is no rexompTab, every sub is listed as read-only.

**Commands** (`src/cli/sub.rs`): they work with the core down, since they queue intents and run the Rex effects themselves (§5.1), but only the core follows a sub and pings.

| Command | Semantics |
|---|---|
| `rexomp sub <name> [--title "<title>"] "<task>"`, or the task on stdin | Start a sub in the caller's folder and Rex session, print its name, title and id, and return at once. `--title` is read only between the name and the task; it becomes one line, cut at 60 columns. Without it, the title is the first line of the task that has words, without its Markdown marks, cut at a word near 40 columns. Exit 1, nothing started: outside Rex, from a sub, for an unknown or disabled name (the ones the caller sees are listed), a definition whose `roles` leave the caller out, a caller whose policy is `off`, an agent that is not installed, rights the system cannot enforce, or with 5 already running |
| `rexomp sub send <id> "<text>"`, or stdin | A follow-up. A running sub gets it in its inbox; a finished one goes back to work; a closed one is reopened from its session, for the agent that asks |
| `rexomp sub show <id>`, `hide <id>`, `open <id>` | Put its block beside its caller, detach it again (it goes on working), or move it to its own tab |
| `rexomp sub stop <id>` | Stop it and close its block; `send` reopens it |
| `rexomp sub ls [--json]` | The project's subs, with their titles |
| `rexomp sub wait <id>` | For scripts: return at its end with its answer, exit 1 without one. No prompt names it |

**Who may start one**: `rexomp sub <name>` checks `roles` and the policy itself, before anything is created. The caller's settings role comes from the records: a tab with a parent is `child_tab`, a recorded master is `master`; otherwise it is the role in its environment. The message names the role, the definition's `roles` and the key to change. `native` and `explicit` never refuse, since the command cannot know who named the sub. A call from a plain shell pane, which has no role, is the user's: it may start every enabled definition, unless `subagents.use` is `off`. `send`, `show` and `stop` keep working on a sub that exists after the config changes. Like the rights below, this prevents mistakes and is not a security boundary.

**Launch**: the start queues `SubStarted`, checks that it was accepted, opens a block with `session.new_block` (in the session, in no tab), then queues `SubBlockSet`. The harness, model and effort are recorded, and the definition's `prompt` is copied to `subs/<id>/instructions.md`, so a later config change does not reach this sub, even reopened. A start that fails removes its record, folder and inbox. The block runs the hidden `rexomp _sub <id>`, which reads the sub's record, computes its rights and becomes the agent, through the same adapters as every role (§14.1, §14.5, §14.7, §14.8), with the role `sub` and the task as first message. Its problems go to `logs/sub.log`, since its block closes with it. `Rex` has four port methods for this: `block_new_detached`, `block_move`, `block_to_tab` and `block_detach`.

**The sub itself**: its prompt (`prompts/sub.md`) says that its last message is its answer, that it shares the folder with its caller and must not revert others' work, that it does not commit unless its task says so, starts no subagent and asks the user nothing, then adds the definition's `prompt`. Its native subagent tools are refused by the hooks on every harness; on omp `sub.yml` turns them off, with the named bash, and on Claude Code `--disallowedTools=Agent,Task` does. Its background commands open no service pane. A read-only sub on omp or Claude Code asks for no approval; one that may write asks what its caller's harness would ask.

**State**: `subs.json` and five ops: `SubStarted`, `SubBlockSet`, `SubTranscript`, `SubStatusSet` and `SubRemoved` (§12.5). The reducer refuses a sixth running sub of one caller block, and a caller that is itself a sub, so two starts at the same time cannot pass the limit.

**Life**, in the core (`crates/rexomp-core/src/subs.rs`), from Rex's events:

- **End**: the agent's own record (§14.3) says `done`, none of its background jobs is `working`, no message for it is waiting, and this holds for 1 s. `idle` is not an end: the agent just started, or was interrupted.
- **Answer**: the last assistant message of its transcript, written to `subs/<id>/answer.md`. No step depends on the model reporting. The ping carries its first 600 characters: `REXOMP-PING <id> sub from your subagent <name> "<title>" (<sub id>): <start of the answer> (<path>). N still running.`
- **Blocked**: when the agent waits for the user, one ping with what it says. Nobody answers for the user, who can do it in its pane.
- **Error**: an agent whose own record says `error` for 15 s has failed: one ping with the error, saying that `rexomp sub send` retries it. The protocol defines it as "failed and stopped". omp and Codex report it once nothing resumes the turn (their sources), and Claude Code shows an error after its retries (its docs). agy stays there after a refused request, but what it says between two retries, 12 s apart and more, is not known: hence the 15 s. One that works again meanwhile did not fail. Codex gives no text, and Claude Code's is its last message, so the ping then carries the last message of the turn.
- **Failed, stopped**: a block that closes before the answer, or a stop, is one ping too. A sub that still has no block 60 s after its start has failed: its start died.
- **After its end**, done or failed, a sub's block closes after 15 s (`Layout::CLOSE_MS`) like any finished pane, also when it shows beside its caller: each one left open holds about 300 MB. Its record stays, nobody is pinged, and `rexomp sub send` reopens it from its session. The time counts from `ended_at`, so it holds across a restart of the core. A stopped one closes at once.
  - It stays open in its own tab, where the user moved it on purpose, while its agent or one of its jobs works or waits for the user (who typed in its pane), and while a message for it is waiting. The 15 s count again from the last use.
  - `panes.json` has a sub that shows beside its caller, not one in its own tab. So Rex is asked once when the time is over, for its window and its records, off the core's loop; without an answer, again 15 s later. Once in its own tab, only the list of blocks that each sweep reads anyway says that it left.
  - A caller keeps at most 5 blocks open, finished subs included: beyond that, the oldest finished ones close at once.
  - The core gives the block up in the state first, and closes it in Rex only once that is applied. A message that comes first wins: the reducer then ignores the close. One that comes after finds the sub closed and reopens it.
- **Its caller closes**: its subs are stopped and their blocks closed, whether the core sees the block close or finds it gone at a sweep, the first one after its start included. Only a rexompTab is told, in its own inbox, since it can be respawned.
- A ping's id is made from what caused it, so a step repeated after a crash posts nothing twice. The core does not exit while a sub runs.

**Inboxes** (§6.4): a rexompTab gets its answers in its own inbox. Any other caller gets them in `inbox/agents/<block>/`, a master too: the masters' inbox is shared, and another master could take the answer. Such a caller delivers that inbox only if, when it started, it was told of a definition started with `rexomp sub` or already had a sub (`REXOMP_SUBAGENTS`); otherwise, and from a plain shell in a Rex pane, `rexomp sub` prints where the answer will be instead of promising a ping. A sub delivers `inbox/subs/<id>/` only, at once even at open.

**Panel** (`ui.subagent_view`): `panel` lists the caller's subs and its harness's native subagents in one pane; `panes` opens a view pane per native subagent, as without subs (§13.2); `auto`, the default, is the panel once a sub is enabled, else the panes.

- **Opening and closing**: the first sub or native subagent opens it beside its agent, one per agent, without focus. It closes 15 s after nothing runs and no native view shows; one that starts meanwhile keeps it open. A finished sub that shows below it closes on the same time, and holds it no longer than that, unless the user works in it. A panel that cannot open is only a warning.
- **Content**: the view `subagents` (`crates/rexomp-tui/src/subagents.toml`), a `table` over `builtin:agent.subagents` (§18.4). Subs that ask come first, then what runs, then what ended but is still open: a sub until its block closes, a native subagent while its view shows. The closed ones follow, the last ended first, after a dim rule that counts them (`3 closed ───`), which shows only when there are some and cannot be selected. The selection stays on its subagent when that one moves. The title counts those running and those asking. States: `starting`, `working`, `asking` for a blocked sub, `done`, `failed`, `stopped`.
  - **Cards** (the view's `card`): two lines beside the icon of its harness, the caller's for a native subagent. The first has the title and the state; the second the definition's name, then the model, effort, tokens, cost and time that are known. A native subagent has as title what its caller called it (omp's task name, Claude Code's description, Codex's task name) and its type on the second line. A sub older than titles has its name as title, and no name on the second line. A mark after the name says that the sub shows. An empty line is above, between and below the cards, and on both sides of the rule. A long title is cut before its state; a narrow panel drops effort, cost, then tokens. On a card the model goes next and the definition's name last (the card's `keep`); without that name, a model that is still too long is cut. In a row the definition's name goes first and the model last, before the title gets under 16 columns.
  - **Rows**: when the panel is too low for all the cards, the empty lines go first: the one below, the one above, then those between; the rule stays. When they still do not fit, or under 28 columns, each subagent is a one-line row with the same values in columns, `-` when unknown. Only rows scroll, the rule with them.
- **Icons** (`src/cli/dashboard/tiles.rs`): drawn on macOS from the glyphs of the Rex.app the panel runs in (`REX_APP`), with `osascript` and `harness-tiles.js`. The glyphs belong to Rex and the brands, so rexomp never ships them. They are drawn once per version of Rex and of the drawing, into `$XDG_STATE_HOME/rexomp/icons/<version>-<build>-<drawing>/<harness>.png`, which all projects share; older ones go then. This starts when a panel opens, in the background: the panel shows at once and the icons when they are ready. A panel that fails to get them does not try again. They are sent as image buttons are (§17.4); without images (`ui.button_images = false`, another terminal, tmux, Linux, no glyph) a colored symbol takes their place.
- **Keys**, on the selected row, the first one at open:

  | Key | Sub | Native subagent |
  |---|---|---|
  | Enter | shows it, unless it is closed | opens `rexomp view` on its transcript |
  | `h` | hides it; it goes on | closes the view |
  | `t` | moves it to its own tab, unless it is closed | — |
  | `x` | stops it, after a confirmation | — |

  Enter does not move the keyboard to what it shows. A closed sub has no button; the footer keeps its line.
- **Native subagents** have no record in the state. The hooks report them as without a panel, with `rexomp pane open` and `pane done`; with one, `pane open` writes `views/<key>.json` instead of opening a view pane, and the panel watches that folder. The files of ended ones go when the panel closes. In `panes` mode nothing is written there but the done marks.
- **Place**: the panel is a pane of kind `panel` in the agent column (§13.2). A shown sub is a pane of kind `sub`: its own block, moved, not a copy. One subagent shows at a time, below the panel, in the place of the one before, which is hidden; the panel does not move, and a width the user changed stays. Where subagents go in a strip (`ui.subagent_layout`, by default in tabs under 240 columns), the panel is that strip, about 12 rows high instead of 6, and the sub shows between it and the agent. Without a panel, a sub shares the agent's own column.
- **Limits**: tokens and cost change only when the core reports a change, so they lag while a sub works. The model and effort of a native subagent come from its transcript, so they show once it has started, and agy's effort never. A rexomp released before the panel cannot read `panes.json` while it has a `panel` or `sub` row: one still running during an update fails to read the panes until these close.

**Rights** (`src/cli/sandbox.rs`): never above the caller's. They come from the state the caller is recorded in, never from its environment, which an agent can change; a caller that is no active rexompTab is read-only.

| Caller | `write = true` | `write = false` |
|---|---|---|
| rexompTab in a worktree | as the caller, without a limit of its own; when the caller is a sandboxed Codex, the worktree and its git data only | read-only |
| in-place rexompTab (§7.9) | the checkout except its `.git`: it cannot commit | read-only |
| any other agent | read-only | read-only |

Every case but "as the caller" is a **limited** sub:

- **macOS**, omp, Claude Code and agy: the agent runs in `/usr/bin/sandbox-exec`, with a profile that refuses every write except to `/dev`, the temp folders, the harness's own folders (the user's settings, commands and rules in them stay read-only), the login keychain, `~/.npm`, and the folder the table allows. In the state dir, it leaves only the sub's inbox, `tmp`, `logs` and, for agy, `agy-hooks`: with `intents` refused, a sub cannot forge a record. It also refuses connections to Rex's and omp's daemon sockets, which start commands for whoever asks.
- **Codex** uses its own sandbox on every system (§14.7): one inside another fails.
- **Linux**, omp, Claude Code and agy: a read-only sub, and a sub of a sandboxed Codex, are refused, with the advice to use Codex. So there, every agent but a rexompTab can only have subs on Codex. In an in-place tab, "never commits" is then only in the sub's prompt, as it is for its caller.
- `rexomp` itself refuses, in a limited sub, every command but those its hooks and the memory need, `rexomp term` included, and the guard refuses `rex`.

**What this does not cover**: it prevents accidents and is not a security boundary.

- A limited sub reads every file the user can read, uses the network, and writes the temp folders and its harness's own folders. What it does through a remote service or another program's socket is not held.
- A limited Codex sub can reach Rex's socket: no Codex setting tried blocks it while the network is on. Only the guard refuses `rex`, and only an environment variable makes `rexomp` refuse `term`, so a script gets past both.
- The core's socket stays open to every limited sub, since its hooks need it. Through it, a sub could report a false status for another block, or run a plugin's command outside the sandbox.
- A limited agy sub can write the hook files of other agy sessions, in `agy-hooks/`.
- A sub that is not limited can do all its caller can.

---

## 15. Pane host and pty runner

### 15.1 Pane host (`rexomp _pane <pane_id>`)

The host is the program of every child pane.

1. Fetch the argv from the pane row (core, or the file).
2. Run the child (view, runner, TUI) as a subprocess in the same pty.
3. When the child exits, mark the pane `idle` with `done_at`, keep the screen and show the status line.
4. Wait for a handoff: core `pane.handoff`, or a watch on `handoff/<pane_id>` written tmp + rename.
   - While it waits, the host reads stdin only when any key closes the pane (service panes). Other panes do not read it, and keys typed meanwhile are flushed, so the next program in the pane does not get them.
   - Agent panes wait up to 15 s. A handoff arriving within 12 s clears the screen (`\e[2J\e[3J\e[H`) and runs the new argv.
   - Init panes after a failure wait without limit (Spec §2.6 `init_idle`).
5. On close: `pane.closed` (or a commit; neither when hung up, §9.1), then exit, and Rex closes the block.
   - Equalize runs 1 s later in the core, or through a detached `rexomp _layout equalize <anchor>` (Spec lesson 15).

The host never lists processes and never prints from background loops (Spec lesson 2).

### 15.2 pty runner (`rexomp-pty`), replacing `script -F` + perl + `stty` loop

- **Crates**: `rustix` for `openpt`, termios, window size, `kqueue` and `pidfd`; `libc` for the pre-exec `setsid`/`TIOCSCTTY`/signal defaults; `signal-hook` for SIGWINCH, HUP, TERM, INT, QUIT and USR2. Plain threads and a channel carry the IO and the events; no tokio.
- **Outer side**: the pane's tty.
  - Put it in raw mode, save its termios and restore them on every exit path (drop guard plus signal handler).
  - stdin is forwarded byte for byte to the pty master. Ctrl-C reaches the child's line discipline as `0x03`, so the runner itself never gets SIGINT from the keyboard.
- **Child spawn** (`Command` with `pre_exec`):
  1. `setsid()`, then `ioctl(slave, TIOCSCTTY)`: the child leads a new session with the inner pty as its controlling tty.
  2. Unblock all signals, and set `SIG_DFL` for INT, QUIT, TSTP, TTIN, TTOU, PIPE, HUP and CHLD. This fixes "Ctrl-C ignored in background jobs" (Spec lesson 6).
  3. `dup2` the slave onto 0, 1 and 2; then `execvp($SHELL, ["-c", cmd])`.
  - The env is the pane env (§4.3); omp's agent env is never inherited.
- **Initial size**: copy the outer `TIOCGWINSZ` onto the master **before** spawning.
- **SIGWINCH**: on each outer SIGWINCH, read the outer size and `TIOCSWINSZ` it onto the master; the kernel then signals the child's foreground group (Spec lesson 7, without a 0.5 s loop).
- **Output tee**: master → outer stdout (raw) **and** → `log` (raw bytes, append). `rexomp term` and `init-wait` follow the log.
  - Raw rather than ANSI-stripped, so omp's own output handling (including `notify` regexes on job output) sees what eclips gave it (Spec §6.1).
  - There is no readiness parsing in rexomp; eclips has none either (Spec summary 27).
- **Owner watch**, for service panes: `owner_pid` is the `rexomp term` process.
  - macOS: `kqueue` `EVFILT_PROC NOTE_EXIT`. Linux: `pidfd_open` + poll. No polling, no `pgrep`.
  - When the owner exits, send SIGHUP to the child's process group, wait 2 s, then KILL; exit code 129 (Spec lesson 13).
- **Signals to the runner**:
  - `SIGHUP`, `SIGTERM` (pane closed) → HUP the child group → exit code 129.
  - Reinit keeps its own escalation (INT 10 s → TERM 5 s → KILL 3 s on the recorded child pgid, then `init-cleanup.sh` after a KILL), so the runner needs no USR1.
  - `SIGUSR2` = `term.stop`: INT, 3 s, TERM, 2 s, KILL on the child pgid, exit code 143. SIGTERM keeps meaning "pane closed" (129).
- **Exit codes** written to `exit`: the child's code; or 128+signal if a signal ended it; 129 if the pane was closed or the owner died; 143 if stopped. Written atomically.
- **State-dir watch**: if the term dir disappears (wrap cleaned it), the runner and the `term` waiter exit with 129 (Spec lesson 10). The runner checks it once a second (a `stat`, no process listing).

### 15.3 `rexomp term` (the agent's job side)

1. Delete the `terms/` dirs whose `exit` file is more than 7 days old. Then create `terms/<sanitized-label>-<ts>-<pid>/` with `meta.json`, owner = own pid, and an empty `log`.
2. `term.start` (core), or the client's own layout when the core is down → service pane (command column, labelled `Run: <label>`) → host → runner.
3. Follow `log` to stdout from offset 0 (a 250 ms poll; the file stays open and is read only when it grew) until `exit` exists or the dir is gone; flush the remaining output.
4. On SIGTERM, INT or HUP: `term.stop` (or SIGUSR2 to `runner_pid`; a pane not started yet is closed), wait at most 5 s for `exit`, exit 143. Without a pane (no Rex block, Rex down) the command runs inline instead (P1).
5. Exit with the child's code.

After the child exits, the service pane shows `── exited (N) ──` and closes after 15 s or on any key, so a crash stays readable. This differs from eclips, whose pane closed at once (OQ-12, decided).

### 15.4 `rexomp view`

- A plain streaming renderer, not ratatui, so scrollback works.
- Reads omp, Claude Code, Codex and agy transcripts, telling the format from each line: `type: "message"` is omp's, `type: "user"` or `"assistant"` is Claude's, `type: "response_item"` (tool calls) and `"event_msg"` (messages and finished items) are Codex's, `type: "USER_INPUT"`, `"PLANNER_RESPONSE"`, `"GENERIC"` (tool results, shown when they failed) and `"SYSTEM_MESSAGE"` (pings, and messages between an agent and its subagents) are agy's. A Codex subagent's transcript starts with a copy of its parent's history, which is skipped.
- Follows the transcript (waiting for it to exist; a 500 ms poll) and prints:
  - user messages: `▶ user` in blue plus the first 12 lines;
  - assistant text;
  - `⚙ tool  intent`, dimmed and truncated to 140 characters;
  - `✗ error` in red, truncated to 200 characters.
- Control characters are stripped (Spec §5.3, lesson 8).
- On `pane.done` (or the done key's file), it waits 1 s, prints `── done ── closing in 15 s` and exits, and the host takes over.
- Opening a pane for a key clears that key's done mark first, so a revived subagent (same session id) is followed again; the host clears it again once the view exits.

---

## 16. Extension API

### 16.1 Model

```mermaid
flowchart LR
  REG["Registry<br/>(enabled only)"] --> B1["built-in Rust modules<br/>impl traits"]
  REG --> EX["ExternalPlugin adapter<br/>impl the same traits"]
  EX <-- "stdio NDJSON JSON-RPC" --> P["plugin process<br/>(any language)"]
  CORE["core services:<br/>dashboard, spawn/wrap, assistant,<br/>CLI dispatch, omp commands"] --> REG
```

- Built-in modules and external plugins implement the **same `Plugin` trait**. The external adapter (`rexomp-plugin/src/external.rs`) turns each call into a JSON-RPC request to the plugin process.
- Only `[plugins] enabled` entries are instantiated (P7). Discovery reads manifests only for `rexomp plugin list`.

**As built (phase 7)** — choices made where the sketch below did not hold:

- One `Plugin` trait whose methods are the JSON-RPC calls (`call(method, params, deadline)`, `command`, `notify`): built-ins and external processes are routed the same way, and the manifest's `contributes` says which calls apply. Calls are synchronous with a deadline each (the workspace has no async runtime; P1 holds through threads and deadlines).
- No `LayoutPolicy` and no `layout` contribution: the layout sets each column's width once and gives every pane of a column an equal height (§13.2), so there is no ratio to override.
- Plugins come only from `$XDG_CONFIG_HOME/rexomp/plugins/<name>/`: the repo config layer (§12.3) adds no plugin search path.
- The built-ins `issues`, `personas`, `scripts`, `usage` and `zed` are on by default (`plugins.enabled` default); `rexomp plugin enable|disable` rewrites the list through the config history.
- The core hosts the external plugins, one process per plugin per project, for every dashboard and CLI; it caches each `data/fetch` 5 s and fans `data/invalidate` out to subscribed dashboards (`plugin.invalidate`). A client whose core is unreachable runs the plugin itself, and stops it once the core answers again. Built-ins run in-process where they are used.
- `/rx-<plugin>-<name>` (the Claude Code mod registers them too, §14.5): the omp extension registers them at load from `$STATE/plugins/omp-commands.json`. It then refreshes that cache with `rexomp plugin omp-commands` in the background, only when the cache is missing or older (by ctime) than one of its inputs: `$REXOMP_BIN` (the built-in manifests), the global, project and repo `config.toml`, the `plugins/` dir and each `plugins/*/plugin.toml`. Plugins enabled only through `REXOMP_*` variables do not trigger a refresh. `rexomp plugin omp-commands` rewrites the cache only when the JSON changed; otherwise it only updates its mtime.
- `hook/deploy` fires when the deploy source sees `prod.sha` change; `hook/masterStart` when a master registers with the core.
- There is no `work` contribution and no `work/*` call: the assistant policy is deferred with the Notion and Slack plugins (§16.8).
- Built-ins keep their own deadlines (`deploy.sh` 60 s as in eclips, usage 20 s) on background threads; external plugins are capped at 30 s.

### 16.2 Manifest `plugin.toml`

```toml
name = "deploy-panel"            # [a-z0-9-], unique
version = "0.1.0"
api = 1                          # plugin API major; core refuses unknown majors
description = "Next deploy panel"
command = ["python3", "plugin.py"]   # cwd = plugin dir; omit for built-ins
contributes = ["data", "action"]     # data action command omp_command hook init persona setup memory
hooks = []                       # e.g. ["pre_wrap", "post_wrap"]
required_hooks = []              # subset of hooks whose failure refuses (spawn/wrap only)
[timeouts]                       # ms; caps: 30000
initialize = 2000
call = 2000
render = 5000
[permissions]
env = ["DEPLOY_TOKEN"]           # only these env vars are passed (plus PATH, HOME, LANG)
memory = "none"                  # none | read | propose
paths = ["root"]                 # paths passed in context: root, worktrees, state (plugin's own subdir)
confirm_actions = true           # actions need user consent (non-TTY refusal / --yes, rexomp protocol)
[[commands]]                     # CLI: `rexomp deploy-panel <name>`
name = "refresh"
description = "Refresh the deploy panel"
[[omp_commands]]                 # omp slash command, registered by the extension as /rx-deploy-panel-deploy-status
name = "deploy-status"
description = "Summarize the next deploy"
template = "Run `rexomp deploy-panel status` and summarize it in 3 lines."
[[settings]]                     # optional; onboarding lists them as plugins.<plugin>.<key>, next to the core keys (§19)
key = "script"
kind = "str"                     # bool | str
since = "0.1.0"                  # version that introduced the setting
description = "Command printing the deploy JSON"
```

### 16.3 Extension points: Rust traits and the JSON-RPC methods they map to

One synchronous trait, in `rexomp-plugin/src/api.rs`. Built-ins implement it in Rust; the external adapter implements it by sending each call as a JSON-RPC request to the plugin process. The manifest's `contributes` says which calls a plugin answers; the registry (`Plugins`, in `host.rs`) only asks plugins that contribute the matching kind.

```rust
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> &Manifest;
    fn call(&self, method: &str, params: Value, deadline: Duration) -> Result<Value, PluginError>;
    fn command(&self, name: &str, args: &[String], tty: bool, deadline: Duration, out: &mut dyn FnMut(&str)) -> Result<i32, PluginError>;
    fn notify(&self, method: &str, params: Value);
    fn start(&self) -> Result<(), PluginError>;
    fn status(&self) -> Status;
    fn shutdown(&self, grace: Duration);
}
```

`command`, `notify`, `start`, `status` and `shutdown` have default bodies, so a built-in usually implements only `manifest` and `call`. Everything a plugin may do for the core (invalidate a source, post to the inbox, read memory, log) goes through a second trait, `Services`, that the core or the client hands to the external adapter.

| Contribution | JSON-RPC (core → plugin) | Notes |
|---|---|---|
| (every plugin) | `initialize {api, project, root, paths, config}` → `{capabilities}` | `config` = the plugin's `[plugins.<name>]` table |
| (every plugin) | `shutdown` then `exit` notification | the process gets a grace period, then it is stopped |
| `data` | `data/list` → `{sources, default_panels?}`, `data/fetch {source, params}` → source data | the same JSON schema as command sources (§18.4). `default_panels` has no consumer yet: nothing merges it into the dashboard definition |
| `action` | `action/list`, `action/invoke {id, target, consent}` | `consent` = `tty`, `yes` or `none`; `none` is refused when the manifest or the action asks for confirmation |
| `command` | `command/run {name, args, tty}` → stream of `command/output` notifications, then `{code}` | |
| `hook` | `hook/preSpawn`, `hook/postSpawn`, `hook/preWrap`, `hook/postWrap`, `hook/masterStart`, `hook/deploy` | a pre-hook answers continue (with notes) or veto (reason, guide); a failing hook in `required_hooks` vetoes |
| `init` | `init/commands`, `init/cleanup` | |
| `persona` | `persona/list` | also allowed as static `personas/*.md` next to the manifest, with no process |
| `setup` | `setup/detect`, `setup/run {id}` | |
| `memory` | `memory/changed {path, rev}` (notification to the plugin) | plugin → core: `memory/read {path}`, `memory/propose {text}`, allowed by `permissions.memory` |

| Notification (plugin → core) | Effect |
|---|---|
| `data/invalidate {source}` | the core drops the plugin's cached fetches and sends `plugin.invalidate` to subscribed dashboards, which refetch |
| `inbox/post {text, ref?}` | message to the master (`kind: "plugin"`) |
| `log {level, msg}` | goes to `core.log` at that level, with the plugin's name |

**Framing**: newline-delimited JSON-RPC 2.0 on stdin and stdout, as MCP stdio does, so a bash plugin can use `jq`. stderr goes to `logs/plugins/<name>.log`.

### 16.4 Guarantees plugins cannot break

| Point | Deadline | Failure or timeout | Veto |
|---|---|---|---|
| `pre_spawn` | 2 s | non-required: skip with a warning; required: refuse (exit 1, nothing created) | refuse (exit 1) |
| `post_spawn` | 10 s | logged | n/a |
| `pre_wrap` | 5 s | non-required: skip with a warning; required: exit 2, before the PONR, nothing changed | exit 2 + guide |
| `post_wrap` | 10 s | logged; that step counts as failed and wrap exits 3; every other step still runs | n/a |
| Panels, sources | §12.1 | stale cache | n/a |
| Actions | manifest | error toast | n/a |

Hooks run in manifest-name order, sequentially, so their outcome is deterministic. No hook can skip the built-in checks of §8.2 or reorder §8.3.

### 16.5 Discovery, enabling, versioning

- Search path: `$XDG_CONFIG_HOME/rexomp/plugins/<name>/plugin.toml`. No plugin is read from the repository, and repo scripts (§12.3) run only after `rexomp trust`, so a cloned repo cannot make rexomp run code without the user's trust.
- Built-ins:
  - `scripts` (deploy, init, init-cleanup);
  - `zed` (worktree location detection, `tasks.json` init source and task runner);
  - `issues` (ticket and review-request sources for the `issues` template: Notion databases, the repo's GitHub issues and review requests, §16.8);
  - `usage` (usage panel: omp and the CLIs of the agents in use);
  - `rexomp_tabs` (active and done panels, always on as core UI);
  - `personas` (poirot, pistache, rules).
- Versioning:
  - The manifest's `api` major must equal the core's plugin API major, else the plugin is not loaded and `rexomp doctor` explains why.
  - Within a major, the `initialize` capabilities negotiate optional methods.

### 16.6 Supervision and isolation

- One process per external plugin, started lazily: at the first use of a capability, or at core start if it contributes a hook or a source.
- Calls are concurrent with `id` multiplexing, limited to 4 in flight per plugin.
- Crash handling:
  - restart with backoff of 1, 2, 4 … up to 60 s;
  - **circuit breaker**: after 5 crashes in 10 min the plugin is disabled until the core restarts. Its panel shows `plugin crashed`, and `rexomp doctor` shows its last stderr lines.
- Permissions:
  - The plugin env is `PATH HOME LANG TERM` plus its `env` allowlist.
  - cwd is the plugin dir. Its writable state dir is `$STATE/plugins/<name>/`.
  - **This is not a sandbox** (non-goal): permissions limit what rexomp hands over, not what the OS allows (OQ-11).

### 16.7 Worked example: an external deploy data source (Python)

This reproduces eclips' "next deploy" panel (Spec §7.3) outside the core, to show the protocol end to end; it is the version tested end to end in phase 7. In practice the built-in `scripts` plugin already runs `deploy.sh` with the same JSON contract. A user who only wants a panel would write a **command source** instead (§18.4), with no plugin at all. A plugin is worth it when it also contributes actions, hooks or CLI commands.

`~/.config/rexomp/plugins/deploy-panel/plugin.toml`:

```toml
name = "deploy-panel"
version = "0.1.0"
api = 1
description = "Next deploy panel"
command = ["python3", "plugin.py"]
contributes = ["data", "action", "command", "omp_command"]
[permissions]
env = ["DEPLOY_TOKEN"]
paths = ["root", "state"]
confirm_actions = false
[[commands]]
name = "status"
description = "Print the next deploy"
[[commands]]
name = "refresh"
description = "Refresh the deploy panels"
[[omp_commands]]
name = "deploy-status"
description = "Summarize the next deploy"
template = "Run `rexomp deploy-panel status` and summarize it in 3 lines."
```

Enabled with `rexomp plugin enable deploy-panel`, and configured with `rexomp config set plugins.deploy-panel.script ~/bin/deploy-status` (any command printing the eclips deploy JSON). The config then holds:

```toml
[plugins]
enabled = ["deploy-panel", "personas", "scripts", "usage", "zed"]
[plugins.deploy-panel]
script = "~/bin/deploy-status"
```

`plugin.py`:

```python
#!/usr/bin/env python3
import json, os, subprocess, sys
cfg, root, state = {}, None, None

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n"); sys.stdout.flush()
def reply(i, result=None, error=None):
    send({"jsonrpc": "2.0", "id": i, **({"error": error} if error else {"result": result})})
def notify(method, params):
    send({"jsonrpc": "2.0", "method": method, "params": params})

def done_ids():
    try: return set(json.load(open(state)))
    except FileNotFoundError: return set()

def deploy():
    return json.loads(subprocess.run([os.path.expanduser(cfg["script"])], cwd=root,
                                     capture_output=True, text=True, timeout=4, check=True).stdout)

def fetch(source):
    d = deploy()
    if source == "pending":                       # one record per PR that ships next deploy
        items = [{"ci": p["ci"], "pr": p["pr"], "title": p["title"],
                  "todos": "; ".join(t["text"] for t in p["todos"])} for p in d["pending"]]
    else:                                         # "todos": undone post-deploy todos
        done = done_ids()
        items = [{"id": t["id"], "pr": p["pr"], "kind": t["kind"], "text": t["text"]}
                 for p in d["deployed"] for t in p["todos"] if t["id"] not in done]
    meta = {"prod_sha": d["prod"]["sha"][:7], "deployed_at": d["prod"]["deployedAt"], "ahead": d["ahead"]}
    return {"shape": "records", "items": items, "meta": meta}

DEFAULT_PANELS = """
[panels.deploy]
title = "next deploy"
widget = "table"
source = "plugin:deploy-panel/pending"
header = " prod {meta.prod_sha} · +{meta.ahead}"
columns = [
  { field = "ci", format = "ci" },
  { field = "pr", format = "#{}", min = 4 },
  { field = "title", flex = 1 },
]
row_action = { action = "none" }
keys = { p = { action = "refresh" } }
empty = "nothing pending"
"""

for line in sys.stdin:
    m = json.loads(line); i, meth, p = m.get("id"), m.get("method"), m.get("params") or {}
    try:
        if meth == "initialize":
            cfg, root = p["config"] or {}, p["root"]
            state = os.path.join(p["paths"]["state"], "done.json")
            os.makedirs(p["paths"]["state"], exist_ok=True)
            reply(i, {"capabilities": {"data": True, "actions": True}})
        elif meth == "data/list":
            reply(i, {"sources": [{"id": "pending", "shape": "records", "refresh_every": "10m"},
                                  {"id": "todos", "shape": "records", "refresh_every": "10m"}],
                      "default_panels": DEFAULT_PANELS})
        elif meth == "data/fetch":
            reply(i, fetch(p["source"]))
        elif meth == "action/list":
            reply(i, [{"id": "done", "label": "Done", "scope": "item", "confirm": False}])
        elif meth == "action/invoke":
            ids = done_ids() | {p["target"]["item"]["id"]}
            json.dump(sorted(ids), open(state, "w"))
            reply(i, {"message": "done: " + p["target"]["item"]["text"]})
            notify("data/invalidate", {"source": "todos"})
        elif meth == "command/run" and p["name"] == "status":
            d = deploy()
            notify("command/output", {"text": f"prod {d['prod']['sha'][:7]}, {d['ahead']} commits ahead"})
            for pr in d["pending"]:
                notify("command/output", {"text": f"#{pr['pr']} {pr['title']} (CI {pr['ci']})"})
            reply(i, {"code": 0})
        elif meth == "command/run" and p["name"] == "refresh":
            for source in ("pending", "todos"):
                notify("data/invalidate", {"source": source})
            reply(i, {"code": 0})
        elif meth == "shutdown":
            reply(i, None)
        elif meth == "exit":
            break
        elif i is not None:
            reply(i, error={"code": -32601, "message": meth})
    except Exception as e:  # never crash on one bad call
        if i is not None:
            reply(i, error={"code": -32000, "message": str(e)})
```

A user panel recreates eclips' `d1`–`d9` on the todos, in `~/.config/rexomp/dashboard/dashboard.toml`:

```toml
[[views.master.layouts]]
when = "true"
root = { col = ["active", "deploy", "todos"] }

[panels.todos]
title = "after deploy"
widget = "list"
source = "plugin:deploy-panel/todos"
line = " #{pr} {text}"
row_keys = "d"
row_action = { action = "plugin:deploy-panel/done" }
empty = "nothing to do"
```

End to end:

1. The plugin is enabled, so its manifest is read; it contributes a source, so the core starts it at once: `python3 plugin.py` in its directory, with env `PATH HOME LANG TERM DEPLOY_TOKEN`, then `initialize` and `data/list`.
2. Its `default_panels` land in `$STATE/cache/plugins/deploy-panel.panels.toml`, merged **below** the user's files (§18.2): here it replaces the built-in deploy panel, and the user can still move, restyle or remove it.
3. Every dashboard (the master band, a second one, any Work pane) fetches `plugin:deploy-panel/pending` through the core: one process for all, each answer cached 5 s, refetched every `refresh_every` and on `data/invalidate`.
4. `d1` on the todos panel calls `action/invoke` with the row; the plugin marks it done and sends `data/invalidate`, which the core fans out, so every dashboard showing the todos refetches.
5. `rexomp deploy-panel status` runs `command/run` through the core and prints its `command/output` lines; `/rx-deploy-panel-deploy-status` in omp sends the template, and the agent runs that command and summarizes it.
6. If the script hangs, the call times out after 5 s, the panel shows its last data with `stale`, and nothing else waits. If the plugin crashes, the backoff and circuit breaker of §16.6 apply. If the core goes down, each dashboard runs the plugin itself until the core answers again. If the plugin is disabled, it costs nothing and its panels disappear from the effective definition.

### 16.8 Notion and Slack plugins (deferred)

These are out of scope for the migration phases. They do not block parity, and nothing in the core assumes them. They are opt-in; many users, Jonas included, will not enable them. One exception exists: the core's trigger scheduler has a built-in Notion source (`builtin:notion.assigned`, `Source::NotionAssigned` in `rexomp-domain`) that reads the `issues` plugin's Notion sources (§16.9, `.agents/memory/decisions/product/triggers.md`).

The built-in `issues` plugin gets the GitHub repo from the `origin` remote, and runs `gh repo view` only when that remote is not on github.com. The answer is kept per plugin instance; a failed lookup is tried again next time. For a fork whose `gh` default repo is the upstream, `meta.repo` can show the fork's name; the issue and PR lists are unchanged, since `gh` resolves them itself.

**Notion**: the tickets list is the built-in `issues` plugin. Its sources (`plugin:issues/notion.<id>`, `plugin:issues/github`, `plugin:issues/reviews`) feed the `issues` template (§18.6); its settings live under `[plugins.issues]` (`github`, `notion_token`, `notion.<id>.database` and `.filter`), and the Notion token comes from env `NOTION_TOKEN`, then `REXOMP_NOTION_TOKEN`, then `plugins.issues.notion_token`. The ticket workflow will be added to that plugin later:

- the `hook` contribution (`pre_spawn` to set the status on start, `pre_wrap` for `require` and `guide`, `post_wrap` for `set`, `set_by` and `comment_unless` on finish, replacing `on_start` and `on_finish`);
- the `action` contribution (comment, start with confirm);
- the `command` contribution (`rexomp issues ticket show|set|comment` with the consent protocol);
- a work source (pagination and 429 backoff for the assistant, fixing Study §4); the plugin API has no `work` contribution yet (§16.1);
- `[[omp_commands]]` (a finish command).

Item links live in `rexomp_tabs[].links`, which are generic.

**Slack**: a work source (`search.messages` for `<@USER>`, 60 s, about 120 lines today, Study §4) that feeds the core assistant. It is a trivial port and a good first external plugin after phase 7, but not part of parity.

**Assistant policy** stays in the core and is source-agnostic:

- new items from enabled sources pass the `Seen` dedupe and the "ignore items present on first enable" rule;
- each becomes an inbox message `kind: "item"`;
- the master decides, respecting `max_prepared` with `spawn --prepared` (Study §3).

### 16.9 Triggers

Triggers act on events on their own: opt-in built-in sources, polled by the core. A `notify` event becomes one inbox message to the master (`kind: "item"`); a `spawn` event makes the core start an agent for it itself (a trigger agent pane or a ping to the owning rexompTab for a PR, a rexompTab for a Notion ticket). Nothing runs until a trigger file enables a source.

**Files**: one trigger per file, its id the file name (`[a-z0-9_-]+`), hot-reloaded and layered like dashboard definitions (§18.2):

| Layer (later wins) | Path |
|---|---|
| Global | `$XDG_CONFIG_HOME/rexomp/triggers/<id>.toml` |
| Per project | `$XDG_CONFIG_HOME/rexomp/triggers/projects/<project>/<id>.toml`, replacing the global file with the same id |

```toml
v = "1.5"                                   # rexomp version the file was written for (§12.3)
source = "builtin:github.pr_review"         # or builtin:github.pr_status, builtin:notion.assigned
every = "2m"                                # default 2m
action = "spawn"                            # notify (default) | spawn
brief = "Address the new {kind} by {author} on PR #{number} ({url}):\n{body}"   # spawn only, required
title = "Address review on PR #{number}"    # spawn only, optional; used by a spawned rexompTab (Notion)
type = "Fix"                                # spawn only, optional; used by a spawned rexompTab (Notion)
```

- Agents write them with `rexomp trigger set <id> [--project]` (TOML on stdin, validated, `v` stamped, previous version kept in `.history/`) and `rexomp trigger rm <id> [--project]`; `rexomp trigger list [--json]` shows each trigger's last run, last error and seen count, and the files that do not load. The dashboard source `builtin:triggers` serves the same listing and the `triggers` template shows it (§18.6). An unknown key, source, action or template field refuses the file. Templates fill `{field}` from the event; an unknown field is refused at load.
- Sources and their fields:
  - `builtin:github.pr_review`: new reviews and review or issue comments on the user's open PRs in the project repo, from one `gh pr list --author @me --state open --json number,title,url,author,reviews,comments,headRefName` in the root, with the `timeouts.gh_ms` deadline. The user's own items and pending reviews are skipped. Fields `number`, `title`, `url` (the comment's, else the PR's), `pr_url`, `author`, `kind` (`review`|`comment`), `state`, `body`, `branch` (the PR's `headRefName`).
  - `builtin:github.pr_status`: the user's open PRs in the project repo that became ready or whose checks failed, from one `gh pr list --author @me --state open --json number,title,url,headRefName,headRefOid,isDraft,reviewDecision,statusCheckRollup` in the root, with the `timeouts.gh_ms` deadline. `ready`: not a draft, `reviewDecision` APPROVED or empty (no review required) and every check passed (SUCCESS, NEUTRAL or SKIPPED; no check counts as passed). `failed`: at least one check FAILURE, ERROR, CANCELLED, TIMED_OUT or ACTION_REQUIRED (the same classification as the Work pane's PR section, `rexomp_domain::checks`). A pending PR has no event. Event id: `<pr url>:<status>:<headRefOid>`, so one event per PR, commit and status; a new push can fire again. Fields `number`, `title`, `url`, `branch` (the PR's `headRefName`), `status` (`ready`|`failed`), `tab` (the active rexompTab owning the branch's worktree, else empty). `notify` only: `action = "spawn"` is refused at load.
  - `builtin:notion.assigned`: new tickets in the `issues` plugin's Notion sources (`plugins.issues.notion.<id>`), fetched through the plugin the core hosts, so its token resolution applies and the token never leaves it. Event id: the page URL. Fields `id` (the ticket ref), `title`, `url`, `source`.
  - `builtin:command`: runs the key `command` (required for this source, refused for others) with `sh -c` in the main checkout. It fires when `(exit code, stdout)` differs from the previous poll's (A→B→A fires twice); a launch failure is a poll error, a non-zero exit is not. Fields `command`, `exit`, `output` (stdout trimmed), `title` (first non-empty output line, else `exit <code>`). `spawn` behaves like `builtin:notion.assigned`.
- **Temporary triggers**: `rexomp trigger set|rm <id> --temp` writes or removes `triggers/projects/<project>/temp/<id>.toml`, which overrides the same id in the other layers; `list` marks it (`temp: true` in `--json`). The project's temp dir is deleted when a master starts for the project (new session), but not when Rex restores one after its server restarted (§9.1). The `triggers` template's `+` after the title (or `c`) runs `rexomp setup` with a request to create one.
- **Scheduler**: the core loads the files at start and on every change of `triggers/` (fs notify), keeps a trigger's last valid definition while its file is invalid, and polls each trigger every `every` on its own thread, skipping a round while the previous poll still runs. Triggers run only while the core does.
- **Seen**: `$STATE/triggers/<id>.json` keeps the ids seen (≤500, the current ones first). The first successful poll only records them, so enabling a trigger never floods the inbox; later polls handle the unseen ones (post or spawn), once. A failed poll records `last_error` and changes nothing else; an event whose post or spawn failed stays unseen and is handled on the next poll. `fired` counts the events posted or spawned since the rexomp session started (`fired_since`, the latest master `started_at`); a poll in a new session restarts it at 0, and the listing shows 0 for a count from an older session. `events` keeps the last 3 fired events with their `target`: `master` for `notify`; for `spawn`, the rexompTab slug (a PR tab pinged, or a Notion rexompTab) or `pane` (a trigger agent pane).
- **Actions**: `notify`: the core posts `trigger <id> notify: <event>` with `from = "trigger:<id>"` and `ref` = the event URL; the master reports it and proposes what to do. `spawn` isolates the conversation (the master's omp thread stays clean), not the code, and depends on the source.
  - `builtin:github.pr_review`: the event's `branch` field is the PR's `headRefName`; the core looks for the worktree on that branch (`git worktree list`). It never runs `git worktree add` nor spawns a rexompTab.
    - Worktree found and owned by an active rexompTab: the core posts to that tab's inbox (`inbox/tabs/<slug>/`, §7.7) a `kind: "item"` message, `from = "trigger:<id>"`, the event message as text, `ref` = the event URL. The tab's ping reads `REXOMP-PING <id> item from trigger <trigger-id>: <text>`. Target: the slug.
    - Worktree found, no tab owns it: the core opens a trigger agent pane in the master tab (block of the most recently active master, like an ask agent), cwd = that worktree. Target: `pane`.
    - No worktree: the same pane on the main checkout, and the core posts to the masters' inbox a `kind: "item"` from `trigger:<id>`: `trigger <id>: no worktree for branch <branch> (PR #<n>); a read-only trigger agent opened on the main checkout`. Target: `pane`.
    - The trigger agent runs `rexomp _run-agent trigger <request-file>`, the request in `$STATE/asks/<opid>.md`: the rendered `brief` template, then `Worktree: <path> (branch <branch>)` or `No worktree for branch <branch>: you work read-only on the main checkout.` Role `trigger` (`REXOMP_ROLE=trigger`, `REXOMP_TRIGGER=<trigger-id>`), prompt `prompts/trigger.md`, model `models.trigger` (omp role `rexomp-trigger`), `ask.yml` (no approval prompts), pane title `Trigger agent: <event title>`. Guards as ask (§14.4): no write to the main checkout nor memory. It may edit files in its worktree to prepare fixes, never commits, pushes, checks out, stashes or resets, and reports milestones and a final summary with `rexomp report` (§7.7).
  - `builtin:github.pr_status` (`notify`): the core looks up the active rexompTab owning the worktree on the PR's branch (as for `builtin:github.pr_review`) and ends the event with it: `trigger <id> notify: PR #12 "Fix login" ready: checks passed, review approved · rexompTab fix-login` or `… checks failed: 2/7 failed · rexompTab fix-login` (`· no rexompTab` when none owns it), `ref` = the PR URL. The master asks the user a yes/no question; on yes it runs `rexomp tell <slug> "PR #<N> is ready: merge it with gh pr merge using the merge method the user configured (project rules or repository settings), then wrap."` or `rexomp tell <slug> "PR #<N> checks failed: find out why, fix it and push."` (§7.7). Nothing merges on its own.
  - `builtin:notion.assigned`: no message to the master; the core spawns a rexompTab itself, with the same spawn code as `rexomp spawn` (§7), in the Rex session of the most recently active master. Its slug is the kebab-cased `id` field (the trigger id when that is empty), with `-2`, `-3`, … when a rexompTab already has it. Its brief, in `$STATE/drafts/<slug>.md`, is the rendered `brief` template, a blank line and the event URL. Its type and title are the rendered `type` and `title` templates when set, else spawn's defaults; the ticket's URL is its issue link.
  - A refusal or error becomes the trigger's `last_error` and the event stays unseen, retried on the next poll.

---

## 17. UI

### 17.1 Architecture

There is one shared app shell in `rexomp-tui`, used by the dashboard and the Work pane. This replaces rexomp's two copy-pasted loops (Study §6.2).

There is no `Panel` or `Overlay` trait: the dashboard is data-driven. `def.rs` loads and merges the dashboard definition (§18) into a `Definition` of views, layouts and `Panel` entries; `dashboard.rs` holds the `Dashboard` model, one generic renderer for every panel of a definition; `shell.rs` runs the loop. The binary plugs its own side in through the `Host` trait of `shell.rs` (implemented in `src/cli/dashboard/host.rs`): built-in and plugin sources, actions, the source environment, the button look and the enabled plugins.

Layout of `crates/rexomp-tui/src/`, at directory level: `dashboard/` (view, layout, build, widgets, draw, input, scope), `def/` (load, check), `shell/` (command sources, text rendering), `onboarding/` (wizard, draw), `screensaver/`, `button/`, and `templates/` (the built-in dashboard templates), next to their parent modules and the smaller ones (`theme`, `format`, `text`, `data`, `dropdown`, `migrate`).

- **Loop**: a single task waits on its event sources:
  - a crossterm input thread;
  - the core's notifications, which the `Host` relays as refetches (`Host::watch`), and a file watcher on the definition files for hot reload;
  - a 1 s timer. It redraws only when the view shows clock-dependent text (`ago`, `in`, `reset`, `{now…}`, a meter, a `now` in a filter), when a toast expires or when data turns stale. The `age` format is not clock-dependent: it changes when its data refreshes. So the master view redraws every second (its usage panel shows "updated … ago"), and the Work pane does not.
- **Draw only on change** (a dirty flag). rexomp redrew 4–10 times per second (Study §5); the shell does not.
- IO runs on background threads that the shell starts itself, with results sent back as `Msg` over a channel: command sources (`shell/sources.rs`), built-in and plugin sources and actions through the `Host`, the source cache files, and definition reloads. The crate does not depend on `rexomp-client`.
- **Panels**: dashboard and Work pane panels are all entries of the dashboard definition (§18), drawn by the same generic renderer. Each renders a generic widget (table, list, kv, …) over source data. **The renderer has no built-in or plugin special case**: "active rexompTabs" is a default definition entry like any other. Plugins never draw directly.

### 17.2 Dashboard (master panes)

The master tab shows the dashboard as Rex panes stacked on top of its right column (§13.3), one per entry of `[views.master] panes`. Each runs `rexomp dashboard run --view master --panel <id>…`, which draws only those panels, bare: the Rex pane header is the title. A string entry is one panel alone, labeled with its rendered title (else its id), sharing the height left unless its `height.max` is a number; an array stacks panels in one pane labeled "Overview", each under its title without a frame, as high as the sum of their rows unless one has `height.fill`. The last panel of a pane draws its button bar on the pane's bottom row. Heights and labels are measured once, at master start, at the master pane's size, from the cached source data; a pane whose panels are all hidden then is not opened. Without `panes`, each panel of the layout that applies is its own pane. A layer that sets `layouts` without `panes` drops the `panes` below it. The view's keys (`i` deliver) work in every pane; its header and footer are not drawn there, except the corner warning of a definition or config problem. Known limits: Tab moves focus inside one pane only, digit numbering restarts in each pane, labels are not renamed later, and a changed `panes` applies at the next master start.

The **default definition** (§18.5) reproduces Spec §7.2. Everything below is data in that definition, not renderer code:

- **Panes**: `[["status", "version", "whats_new", "deploy", "usage"], "active", "done"]`.
- **Status line** (`status`, a one-row table over `builtin:core.health`):
  - left: ` <project>`;
  - right: `[N pending · i deliver]  N active · CPU N% · RAM N% · SSD N%` (the pending part only while pings are held; the percentages from `builtin:system.stats`);
  - `core offline · N pending` in dim when the core is unreachable (N = pending intents).
- **Version line** (`version`, a one-row table over `builtin:core.health`): `Rexomp: v<running>`; when the daily update check saw a newer release, or the core runs a newer rexomp than the pane (a client restarts the core on version skew), `New rexomp version: v<running> → ` and a `v<latest>` button that runs `rexomp restart`; while a restart waits for working agents, `Restarting: waiting for N rexomps to finish ` and a `Restart anyway` button that runs `rexomp restart --now`.
- **Panels** in the left column of the whole view (`dashboard check`, `dashboard render`): status, ¹ active, ² `done · this week`, ⁴ next deploy (shown only when `deploy.sh` exists), ³ usage. Plugin panels go where the definition's layout puts them.
  - **Wide** (≥130 columns): usage is the right column, width = 38% of the pane, capped at `width − need`, clamped to [46, 64].
  - Narrow: stacked.
- **Height budget**: as in Spec §7.2. Overflow shows `… N more`; empty shows `none`.
- **Rows**:
  - key 1–9, numbered across active then done;
  - colored `●`;
  - name bold; a child's row right after its parent's, indented with `↳ `, in the parent's group (§7.7);
  - PR (OPEN green, MERGED magenta, CLOSED red, else `-` dim, shown lowercased);
  - result (success green, cancelled yellow, error red);
  - tab open/closed;
  - age (`45s 12m 2h14 3d4h`);
  - model (prefix and date suffix stripped);
  - activity (dropped under 12 columns).
  - Width rules: model is dropped first, then tab, when the name would fall under 16; the name is at least 6.
- **Dot color** from status:
  - wrapped dim;
  - init running magenta, init failed red;
  - waiting yellow (Rex `blocked`/`question`, or a pending approval);
  - idle blue;
  - working green.
- **Keys**:
  - `1`–`9` jump (`session.select` with the rexompTab's window);
  - `c` usage refresh, `p` deploy refresh, `d`+digit marks a todo done;
  - `?` help; `e` opens the dashboard agent (`/rx-dashboard`) in its own tab (§18.6);
  - **no quit key** (the band is permanent; closing it is a Rex action, matching eclips).
  - Mouse: click a row to select it, double-click it (400 ms) to jump, buttons replay keys, the wheel scrolls the list under the pointer without moving the selection; hovering a row with an action tints it (`[styles] hovered = "bg:#22252e"`, the selection wins) and the pointer turns into a hand over rows and buttons with OSC 22 (rexomp).

### 17.3 Work pane (rexompTab band)

Kept from rexomp (Study §5). It is the `views.rexomp_tab` part of the same definition (§18), so it is customizable too, with event-driven data:

- It reproduces rexomp 0.x's Work pane:
  - header `<branch> → <upstream> ↑a ↓b · ↓<behind base> · <PR summary with CI checks>`;
  - buttons `Open in <Editor>` (from `editor.command`), Open ticket (when spawned with `--issue`), Create PR (no PR yet; the PR section opens an existing one), Address review (unresolved review threads), Rebase (when the base moved on), Reinit (`rexomp reinit`, when the worktree's init failed), Wrap, Delete, then the pinned tasks 1–9;
  - one `Work` panel of sections: Task, Progress (agent todo, tokens and cost from the transcripts), Screenshots (from the agent's last report with omp, from its last reply naming images with Claude Code, Codex and agy), Done (commits and diffstat since the fork), In progress (staged, not staged, untracked), Tasks (Zed's file and `[worktree.tasks]`, `/` filter);
  - a parent also gets a `children` panel after the buttons (title, branch, PR number and state, status, last report; `c1`–`c9` jump to the child's tab) (§7.7);
  - a `PR` section (panel `pr_feedbacks`) appears after the children (one row per review thread and per changes-requested review body). Header: `PR #<number> · <state> · checks <checks> · <total> feedback(s), <open> open` (singular when total is 1: `1 feedback`); checks is `⏳ <passed>/<total>` while checks run, `✅` when all passed, `❌` when at least one failed (a failure wins over running ones), and the part is hidden when the PR has no checks (meta `checks_title`); only the state colored (open green, merged magenta, closed red); `PR #<number>` is underlined and a click on it opens the PR, as does `p`; open counts rows with tone open or blocking, total all rows. The section shows whenever the worktree has a PR, with only its header when there is no feedback, and is hidden when there is no PR. When the PR is merged, its button bar repeats the `w` Wrap button. Each row shows: icon (● open, ↩ answered, ✓ resolved, ◌ outdated, ✖ blocking) and status styled by tone (open yellow, answered blue, resolved green, outdated dark-gray, blocking red; a blocking thread whose last comment is by the viewer shows answered ↩ in red), author (`@login` of the thread's first comment or the review author), place (`path:line`, or `path` alone, empty for a review row, droppable), text (last comment body, whitespace collapsed, pullpo badge replaced by `[label]`), and age. Row action (Enter/`g`): open the thread or review in the browser. `f` Fix: sends the thread to the rexompTab's agent pane, with a message to prepare the fix as uncommitted local changes in the worktree, or reply on GitHub if the comment does not apply. No Resolve or Reply action, no row number keys. Data from the existing `rexomp_tab.pr` refresh (every 60 s, one `gh api graphql` query extended with no extra call: viewer login, reviewThreads(first: 100) with isResolved, isOutdated, path, line, comments(first: 100) with author login, body, createdAt, url, pullRequestReview.state; reviews(first: 100) with author login, body, state, createdAt, url).
  - the rexompTab's Rex tab name carries its PR state emoji: `🔀` merged, `⏳` checks running, `✅` open, not draft, approved (or no review required) and checks passed; `ui.tab_pr_emoji = false` keeps plain names and removes an emoji already shown;
  - footer `←→ choose · ⏎ press · Tab next · / filter tasks · q quit`.
- An in-place rexompTab (§7.9; `rexomp_tab.task` meta `in_place`) keeps Task, Progress, Screenshots, In progress (the main checkout's status, other tabs' changes included) and Tasks, and hides the branch header, Done, Create PR, Address review, Rebase, Review, the PR section and the tab's PR emoji. Reinit never shows, since it has no init.
- Every part is a built-in source (`rexomp_tab.task`, `rexomp_tab.upstream`, `agent.todo`, `git.commits`, `git.status`, `rexomp_tab.tasks`, `rexomp_tab.pr`, `rexomp_tab.screenshots`, `rexomp_tab.children`) and a panel of the default definition; the `Work` panel is the generic `sections` widget.
- Placement: alone beside its agent, the band is the whole right column (as in 0.x); once panes open below it, it gets an equal share of the height (§13.2).
- **Refresh**: git sources every 10 s (every 300 s while the worktree watch is active), the todo every 2 s, the PR every 60 s and also on `state.changed`, like the state sources (§18.4); transcripts are read incrementally.
  - `git.status` and `rexomp_tab.upstream` share one `git status --porcelain=v2 --branch` per worktree (deadline `timeouts.git_status_ms`), run again when the worktree's index or HEAD changes, else at most every 60 s; a failed status is not run again for 60 s, doubling up to 5 min until one succeeds, and the last good data stays on screen marked stale.
  - The Work pane watches its worktree and git dirs: changes to HEAD, the index, refs or a file `git check-ignore` does not ignore refresh both sources after 2 s of quiet, at most every 10 s, with a safety refresh every 5 min instead of every 10 s; without a watch they refresh every 10 s.
  - `git.commits` runs one `rev-parse HEAD <base>` per refresh, and runs `log`, `diff --shortstat` and `rev-list` only when HEAD or the base moved.

### 17.4 Rendering rules

These come from eclips (Spec §7.4, lesson 8) and are enforced in the shell's `Line` builder:

- display width through `unicode-width`;
- every line padded or cut to exactly the width, cut with `…`;
- control and ESC characters stripped from all external text (PR titles, transcripts, plugin strings);
- no emoji in data; Nerd Font icons only for chrome, with ASCII fallbacks when `ui.icons = false`;
- ratatui's diff renderer replaces eclips' one-`printf`-per-frame rule.

Theme: btop look, with rounded borders, dim chrome, four button designs with key caps (`[ui] button_style`: `two-tone`, `left-bar`, `outline` or `marker`, picked in onboarding's theme step; `ui.icons = false` puts the key letter in place of the icon), one-row compact buttons (`ui.button_compact`: `auto`, the default, when a bar's buttons do not fit on one line, and then every bar of the view, and when even its compact bar does not fit in its panel's height, that panel's buttons show as icons only (3 columns, the glyph alone), as they also do when one of its buttons is wider than the panel, `always` or `never`; a two-tone pill without its caps, a marker row between its `┃` side strokes, plain `icon key label` text separated by a dim ` · ` for the other designs), a color preset (`ui.color_theme`, default `btop`), one border color or a color per panel (`ui.panel_colors`), and a spinner. `marker` is a felt-tip doodle: as text, heavy uneven `━ ─ ╍` strokes with crossing `╋ ┿ ╂` corners above and below a streaky kind-colored fill, stable for a given button.

Image buttons (`ui.button_images`, default `true`): in a terminal that answers the kitty graphics query (Rex, Ghostty, kitty; not under tmux), the dashboard, the Work pane, the confirm dialog and onboarding draw `two-tone`, `left-bar` and `marker` buttons as images: `two-tone` as a neutral button with a kind-colored left block holding the icon, `left-bar` as a soft outline in the kind's color that glows on hover, `marker` as a hand-drawn doodle (translucent kind-colored scribble fill, wobbly overshooting outline, Marker Felt label) re-scribbled per state, denser on hover and pressed. Full size and compact alike, sized from the cell size the terminal reports and rendered at twice its pixels into the same cells. Each image is sent once, inline, and shown through kitty Unicode placeholders, so hover, press, focus and disabled only change which image the cells show, and clicks stay cell-based. `outline`, `ui.button_images = false`, other terminals and text renders (`rexomp dashboard render`, `dashboard demo`) keep text buttons; the screensaver works on a text-button copy of the screen.

### 17.5 Screensaver

- An optional `Overlay`, built only with the cargo feature `screensaver` (on in release builds) and enabled with `ui.screensaver.enabled` (default on, `idle_minutes = 10`).
- Self-contained, seeded RNG, 12 fps only while active. Pistache snapshots the buffer and eats letters; the first input is swallowed and restores the view.
- One scene per Rex tab: every idle rexomp pane of a tab plays the same scene and draws its own part of it. The scene is a pure function of `$STATE/screensaver/<window>/scene` (start time, seed, world size, and the box of the tab's rexomp panes), written by the first pane to go idle; there is no other state sync. Ticks follow the wall clock, so a pane that goes idle later replays from the start. Rex's chrome counts as 4 blind rows per pane, so a sprite crossing a border vanishes there. Letters eaten from a pane's screen burst as fireworks in that pane only; at the end of the feast Pistache walks to the middle and throws up about 100 letters into the pile he sleeps on.
- Each pane's background thread writes a heartbeat `$STATE/screensaver/<window>/<block>.peer` (normalized rect and time) every 1 s, and at once when the pane moves, and reads its peers'; it looks up its pane in Rex every 10 s. A heartbeat older than 2 s is ignored. Input in any pane writes `wake` there with the time, which every pane treats as its own input.
- With the screensaver off, panes start no heartbeat thread and write no heartbeat or wake file.

---

## 18. Customizable dashboard

The dashboard (master panes) and the Work pane (rexompTab band) are **user-editable and arbitrarily custom**. The user asks in natural language (`/rx-dashboard add my open PRs`) and an agent edits a declarative definition, which the live panes reload.

### 18.1 Invariants

1. **No recompilation, ever** (P11).
   - Everything `/rx-dashboard` produces is data: the definition file, plus runtime sources (command scripts, plugin sources), hot-reloaded.
   - The widget set in the binary is generic: tables, lists, meters, sparklines, text, logs, badges, with field formats, style rules and responsive layout.
   - A request the schema cannot express makes the agent say so and record a gap (§18.6). The agent never edits rexomp source; its write guard does not even allow it.
2. **No special cases in the renderer**. The eclips panels (active, done, claude, deploy) are default entries of the definition (§18.5). The renderer only knows widgets, sources, layout and actions.
3. **An invalid definition never breaks a running dashboard.**
   - The last valid effective definition stays in use.
   - The error appears as a corner badge `⚠ dashboard.toml:12: unknown widget "tabel"`, with the details in `rexomp dashboard check`.
   - When the installed rexomp is newer than the running pane (after a self-update, the file may use fields the old parser does not know), the badge reads `⚠ config needs rexomp v<installed>` instead. In the master view's Overview pane it comes with a `Restart` button (`u`) that runs `rexomp restart`; other panes show the plain text.
4. **Sources never block the render loop.**
   - Every source is fetched in the background with a timeout and cached (`$STATE/cache/sources/`). A cache file is rewritten only when its content changed, or 30 s after its last write, so at the next start a cached source can look stale until its first fetch returns.
   - Panels render the cache, with a `stale` marker after a failure or after 2 × `every`.
5. **Rendering rules from eclips stay** (§17.4): exact widths, no flicker (the diff renderer, drawing only on change), `unicode-width`, control characters stripped from all source data, btop look.
6. **P10 holds.** Definitions live in `$XDG_CONFIG_HOME/rexomp/`, never in the repo.

### 18.2 Files and merge

| Layer (later wins) | Path | Written by |
|---|---|---|
| Built-in default | embedded `default.toml` (§18.5) | rexomp release |
| Plugin fragments | `default_panels` of each **enabled** plugin (§16.3) | plugin |
| Global | `$XDG_CONFIG_HOME/rexomp/dashboard/dashboard.toml` | user or the dashboard agent |
| Per project | `$XDG_CONFIG_HOME/rexomp/dashboard/projects/<project>.toml` | user or the dashboard agent |
| User scripts | `$XDG_CONFIG_HOME/rexomp/sources/*` (any executable) | user or the dashboard agent |
| History | `$XDG_CONFIG_HOME/rexomp/dashboard/.history/<UTC-ts>-<file>` (last 50) | `rexomp dashboard apply` |

**Merge rules:**

- Panels and sources merge by id. A table sets or overrides keys.
- `remove = true` deletes an entry from lower layers.
- `views.<v>.layouts` replaces as a whole when present (layouts are hard to merge meaningfully).
- An array replaces the lower layers' array at its key, unless it holds the string `"..."`: each `"..."` stands for the lower layers' array (empty when there is none), in place. `buttons = ["...", { key = "t", … }]` keeps the inherited buttons and adds one after them; a table item whose `id` equals an inherited item's `id` is merged into that item field by field, in place (its keys overwrite, the others stay inherited), and is not added again: `buttons = ["...", { id = "create_pr", text = "/commit-push-pr" }]` changes only the text of the built-in Create PR button. A button it adds whose `key` an inherited button already uses is an error, located in the layer's file; a button whose `id` matches no inherited button is added, with a warning (same location) shown in the header badge. Built-in button ids: `whats_new`; `go_through`, `dismiss`; `open_editor`, `setup_editor`, `open_ticket`, `create_pr`, `address_review`, `review`, `rebase`, `reinit`, `wrap`, `delete`; `search`.

**Hot reload:**

- Dashboards watch these paths (fs notify) and receive `dashboard.changed` from the core.
- They parse and validate in a background task, then swap the effective definition atomically on the UI thread.
- A definition that fails to load makes the task run the installed `rexomp --version` once, for the `config needs rexomp v<installed>` badge; a valid one clears that badge.
- A burst of file events leads to one reload, 200 ms after the first event. Events during a reload lead to one more reload after it, never two at once. Sources whose period and command did not change keep their schedule; the others are fetched again at once.

**Versioning**: definition files carry `v` like config files (§12.3), replacing the old `version = 1` key. Non-embedded layers are migrated in memory at load; each interactive launch writes `dashboard.toml` and `projects/*.toml` back (old text kept as `.bak`), and `rexomp dashboard apply` migrates the text it writes.

### 18.3 Definition schema (sketch)

```toml
v = "1.4"                                     # rexomp version (major.minor) the file was written for

[views.master]                                # also: [views.rexomp_tab] (Work pane)
header = { left = " rexomp · {project}", right = "{source:sync_main|sync}  {now|time}  {source:rexomp_tabs.active|count} active · {source:rexomp_tabs.done_week|count} done" }   # drawn only in the whole view (rexomp_tab's Work pane, `dashboard render`)
panes = [["status", "usage"], "active", "done"]   # master only: the Rex panes of the master tab, top to bottom (§17.2)

# Responsive layouts: the first whose `when` holds is used. `when` is a tiny expression over width/height.
[[views.master.layouts]]
when = "width >= 130"
root = { row = [ { col = ["active", "done", "deploy"], size = "fill" },
                 { col = ["usage"], size = { pct = 38, min = 46, max = 64, fit = "width - need" } } ] }
[[views.master.layouts]]
when = "true"
root = { col = ["active", "done", "deploy", "usage"] }

# A panel = widget type + source + presentation + actions.
[panels.<id>]
title = "…"                                   # supports {meta.x} and {source:… } templates
# title may also be a list of styled parts like a view header's left/right; a part's style.by reads the panel source's meta
# a title part may take an action (`{ text = "PR #{meta.number}", action = { action = "open_url", target = "{meta.url}" } }`), bound to the panel source like keys: underlined, a click on it runs it; a view header or footer part takes none
# a title part with a button kind is drawn as a button of that kind instead of text: with a text (`{ text = "PR #{meta.number}", kind = "pr", action = { … } }`), a compact button labeled with the text; without (`{ kind = "new", action = { … } }`), an icon button; a section heading drops it
# a title part may take a `key` (`key = "p"`): shown on its button and bound to its action, like the panel's keys
widget = "table"                              # table | list | kv | meter | sparkline | text | log | badges
source = "builtin:rexomp_tabs.active"         # builtin:<id> | plugin:<plugin>/<id> | command:<id>
filter = "status == 'active'"                 # optional row filter (same expression language)
keep = "state != null"                        # rows always shown: the `/` filter and a section's row cap skip them
sort = [{ field = "created_at", order = "asc" }]
height = { min = 2, max = "rows", priority = 1 }   # height budget: priority decides who shrinks first; in a section, max = N caps its rows (… N more, scrolled by the selection)
number_rows = true                            # global 1–9 numbering across panels, in layout order
empty = "none"
hide_when = "empty" | "source_missing" | "never" | "<expr>"   # or an expression over the source (same language), e.g. "meta.number == null"
overflow = "… {hidden} more"
header = "…"                                  # optional sub-header line (template)
footer = "updated {fetched_at|ago} ago{stale| · stale}"
columns = [                                   # table/list only
  { field = "dot", format = "icon", style = { by = "status", map = { working = "green", idle = "blue", waiting = "yellow", wrapped = "dim" } } },
  { field = "name", style = "bold", flex = 1, max = "content", protect = 16 },   # protect: drop others before name < 16
  { field = "pr", format = "pr_state", min = 2, drop = 3 },
  { field = "age", format = "age", align = "right", width = 5 },
  { field = "model", format = "model", style = "dim", min = 5, drop = 1 },        # drop order: lower drops first
  { field = "activity", flex = 1, max = 40, hide_below = 12 },
]
keys = { c = { action = "refresh" } }         # panel-local keys
row_action = { action = "jump", target = "{row.rexomp_tab}" } # Enter / double-click on a row / its number key
# row_action may be a list of actions: a row gets the first one whose `when` holds, none when no `when` holds.
group_by = "group"                            # rows under a heading per value of this field
groups = ["open", "closed"]                   # their order
group_rule = true                             # the first group has no heading, the others a dim rule: `3 closed ───`
row_keys = "digits"                           # digits | <letter> (d: d1–d9, c: c1–c9) | none
row_icons = [{ key = "k", kind = "remove", action = "run", command = ["rexomp", "pane", "stop", "{term}"], when = "state == 'running'" }]   # clickable glyphs after a row's text, `when` over the row; keys while the row is focused; `label = "v{latest}"` (templated over the row) makes it a compact button instead
buttons_align = "right"                       # left (default) | right: the button bar's buttons flush right

# Command source: any executable printing JSON (§18.4).
[sources.<id>]
command = ["~/.config/rexomp/sources/my-prs.sh"]   # argv; no shell unless you write `sh -c`
cwd = "root"                                  # root | worktree | config
every = "2m"                                  # refresh period
timeout = "10s"                               # hard cap 60 s
env = ["GITHUB_TOKEN"]                        # allowlist; plus PATH HOME LANG
shape = "lines"                               # optional: a log tail; otherwise the output's form gives its shape
```

**Widget catalog** (fixed and generic; each takes its options from the panel):

| Widget | Data shape | Options |
|---|---|---|
| `table` | records | `columns`, `sort`, `filter`, numbering, row actions |
| `list` | records | one `line` template per item, `style` rules |
| `kv` | records (`key`, `value`) or `meta` | alignment, value formats |
| `meter` | meters (`label`, `pct`, `text?`, `resets_at?`; with `provider`, cards: `card?`, `account?`, `status?` = `ok`, `warning`, `error` or `unavailable`) | thresholds (`<50 green, <80 yellow, else red`), bar glyph, width rule `W−35`, eclips reset format |
| `sparkline` | records with a numeric field | `field`, `window`, min/max |
| `text` | text (markdown subset: headings, bold, lists, code spans) | wrap or clip |
| `log` | lines (streaming tail of a command or file) | `lines`, `follow`, regex `highlight` |
| `badges` | records (`label`, `state`) | style map |

- **Formats**: `age`, `ago`, `in` (time left until a ms timestamp), `time`, `date`, `pct`, `bytes`, `trunc:N`, `upper`, `lower`, `icon`, `pr_state`, `model` (strips the provider, `claude-` and the date), `#{}` patterns.
- **Styles**: theme tokens only (`green`, `dim`, `bold`, `warn`, …), never raw ANSI.
- **Expressions** (`when`, `filter`, `style.by`): a small sandboxed language with comparisons, `&&`, `||`, `in`, and field paths. Implemented with a tiny parser in `domain`; no scripting runtime in the renderer.

**Actions** (key, click or row; `confirm = true` asks in a modal; `quit = true`, on an action that runs something, quits the view once it succeeded, which closes its pane, and keeps it open with the error as a toast otherwise):

| Action | Effect |
|---|---|
| `refresh` | refetch the panel's source |
| `jump` | select a rexompTab or master tab (`session.select`) |
| `open_url` | `open` / `xdg-open` a templated URL |
| `run` | run a command; output as a toast, or in a service pane with `pane = true` (`zoom = true` opens that pane zoomed) |
| `send_to_master` | inbox message `kind: "plugin"` with templated text |
| `copy` | OSC 52 clipboard |
| `plugin:<name>/<action>` | invoke a plugin action (§16.3) |
| `edit_dashboard` | open the dashboard agent (`/rx-dashboard`) in its own tab (§18.6) |
| `dropdown` | opens a filterable list over the button's `source` (only `plugin:zed/tasks` for now); Enter or a click runs the selected item's `run` line in a service pane |
| `toggle_filter` | turns the `filter` of the `target` panel off or back on, in the dashboard only (not saved); the target may be a section of the panel holding the button or key. Each section of a `sections` panel that has a `filter` also shows an eye icon in its heading that does the same: crossed while the filter applies, open while it is off |
| `select` | nothing by itself: as a `row_action`, it lets the row be selected, for the buttons that act on it |
| `start_filter` | starts typing the `/` filter, as the `/` key does, keeping the text already typed; on a section, the button shows compact in its heading, and while the filter is typed or not empty it becomes a fixed-width field showing the text (with a cursor while typing); Esc clears the filter and brings the button back |

### 18.4 Sources

**Built-in sources** (computed in-process from state, cached by the core):

- `rexomp_tabs.active`, `rexomp_tabs.done_week` (fields: `slug name type title branch parent status dot pr pr_state result tab age model activity rexomp_tab created_at wrapped_at`). They order their rows themselves, by creation and last wrapped first, each child right after its parent with the parent's group (§7.7);
- `masters`, `inbox.pending`, `sync_main`;
- `system.stats` (one record, also in meta: `cpu`, `ram`, `ssd`, integer percents used; `ssd` is the disk holding the home directory);
- `master` (meta `block`: the master agent's block, set in the master view only; buttons send slash commands to it with `send_to_agent`);
- `usage.all` (meters every 10 min, rendered as responsive multi-column provider cards; `usage.claude`, Anthropic only and from omp only, is kept for compatibility; Spec §7.3). It asks, in parallel and without a model turn:
  - `omp usage --json`: every provider connected to omp. Not required once another CLI below gives a card;
  - only the CLIs the config uses, as the agent of a role or of an enabled subagent (`Context.agents`): Claude Code through the `/usage` prompt of `claude -p` (its structured `usage_report`, documented but experimental) and `claude auth status --json` for the account; Codex through a short-lived `codex app-server` (`account/rateLimits/read`, `account/read`); Antigravity through `agy usage --json`, only its `gemini-*` buckets (the limits of its Claude and GPT models are left out), whose remaining fractions become used percentages. One that is not installed is skipped;
  - **merge**: the direct answer replaces omp's report of the same provider and email (case-insensitive; when an email is missing, only if omp has a single report of that provider). Another account keeps its card. Without a direct answer, omp's report shows, else one item with the status `unavailable` and no figure; a login without a quota, such as an API key, has no card. Antigravity's card is never merged with omp's Google one, which counts another allowance. Order: Claude, Codex, Antigravity, then omp's others;
- `prs` (cached gh by branch: number, state, draft, review decision, CI checks; refreshed by a detached `rexomp _pr-refresh`, one at a time through `locks/pr-refresh.lock`, in one GitHub query for the tabs' branches without a PR yet or with an open one; merged or closed PRs and wrapped tabs without a PR are never asked again);
- `memory.index`, `memory.open_questions`, `memory.recent` (files changed in the last 7 days);
- `rex.panes`;
- rexompTab view: `rexomp_tab.task` (meta `init_failed`: the worktree's init script exited non-zero; `in_place`: the tab runs in the main checkout, §7.9; `review_kind`: the Review button's kind, `review` when `dinoculus` is on `PATH`, else `editor_kind`, the editor `rexomp review` falls back to), `rexomp_tab.children` (fields: `slug name branch pr pr_state status dot report tab rexomp_tab created_at`; one row per child, active or wrapped this week; `report` is the newest report in the tab's inbox), `rexomp_tab.pr` (records with fields `status tone icon author place file text at url fix` and meta `checked number url title state summary checks checks_title badge threads comments review_message feedbacks_open feedbacks_total feedbacks_plural` (`checked` stays `false` until `_pr-refresh` has looked the branch up; without a PR only `checked` and `badge` = `no PR`; `feedbacks_plural` is true unless `feedbacks_total` is 1), where `threads` and `review_message` cover open and blocking threads only; status is open|answered|resolved|outdated|blocking; icon is ● ↩ ✓ ◌ ✖ respectively; tone equals status, except blocking for a blocking thread whose last comment is by the viewer (status answered); rows are ordered and counted by tone; author is `@login`; place is `path:line` or `path` or empty for a review row; file is absolute `<worktree>/<path>:<line>` or `<worktree>/<path>` or null; text is last comment body whitespace-collapsed; at is ms of last comment's createdAt; url is thread first comment or review url; fix is one-line Fix message; the PR comes from the shared PR cache (`cache/pr.json`, no `gh pr view`), and its review feedbacks are fetched again only when the PR's number or `updatedAt` changed), `agent.todo`, `git.status`, `git.commits`, `rexomp_tab.links`, `tasks.zed`;
- `scripts.deploy` (records plus `meta`, the eclips deploy contract, from the `scripts` plugin);
- `setup.new` (config keys and built-in templates new since the last version the user went through, §19; records `group` = `Settings`|`Templates`|`Upgraded templates`, `name`, `since`, `description` (the schema description for a setting; for an upgraded template, that it was merged into your panel and `rexomp dashboard undo` restores the previous one); meta `seen`, `settings`, `templates` (the two counts)).
- `agent.subagents` (the panel of subagents, §14.10: the subs and native subagents of the agent the pane is anchored to, with fields `kind` (`sub` or `native`) `group` (`open` or `closed`) `title` (the name without one) `definition` (the name of a sub that has a title) `via id name agent symbol state asks model effort tokens cost shown running since seconds`; meta `running`, `blocked`). `dashboard schema` and `dashboard sources` name it only when `ui.subagent_view` resolves to the panel;
- `triggers` (the `rexomp trigger list` listing, §16.9: a record per trigger with `id`, `source`, `action`, `every`, `file`, `last_run` (ms, null if never run), `next_run` (ms, `last_run` + `every`, null if never run), `error` (the last error), `seen` (null if not seeded) and `fired` (events posted this session), then a record per file that does not load with `id`, `file` and `error`).

**Command source protocol**: the executable prints one JSON document on stdout. stderr is logged. Exit ≠ 0 or invalid JSON → `stale`.

```json
{ "items": [ { "any": "field", "url": "https://…" } ],
  "meta":  { "free": "values for templates" } }
```

- A bare JSON array means items. `{"text": "…"}` means text. With `shape = "lines"`, the command streams lines and the core keeps the last N.
- Sources receive `REXOMP_PROJECT`, `REXOMP_ROOT_PATH` and `REXOMP_SOURCE_PARAMS` (JSON).
- **Execution**: in the core scheduler, at most 4 concurrent, with `timeout` and `every`. Without the core, each dashboard runs its visible sources itself in background tasks with the same limits (P1).
- **Built-in refresh** (`every`), when the dashboard computes them: `agent.subagents` on events only (`state.changed`, at most every 250 ms in its panel, and changes in `views/`); `prs` and `rexomp_tab.pr` 60 s; `rexomp_tabs.active`, `rexomp_tabs.done_week`, `agent.todo` and `core.health` 2 s; `git.status` and `rexomp_tab.upstream` 300 s while the worktree watch is active; every other built-in 10 s, including `git.status` and `rexomp_tab.upstream` without a watch, `git.commits`, `rexomp_tabs.worktrees` and `system.stats`.
  - The worktree diff stats of `rexomp_tabs.worktrees` are recomputed when HEAD or the base moves, or after 60 s, so uncommitted edits can take up to 60 s to show.
  - On `state.changed`, the dashboard refetches its state sources at once (`agent.subagents`, `rexomp_tabs.active`, `rexomp_tabs.worktrees`, `rexomp_tabs.done_week`, `masters`, `triggers`, `rexomp_tab.task`, `rexomp_tab.tasks`, `rexomp_tab.children`, `rexomp_tab.pr`, `memory.index`, `memory.open_questions`, `memory.recent`, `core.health`); the timers are the fallback. `rexomp_tab.pr` is in the list because a tab getting a new PR changes the state.
  - A refetch for a source the view does not show is ignored; the source is fetched when it appears. A burst of `state.changed` refetches at once, then at most every 2 s, its last change included: at 10 events per second, a dashboard measured 27 % CPU without this spacing and 2.6 % with it (debug build); a source asked again while it is fetched is fetched once more after.
  - The state sources share one state-only overlay read (§12.5), kept 1 s and reused while the state files are unchanged. The core's agent status is kept 1 s and shared too.

### 18.5 Default definition (embedded, eclips parity)

Each built-in panel also has an entry in `BUILTIN_PANELS` (`crates/rexomp-tui/src/templates.rs`) with its `since`, `revision` and change notes, used by the post-update upgrade (§18.6).

```toml
[views.master]
panes = [["status", "version", "whats_new", "deploy", "usage"], "active", "done"]
[[views.master.layouts]]
when = "width >= 130"
root = { row = [ { col = ["status", "version", "active", "whats_new", "done", "deploy"], size = "fill" },
                 { col = ["usage"], size = { pct = 38, min = 46, max = 64, fit = "width - need" } } ] }
[[views.master.layouts]]
when = "true"
root = { col = ["status", "version", "active", "whats_new", "done", "deploy", "usage"] }
# panels.status: a one-row table over builtin:core.health (online, pending, banner, held, version, latest, restart_waiting; also in meta): " {project}", then the banner, "N pending · i deliver" while pings are held, "N active" and CPU, RAM and SSD from builtin:system.stats, right-aligned
# panels.version: builtin:core.health, "Rexomp: v{version}", or "New rexomp version: v{version} → " and a row_icons button "v{latest}" (rexomp restart) when latest != null (latest: the newest of the update check and the core's version, if newer than the pane); while restart_waiting != null, "Restarting: waiting for {restart_waiting} rexomps to finish " and a "Restart anyway" button (rexomp restart --now) instead
# panels.whats_new: builtin:setup.new, hide_when = "!meta.settings && !meta.templates", one `buttons` line "What's new · N settings · N templates", key f (whats-new --pane), §19
# views.whats_new: panel whats_new_full (builtin:setup.new, the full table, height.fill) centered in a row between two empty fill columns, size = 200 (its max width); keys o (onboard --pane --new) and x (onboard --dismiss), both quit = true; q quits

[panels.active]
title = "¹ active"
widget = "table"
source = "builtin:rexomp_tabs.active"
number_rows = true
row_keys = "digits"
row_action = { action = "jump", target = "{row.rexomp_tab}" }
height = { min = 1, max = "rows", priority = 3 }
columns = [
  { field = "dot", format = "icon", style = { by = "dot" } },
  { field = "name", style = "bold", flex = 1, max = "content", protect = 16, min = 6 },
  { field = "pr", format = "pr_state", min = 2 },
  { field = "tab", width = 6, style = { by = "tab", map = { closed = "dim" } }, drop = 2 },
  { field = "age", format = "age", width = 5, align = "right" },
  { field = "model", format = "model", style = "dim", min = 5, drop = 1 },
  { field = "activity", flex = 1, max = 40, hide_below = 12 },
]

[panels.done]
title = "² done · this week"
widget = "table"
source = "builtin:rexomp_tabs.done_week"
number_rows = true
row_keys = "digits"
row_action = { action = "jump", target = "{row.rexomp_tab}" }
height = { min = 1, max = "rows", priority = 2 }
columns = [
  { field = "dot", format = "icon", style = "dim" },
  { field = "name", style = "bold", flex = 1, max = "content", protect = 16, min = 6 },
  { field = "pr", format = "pr_state", min = 2 },
  { field = "result", min = 6, style = { by = "result", map = { success = "green", cancelled = "yellow", error = "red" } } },
  { field = "age", format = "age", width = 5, align = "right" },
  { field = "model", format = "model", style = "dim", min = 5, drop = 1 },
]

[panels.deploy]
title = "⁴ next deploy"
widget = "table"
source = "builtin:scripts.deploy"
hide_when = "source_missing"                  # no deploy.sh → no panel
header = "prod {meta.prod_sha} · deployed {meta.deployed_at|age} ago · {meta.base} +{meta.ahead}"
height = { min = 4, max = "rows+2", priority = 1 }
columns = [ { field = "ci", format = "icon" }, { field = "pr", format = "#{}" }, { field = "title", flex = 1 } ]
row_keys = "d"
row_action = { action = "plugin:scripts/deploy_done", target = "{row.todo_id}" }
keys = { p = { action = "refresh" } }
footer = "updated {fetched_at|ago} ago{stale| · stale} · p refresh · d1-d9 done"

[panels.usage]
title = "³ usage"
widget = "meter"
source = "builtin:usage.all"
hide_when = "source_missing"
keys = { c = { action = "refresh" } }
footer = "{refreshing|↻ refreshing…|updated {fetched_at|ago} ago}{stale| · stale} · c refresh"

[views.rexomp_tab]                            # Work pane: same mechanism, rexomp's content
[[views.rexomp_tab.layouts]]
when = "true"
root = { col = ["task", "todo", "commits", "status", "tasks"] }
# panels.task / todo / commits / status / tasks: builtin:rexomp_tab.task, agent.todo, git.commits, git.status, tasks.zed
# panels.children: builtin:rexomp_tab.children, row_keys = "c", hide_when = "empty", jump guarded by tab != 'closed' (§7.7)
# panels.pr_feedbacks: builtin:rexomp_tab.pr records, parts title "PR #N · state · checks ⏳ 3/7 · N feedback(s), N open" (checks part from meta.checks_title, hidden when null) (plural via meta.feedbacks_plural; "PR #N" opens meta.url on click), key p (open_url meta.url), hide_when = "meta.number == null", empty = "", button w (Wrap, when meta.state == 'merged'), row_icons g (browser), f (Fix → send_to_agent)
```

### 18.6 `/rx-dashboard` flow

**Entry points:**

- `/rx-dashboard <request>` in a master. It is an md command in the launch package that runs one bash call, `rexomp dashboard edit --stdin` with the request in a quoted heredoc.
- `rexomp dashboard edit [request]` from any shell.
- The dashboard's `edit_dashboard` action (key `e`).

**Steps:**

1. `dashboard edit` opens, **asynchronously**, a new Rex tab at the end of the caller's session, focused, labelled `Dashboard agent: <request…>`. It runs `rexomp _run-agent dashboard <request-file>` on the main checkout and returns at once, so the master keeps working (P1). It has no worktree, Work pane or dashboard; rexomp only records it to reopen it after a restart of Rex (§9.1). The agent's subagents and services open inside that tab (`REXOMP_ANCHOR_BLOCK` is its own pane), and the tab stays open when the master's omp quits.
2. The tab runs omp with role `dashboard`:
   - model `@rexomp-dashboard`, else omp's default model;
   - ask-like config (yolo approvals);
   - prompt `dashboard.md`.
   The prompt contains:
   - the effective definition (with each panel's layer of origin);
   - `rexomp dashboard schema` (a text catalog of the definition keys, widgets, formats, styles, actions and built-in sources);
   - `rexomp dashboard sources` (every source with one cached sample row);
   - the staged files, the built-in default and a worked example.
3. **Write scope** (extension guard, §14.4): only `$XDG_CONFIG_HOME/rexomp/dashboard/.staging/**` and `$XDG_CONFIG_HOME/rexomp/sources/**`. The repo, rexomp's source, memory and other config are blocked.
   - Limitation: like eclips' ask guard, it covers file tools, not arbitrary bash; see OQ-18.
4. The agent edits a staging copy (`dashboard edit` seeds it from the current files) and runs **`rexomp dashboard check`**:
   - schema validation with line-precise errors;
   - **dry run of every command source** (timeout, JSON shape);
   - a render of the result at 80, 130 and 200 columns to text, which the agent can read to check its work.
5. **Preview**: `rexomp dashboard show [--view master|rexomp_tab] [--slug s]`. The agent runs it once a staged change is worth seeing, and whenever the user asks.
   - It opens a pane of kind `band` on the agent's right, inside the agent's tab (key `preview-<agent block>`, label `Preview: dashboard` or `Preview: Work pane of <slug>`). The pane runs `rexomp dashboard run --view <v> --staging [--slug s]`.
   - `--view master` (default) draws the whole master view in one pane: its layouts and header, not the `panes` split. `--view rexomp_tab` draws the Work pane of `--slug`, else of `REXOMP_SLUG`, else of the newest rexompTab not wrapped.
   - `dashboard run --staging` loads `.staging/` while it exists, else the live files, and chooses again at every reload. The watcher on the config dir reloads it on every write. An invalid staged definition keeps the last valid one with the ⚠ badge.
   - Running `show` again closes the previous preview and opens the new one. The preview stays after `apply`.
   - Known limits: buttons that send to the anchor agent (Ask, for example) go to the dashboard agent, which is the preview's anchor. `.staging/` is never removed, `apply` included, so after `apply` the preview keeps showing the staged copy: identical to the live files right after apply, but a later manual edit of the live files is not shown.
6. `rexomp dashboard apply`:
   - refuses unless `check` passes;
   - snapshots the live files into `.history/`;
   - writes the staged files into place atomically (the staged copy stays);
   - live dashboards hot-reload (§18.2).
7. The agent reports the diff in one or two lines. The tab stays open for follow-ups ("smaller", "move it left") until the user closes it.
8. `rexomp dashboard undo` restores the previous version of the most recently changed file, and re-seeds staging from it; `rexomp dashboard history` lists versions; `rexomp dashboard diff` shows the last change.
9. **Not expressible?** The agent answers `not possible with the current widgets: <gap>` and runs `rexomp dashboard gap '<text>'`, which appends to `$XDG_CONFIG_HOME/rexomp/dashboard/gaps.md` for the user to turn into a feature request. It never edits rexomp.

**Built-in templates:** ready-made panel fragments embedded in the binary, never part of the effective definition. `rexomp dashboard templates` lists them, `rexomp dashboard templates <name>` prints a fragment, and `rexomp dashboard preview <name> [--width N] [--height N]` renders it with the real renderer on embedded sample data. The agent copies a picked fragment into the staged `dashboard.toml`, adapts user values, adds its panel ids to the layouts and to `panes` (`actions` and `triggers` join its first Overview group), then runs `check` and `apply`. Templates: `actions` (a buttons bar for the top of the master view: Settings runs `rexomp onboard --pane --step settings --zoom`, the onboarding pane on its settings step, zoomed to fill its Rex window, Ask sends `/rx-ask` to the master agent, Edit dashboards (`e`) opens the dashboard agent (`edit_dashboard`)), `issues` (a `sections` widget fed by the `issues` plugin: `issues_stories` and `issues_feedback` over `plugin:issues/notion.stories` and `notion.feedback`, one per Notion source, `issues_github` titled `GitHub · <repo>` over `plugin:issues/github`, and `issues_reviews` over `plugin:issues/reviews`; each sub-panel has `hide_when = "meta.off"`, so an unconfigured source is hidden; every row ends with how many days the item has been open (the record's `days`, from Notion's `created_time` or gh's `createdAt`), muted and right-aligned as `Nd`; a row opens its URL, and the generic Create tab `w` asks the master to spawn a rexompTab on the ticket, branch `<type>/<id>-<slug>` with the link in the brief, or to review the pull request for a review row, and on review rows only (`when = "pr != null"`) Review `v` runs `rexomp review <url>`), `triggers` (over `builtin:triggers`: a row per trigger with `id → action`, its error in the error style, a live `next in` countdown, the events fired this session, and the files that do not load; without triggers, a line on what they do and how to add one), and `worktrees` (revision 2: no `sort`, since the source orders the rows; a child's branch is drawn as `  ↳ <branch>`; a row without a tab offers Respawn, `rexomp respawn <slug>`, instead of Open tab on the same key `t`; revision 3: a branch with a PR shows the PR icon and number after it, colored by the PR state (open green, merged magenta, closed red)).

**Template and panel upgrades:** built-in templates and panels each have a `revision`, bumped whenever their TOML (the template fragment, or the panel in `default.toml`) changes. Each revision carries one-line change notes (a `changes` field, `&[(u32, &str)]` in `crates/rexomp-tui/src/templates.rs`), given to the upgrade agent so customized copies get the new features ported. Installing a template records it in the global `dashboard.toml` root table `[templates]` (for example, `issues = 1`); the upgrade records built-in panels it added or upgraded in `[builtins]` (for example, `version = 1`). Neither table has any effect on the effective definition. A template is installed when all its panel ids exist in the effective definition; it is outdated when its recorded revision (missing = 0) is below the built-in one.

**Missing panels** (master view only): when a user customizes their master view (setting `views.master.panes` or `views.master.layouts` in a user layer), built-in panels of the default master view whose `since` is newer than 1.0.0-rc.1 are automatically added to panes and all layouts if they are absent from both and unrecorded in `[builtins]`. The agent then records it in `[builtins]`, so removing it later sticks.

**Customized panels**: when a user layer defines `[panels.<id>]` for a built-in panel id, the panel is outdated when its `[builtins]` record (missing = 1) is below the built-in revision.

At master launch, any outdated template or panel opens the dashboard agent in its own tab, unfocused (label `Dashboard agent: ⬆️ rexomp <from> → <version> · dashboard update`, a master notice names both templates and panels), with a generated request. For each one, the agent ports the new features by applying each change note with revision > recorded, keeping user customizations. It also updates custom command sources in `~/.config/rexomp/sources/` that need adaptation (the agent ports notes there or reports `upgrade-failed` if unable). After porting, it sets `[templates] <name> = <revision>` and `[builtins] <id> = <revision>`, then `check` and `apply` (the previous file stays in `.history/`, `undo` restores it). The tab carries `REXOMP_CLOSE_ON_APPLY`: it closes itself once `apply` succeeds with every template and panel upgraded, and stays open otherwise. It never asks the user. A template or panel it cannot upgrade is not applied: the agent runs the hidden `rexomp dashboard upgrade-failed <name> '<reason>'`, which posts one inbox item to the master; the old version stays and the next launch retries. A failure to open the tab prints one warning and the launch continues.

Manual editing is first-class too: users may edit `dashboard.toml` directly. The same validation guards the live view (§18.1 invariant 3).

### 18.7 Example: request → diff

Request: `/rx-dashboard add my open PRs across all repos, and move claude to the left under done`

The agent writes `~/.config/rexomp/sources/my-prs.sh`:

```sh
#!/bin/sh
exec gh search prs --author @me --state open --limit 20 \
  --json number,title,repository,url,updatedAt,isDraft \
  | jq '[.[] | {pr: .number, repo: .repository.nameWithOwner, title, url, draft: .isDraft, updated: .updatedAt}]'
```

and the diff applied to `dashboard.toml`:

```diff
@@ global dashboard.toml @@
+[sources.my_prs]
+command = ["~/.config/rexomp/sources/my-prs.sh"]
+every = "5m"
+timeout = "15s"
+
+[panels.my_prs]
+title = "⁵ my open PRs"
+widget = "table"
+source = "command:my_prs"
+sort = [{ field = "updated", order = "desc" }]
+height = { min = 2, max = 8, priority = 1 }
+row_action = { action = "open_url", target = "{row.url}" }
+columns = [
+  { field = "repo", style = "dim", max = 24, drop = 1 },
+  { field = "pr", format = "#{}", min = 4 },
+  { field = "title", flex = 1 },
+  { field = "draft", format = "icon", icons = { true = "◌", false = "" } },
+  { field = "updated", format = "ago", width = 4, align = "right" },
+]
+
 [[views.master.layouts]]
 when = "width >= 130"
-root = { row = [ { col = ["active", "done", "deploy"], size = "fill" },
-                 { col = ["usage"], size = { pct = 38, min = 46, max = 64, fit = "width - need" } } ] }
+root = { row = [ { col = ["active", "done", "usage", "deploy"], size = "fill" },
+                 { col = ["my_prs"], size = { pct = 38, min = 46, max = 64 } } ] }
 [[views.master.layouts]]
 when = "true"
-root = { col = ["active", "done", "deploy", "usage"] }
+root = { col = ["active", "done", "usage", "my_prs", "deploy"] }
```

`check` dry-runs `my-prs.sh`, validates its rows against the `table` columns and renders the result at three widths. `apply` swaps the file, and the dashboard reloads. The first fetch completes in the background while the panel shows `…`.

This diff assumes the global file already overrides the layouts. If it does not, the agent first copies the default layouts into it, because layouts replace as a whole (§18.2). `check` prints that as a note.

---

## 19. Onboarding

1. **First run**: when `$XDG_CONFIG_HOME/rexomp/setup.toml` has no `seen`, the master opens directly on defaults (built-in dashboard, no templates installed), shows one display-only line offering onboarding (`REXOMP_NOTICES`), and records `seen` as the current version, so the line shows once. Onboarding is never forced: `rexomp onboard [--pane]` runs the TUI. In it, `s` skips everything and records `seen`, `q`/Esc means later (finished steps are kept, the next `rexomp onboard` resumes at the first unfinished step). rexomp works with defaults, and missing optional settings never block launch.
2. **Detect before asking** (`rexomp setup detect --json`):
   - omp model roles (`omp config get modelRoles`);
   - the editor (`$VISUAL`/`$EDITOR`, `zed` on PATH);
   - Zed `.zed/tasks.json`, Zed's user `tasks.json` (`$XDG_CONFIG_HOME/zed/tasks.json`, suggested for `worktree.tasks.zed_tasks`) and the worktree directory;
   - the default branch;
   - `gh auth status`.
3. **Steps**, in order (step names are these exact strings):
   - `settings`: the scalar config keys (kinds Str, Bool, Enum; Int, lists, tables and plugins are left to `/rx-config`). Bool toggles, Enum cycles its values, Str is typed inline. Each change is written at once through the `rexomp config set` path (global scope, validated, with history). A dim line under the list shows the selected key's schema description, and its values for an Enum. The step opens in simple mode, listing only the keys the schema flags `simple` (every Bool and Enum key, plus `user.name` and `user.language`; Bool plugin settings too); `a` toggles advanced mode, which lists every key. Three buttons sit at the left of the bottom button row: `c` Open config opens the global config file in the editor (`editor.command`), creating it empty when missing; `d` Open defaults writes a read-only `defaults.toml` in the project's state dir, regenerated each time from the schema and the built-in defaults (`v`, then each table with every key under its description, a key without a default commented out), and opens it the same way; `i` opens the setup agent (as `rexomp setup` does) stacked with the master, labelled `Heeey, it's <year>, forms are so <year - 1>: Configure with an Agent`, or `It's <year>, forms are so <year - 1>: Configure with an Agent` when that does not fit before Continue, else `Configure with an Agent`.
   - `templates`: the built-in dashboard templates, with an instant live preview of the highlighted one by the real renderer. The picked fragments are written through the dashboard staging, `check` and `apply` path with history (§18.6), in the background: leaving the step shows the next one at once while the footer shows a Pistache spinner, and the result lands in the status line; the step counts as done only when the apply succeeds, and finishing or quitting waits for it. A template whose command sources fail their dry run is left staged and handed to the dashboard agent to fill the user values; that tab closes itself once `apply` succeeds and stays open otherwise.
   - `theme`: `ui.color_theme` (one of the ten color presets, default `btop`), `ui.button_style` (`two-tone`, `left-bar`, `outline` or `marker`, default `two-tone`) and `ui.button_images` (`image` or `text`, default `image`), as three radio lists under dim `Colors`, `Buttons` and `Buttons as` headings. The `›` cursor (arrows) previews the option under it live, on the whole onboarding and beside it on a dashboard preview on sample data, without checking it; a group the cursor is not in previews its checked option, and the mouse pointer alone changes nothing. Space, Enter or a click on a row checks it. The button reads `Save and finish` on this last step; it saves the three checked keys, and leaving the step shows the checked options again, while `q` or `s` restores the saved color theme. Without kitty graphics, buttons stay text whatever `Buttons as` says. The settings step leaves these keys to this step.
4. **Progress** in `$XDG_CONFIG_HOME/rexomp/setup.toml`:

   ```toml
   seen = "1.0.0-rc.1"      # last version gone through (finished or skipped); absent = first run
   done = ["settings"]      # steps finished in the run in progress; cleared when seen is written
   ```

5. **After an update**, onboarding never blocks. Every config key and built-in template carries a `since` version; the new features are those with `since` > `seen` and <= the running version (semver), so skipping several versions shows all of them. The master dashboard shows the `whats_new` panel (source `builtin:setup.new`, `hide_when = "!meta.settings && !meta.templates"`, so upgraded templates alone do not show it) right under `active`: one line, `What's new · N settings · N templates`. `f` runs `rexomp whats-new --pane`, which opens the `whats_new` view full screen (an onboarding-kind pane beside the master, zoomed), listing them centered under three headings, Settings, Templates and Upgraded templates (installed templates whose recorded revision rose at a `dashboard apply`, §18.6; a fresh install is not an upgrade; recorded in `setup.toml` as `upgraded = [...]`, cleared when `seen` is written). There `o` opens the onboarding in an onboarding-kind pane beside the master (§13.2) with every setting and template, the new ones first with a `new` tag; `x` dismisses; both close the what's new pane, `q` closes it alone. The line stays until done or dismissed.
6. **CLI**: `rexomp onboard` (TUI in the current pane, full run, resumes), `rexomp onboard --new` (every step again, the features new since `seen` first and tagged `new`, without recording progress), `rexomp onboard --dismiss` (writes `seen` = current version, prints one line), `rexomp onboard --pane [--new]` (opens the TUI in an onboarding-kind pane beside the master and returns at once), `--step settings|templates|theme` (opens on that step, even when it is done; forwarded by `--pane`), `--zoom` (only with `--pane`: zooms the pane to fill its Rex window with `rex zoom --on`, display-only, the layout is unchanged).
7. **Agent-driven changes** stay available after onboarding:
   - `/rx-config [request]` opens the setup agent, which detects first, proposes, and applies changes only through `rexomp config set|unset|undo` and `rexomp project script set|rm|test` (validated, with history). Apart from the onboarding's Open config button, users never edit config or project scripts by hand. Plugin `SetupStep`s will feed the same detection.
   - Any role may also read and change settings on the user's request with the `rx-config` skill, through the same CLI (file tools cannot write rexomp's config dir). It replaces rexomp 0.x's `rexomp-config` skill.
   - The setup agent offers the built-in dashboard templates (list, preview, pick) and hands the picked ones to `rexomp dashboard edit`, which writes them through staging, `check` and `apply` (§18.6).
8. **The core asks only what it needs**: user name and language (defaults "the user" and "English").
9. **Plugins contribute their own steps** through `SetupStep` (§16.3). Notion's agent-driven setup lives in the Notion plugin.
10. Setup never writes secrets into repo files. Tokens go into env-referenced config or the OS keychain **[INFERENCE: keychain support to be decided with the Notion plugin]**.

---

## 20. Testing, CI, release, platforms

### 20.1 Testing

All unit tests are fast: no sleeps, a `Clock` trait, no real subprocesses.

| Layer | What | How |
|---|---|---|
| `domain` | reducer, layout planner, spawn and wrap state machines (including resume after each step), naming (slug, type, title, sentenceCase), activity fallback, width helpers, deploy JSON → records, dashboard expression language | plain unit tests; `proptest` for layout invariants (§13.6) |
| `store` / `memory` | atomic writes, journal replay, intents drain, migrations N→N+1 with fixtures, 3-way merge and conflicts | tempdir fixtures |
| ports | porcelain-v2 parsing, `rex` JSON fixtures (captured from the real Rex), gh JSON | fixture files; `FakeRex`, `FakeGit`, `FakeGh` |
| `core` | inbox exactly-once (two fake masters, crash between claim and send), two cores racing on the lock, plugin timeout, crash and circuit breaker, hook guarantees (§16.4) | in-process with fakes and a scripted fake plugin |
| `pty` | signal defaults (child sees SIGINT), SIGWINCH propagation, exit codes 129 and 143, owner death → HUP | real pty, with `sh -c` children; runs in about 1 s |
| `tui` | the default definition at 80, 129, 130 and 200 columns (eclips parity); narrow and wide; overflow; stale and offline headers; every widget type; definition merge and `remove`; an invalid definition keeps the last good one and shows the badge; the §18.7 example | rendered to text and asserted |
| extension | type check, plus unit tests of `writeTargets`, `insideRoot`, the rewrite and `sentenceCase` | `bun build --target=bun`, `bun test` |
| Claude Code mod (`claude-mod/`) | manifest and hooks validation, plus tests that fire events at the mod with stubbed answers | `claude plugin validate claude-mod` from the repo root, `claude plugin test` from `claude-mod/`; both need Claude Code installed, but no session, sign-in or model |

### 20.2 CI

CI is a GitHub Actions workflow run by hand only (`workflow_dispatch`, see [`ci-manual-only.md`](../.agents/memory/decisions/tech/ci-manual-only.md)), on `macos-latest` (arm64) and `ubuntu-latest`; the same checks run locally before merging:

- `cargo fmt --check`;
- `cargo clippy --workspace --all-targets -- -D warnings`;
- `cargo test --workspace` (including the dependency-rule test);
- `bun build` and `bun test` for `omp-extension/`;
- `cargo deny` (licenses: LGPL-3.0-compatible).

### 20.3 Release and self-update

- Keep cargo-dist and the shell installer: same targets, `install-path = CARGO_HOME`. The installer writes its receipt to `$XDG_CONFIG_HOME/rexomp/rexomp-receipt.json`; self-update needs it. User guide: [`updates.md`](updates.md).
- **Policy** (pure, `rexomp_domain::update`, behind the `Updater` port; only the bin wires axoupdater):
  - **Never blocks (P1).** No network at launch. An interactive `rexomp`, `rexomp master` or `rexomp resume` launch (TTY on stdin, no `REXOMP_ROLE`) reads the receipt (a local file), then starts a detached `rexomp update --background` and goes on, at most once every 24 h: the time of the last started check is in `$XDG_STATE_HOME/rexomp/updates/last-check`. A check that failed to start does not count, and a clock set backwards does not stop checks. One runs at a time: it holds `$XDG_STATE_HOME/rexomp/updates/update.lock` (flock) for its whole run, a launch skips while it is held, and a second child that loses the race leaves at once. The child logs to `updates/update.log`, gives up after 5 min and always exits 0. Agent-invoked commands (`spawn`, `wrap`, `memory`, `term`, …) never check.
  - **The new version runs from the next launch.** At the next handshake (the next master launch, `rexomp core status` or `rexomp doctor`; never `intents.kick`), a newer client stops a running core of an older protocol major or an older build version, starts the new core, which migrates the state, and goes on with it once it answers; an old core that does not stop keeps serving (§12.7). Launch packages are version-hashed dirs, so a live omp keeps its own copy.
  - **Channel.** A pre-release (`-rc.N`) follows pre-releases (`LatestMaybePrerelease`: rc.2, rc.3, then 1.0.0); a release follows releases only (`Latest`). A candidate installs only when it is newer than the running version: never a downgrade or a reinstall.
  - **Receipt.** None (a cargo or dev install): no auto-update, and `rexomp update` explains and prints the installer line. A receipt for another copy: one warning (stderr, or the master's notice), never an update. A Homebrew binary (its canonical path contains `/Cellar/rexomp/`): no auto-update and no warning, `rexomp update` points to `brew upgrade poyoman39/tap/rexomp`. A reinstall line names a pre-release's own tag (`/releases/download/v<version>/`), since GitHub's `latest` never points at a pre-release.
  - **Opt-out.** `update.auto = false` (config, `/rx-config`, since 1.0.0-rc.2) or `REXOMP_NO_UPDATE=1`.
  - `rexomp update` runs the same policy in the foreground, with the installer's output; after an install it runs the installed binary's `--version`.
  - `rexomp restart` runs it detached, then restarts the core, the masters and the active rexompTabs so the new version runs now, after the working agents finish (`--now`: at once; §9).
- **rexomp 0.x migration.** 0.16's updater installs 1.0. 0.x state (`~/.local/state/rexomp/last-version`, `seen/`, `preview/`) is never written, and its `config.toml` tables are ignored, never rewritten.
- **What's new** is §19's: the `whats_new` line opens the full-screen what's new view listing the settings and templates new since `seen`, `o` goes through them, `x` dismisses; a migrated 0.x user gets the same first-launch notice as a fresh install. On top of it, never blocking: the master shows a dim display-only line at start while something is new (`REXOMP_NOTICES`, excluded from context, never a turn), `rexomp whats-new` prints the list in a terminal and marks nothing, and `rexomp whats-new --pane` opens the view.
- axoupdater costs +5.4 MB and about +14 s of build (OQ-8, closed: kept; a curl adapter behind the `Updater` port is the fallback).

### 20.4 Platforms

- **macOS arm64 first**; x86_64 builds still ship.
- **Linux**:
  - `pidfd` instead of kqueue for the owner watch;
  - `xdg-open` instead of `open`;
  - `inotify` through `notify`;
  - `SO_PEERCRED`;
  - socket paths have no 104-byte limit (Linux allows 108).
- Rex on Linux: same CLI **[INFERENCE: not tested by the authors]**.

---

## 21. Migration plan and parity checklist

This section is history: the migration plan as it was followed up to 1.0 and the first 1.x releases. It is kept for the parity checklist and is no longer updated.

### 21.1 Strategy

- The new crates landed in the same repo as a workspace beside the 0.x `src/`, which phase 8a replaced with the 1.0 CLI.
- Each phase was one or a few reviewable PRs to `Poyoman39/rexomp`, and 0.x releases kept shipping from the old `src/` until 1.0.0-rc.1.
- Memory decisions in `.agents/memory/` are updated in the PR that changes them (AGENTS.md):
  - `language` (workspace);
  - `director-reports` (inbox);
  - `relaunch-guard` and `one-session-per-project` (several masters);
  - `omp-plugin` (`-e`);
  - `config-file` and `per-project-settings` (layering);
  - `auto-update` (policy);
  - `modular-architecture` (traits).

### 21.2 Phases

The core loop (memory, spawn, wrap) comes first, as Jonas asked. Because writes are queue-only, **phase 1 ships a minimal core**: leader lock, intent apply loop, journal, autostart. Clients still never wait on it. The full core (Rex events, IPC fast path, inbox notifications, layout executor, plugins) arrives in phase 4, and speeds up a loop that already works. Until phase 3, the init pane is a plain `rex split right` beside the rexompTab, and the layout engine takes it over in phase 3.

| Phase | PRs | Content | Acceptance criteria | Parity rows |
|---|---|---|---|---|
| **0. Prerequisites** | 0a license, 0b skeleton | **License stays LGPL v3** (Apache-2.0 was tried, then reverted at the owner's request; OQ-2). Workspace skeleton, CI (§20.2), dependency-rule test, `rexomp` bin, memory decision updates | CI green on macOS and Linux; `rexomp` 0.x behavior unchanged | E-T1 |
| **1. Memory + store + config + minimal core** | 1a domain + reducer (idempotent ops), 1b store: intents, overlay reads, apply loop, journal, applied index, leader lock, autostart, 1c memory, 1d config | §6, §12.3–§12.5, §5.1 | Overlay read-your-writes tests; fault injection at each apply step (crash → replay → identical state); dup and late intents; rejected-op path; `memory get/put` concurrent-merge tests; config layering tests | E-M1…E-M4, E-C1, R-C1, R-C2 |
| **2. Spawn + wrap (+ init, sync-main, respawn, reinit, init-wait, rename, ls)** | 2a exec + git + gh + minimal rex (window, split, block close, inspect), 2b spawn + init, 2c wrap, 2d the rest | §7–§9, hooks surface (Rust only), ping written to `inbox/new/` | Every refusal of Spec §1.1 and §2.4 reproduced by tests; interrupted wrap resumable at each step (fault injection); wrap never hangs with gh blackholed; spawn returns ≤500 ms + git; **with the core killed**: spawn, `ls` and wrap still work through intents and the overlay, and apply in order on restart | E-W1…E-W10, R-W1, R-W2 |
| **3. Layout, pty, panes** | 3a full rex port + events + fixtures, 3b layout planner, 3c pane host + runner + term + view | §13, §15; confirm the `program_status` event name | Property tests green; in a scratch session: open L/R/band, reuse within 12 s, close at 15 s, equalize; service Ctrl-C exits 130; resize propagates; `kill -9` of term → pane HUP 129 | E-L1…E-L5, E-S1…E-S3 |
| **4. Full core + IPC + inbox** | 4a core actor + socket + `intents.kick`, 4b subscriptions + `core status`, 4c inbox exactly-once + recovery, 4d `rex events` | §5, §6.4, §12.7, §10.8 | Kill -9 the core at random under a scripted spawn/wrap load: zero lost pings, zero duplicates, zero lost intents, zero user-visible errors; `core offline · N pending` shown; two cores racing converge; budgets of §5.2 hold in a benchmark run | E-I1…E-I3 |
| **5. omp integration: master, ask, subagents** | 5a launch package + `-e`, 5b extension hooks, 5c launch/multi-master, 5d ask + guards | §14, §5.4 | `rexomp` starts a master even when another one is live; two masters receive disjoint pings; subagent panes open and close; named bash → service pane; ask guard blocks repo and memory writes; transcript and status pushed | E-R1…E-R6, R-D1, R-D2 |
| **6. TUI** | 6a shell + generic widgets, 6b definition engine + default definition (dashboard + Work pane), 6c tasks runner, 6d `/rx-dashboard` agent role + `dashboard check/apply/undo/gap`, 6e screensaver + buttons | §17, §18 | Snapshot suite; key→frame ≤16 ms; no redraw while idle; offline header; the default definition reproduces eclips' dashboard exactly; the §18.7 request works end to end without rebuilding; an invalid edit never breaks a live dashboard | E-D1…E-D7, R-U1…R-U6 |
| **7. Plugins** | 7a host + manifest + supervision, 7b scripts/zed/usage/personas built-ins as plugins, 7c CLI/omp command contribution, setup steps, assistant policy | §16, §19 | The deploy-panel example works end to end; crash/timeout tests; disabled plugin = no process; deploy JSON contract parity | E-P1, E-D4, R-X1…R-X4 |
| **8. Cutover + release** | 8a remove `src/`, rename bin (**done**: 1.0.0-rc.1, a pre-release without self-update), 8b self-update policy + what's new (**done**: §20.3), 8c docs (**done**) | §20.3 | Parity checklist all ✅ or "dropped/deferred"; 1.0.0 released (**done**); 1.1.0 released (**done**); 1.2.0 released (**done**); 1.3.0 released (**done**); 1.4.0 released (**done**); 1.4.1 released (**done**); eclips is archived and rexomp no longer supports it (**done**, `.agents/memory/decisions/product/eclips-removed.md`) | all |

### 21.3 Parity checklist

**eclips** (E). These merge the eclips feature list (Spec) with the rexomp matrix (Study §8).

| ID | Feature | Phase | Target |
|---|---|---|---|
| E-M1 | Project memory, updated by the master after a ping | 1, 5 | ✅ structured tree (§6) |
| E-M2 | Wrap summaries `Result:`, ≤5 paragraphs, omp session id | 1, 2 | ✅ validated by wrap |
| E-M3 | Briefs written by /rx-spawn, read by the rexompTab | 1, 2 | ✅ |
| E-M4 | Memory safe with several masters | 1, 4 | ✅ rev + merge |
| E-L1 | Agent 60%, columns L and R by kind | 3 | ✅ columns by kind; **simplified**: subagents and the onboarding pane get a 25% column right next to their agent pane, the setup pane (`/rx-config`) stacks in the agent pane's own column, and the anchor and the right area split the other 75% equally; `/rx-ask` and `/rx-dashboard` open their own tab |
| E-L2 | Equalize per column | 3 | ✅ |
| E-L3 | Dashboard band 35% | 3, 6 | ✅ band on top; **simplified**: one equal share of the height, the whole column when alone |
| E-L4 | Reuse ≤12 s, close 15 s, reclaim by key | 3 | ✅ |
| E-L5 | IDs not labels, session from `REX_BLOCK` | 3 | ✅ |
| E-S1 | Named bash → service pane, env injection, no double wrap | 3, 5 | ✅ |
| E-S2 | Ctrl-C reaches the service, resize works | 3 | ✅ pty runner |
| E-S3 | Service closes when omp kills the job | 3 | ✅ owner watch |
| E-W1 | spawn validation and refusals | 2 | ✅ |
| E-W2 | `[Type] Title` tabs, rename | 2 | ✅ |
| E-W3 | Init pane, init-wait, reinit (INT/TERM/KILL, cleanup) | 2 | ✅ no pgrep |
| E-W4 | wrap refusals (summary, PR open/closed, dirty, unpushed) | 2 | ✅ |
| E-W5 | wrap PONR + best-effort steps + self-close | 2 | ✅ + resumable |
| E-W6 | Wrap from a deleted cwd / main checkout | 2 | ✅ `--slug` |
| E-W7 | respawn with omp resume | 2, 5 | ✅ |
| E-W8 | sync-main ff only | 2 | ✅ |
| E-W9 | `ls` | 2 | ✅ |
| E-W10 | Model roles only if they exist | 2 | ✅ checked on each agent launch, off the hot path |
| E-I1 | Ping exactly-once, claim by rename, sweep | 4, 5 | ✅ + crash recovery |
| E-I2 | Pings while the master is closed delivered on start | 4 | ✅ |
| E-I3 | Several masters | 4, 5 | ✅ new |
| E-C1 | Serialized read-modify-write of all shared JSON | 1 | ✅ queue-only intents, the core is the sole committer; fixes lesson 14 exceptions |
| E-R1 | Master: silent start, resume, never codes | 5 | ✅ |
| E-R2 | rexompTab transcript path record | 5 | ✅ |
| E-R3 | Subagent view panes (not advisor) | 5 | ✅ |
| E-R4 | Ask pane: yolo config, write guard, git diff warning | 5 | ✅ the ask agent runs in its own tab |
| E-R5 | Prompts rendered with user name and language | 5 | ✅ |
| E-R6 | Slash commands /spawn /wrap /ask /respawn /reinit | 5 | ✅ renamed with the `rx-` prefix (`/rx-spawn` …), plus `/rx-config` |
| E-D1 | Dashboard active and done panels, row columns, colors, ages | 6 | ✅ |
| E-D2 | Claude usage panel | 6, 7 | ✅ `usage` built-in |
| E-D3 | PR states (cached, by branch) | 6 | ✅ |
| E-D4 | Deploy panel via `deploy.sh` JSON, d1–d9 done | 7 | ✅ `scripts` plugin |
| E-D5 | Jump keys 1–9 | 6 | ✅ |
| E-D6 | Width and Unicode rules | 6 | ✅ |
| E-D7 | **Editable dashboard** (`/rx-dashboard`, definition file, command sources, hot reload, undo) | 6 | ✅ new (§18) |
| E-P1 | Project scripts `init.sh`, `init-cleanup.sh`, `deploy.sh` | 2, 7 | ✅ |
| E-T1 | Test hook replacing omp | 0 | ✅ |
| E-X1 | Install via tarball + `omp plugin link` | — | **replaced** by cargo-dist + `-e` |
| E-X2 | `eclips update` | — | **replaced** by self-update |
| E-X3 | **Autosync of config, LaunchAgent** | — | **dropped**: personal-project hack; config is files the user manages himself |

**rexomp** (R). These are the study's matrix rows (Study §8) not already covered above. Up to date with rexomp **v0.16.0** (+`dba2afc`).

| ID | Feature (study row) | Phase | Target |
|---|---|---|---|
| R-I1 | One-command install | 8 | ✅ |
| R-I2 | Self-update | 8 | ✅ off the hot path |
| R-I3 | What's new | 8 | ✅ new settings and templates in the `whats_new` panel (§19), a dim line in the master, `rexomp whats-new` (§20.3) |
| R-D1 | Session takeover + rename | 5 | ✅ cosmetic label |
| R-D2 | Relaunch guard | 5 | **replaced** by several masters; `rexomp` always starts one |
| R-D3 | Director agent | 5 | ✅ = master |
| R-U1 | Preview pane (Notion + worktrees) | 6 | **replaced** by the dashboard; the Notion part is the `issues` template over the `issues` plugin |
| R-W1 | Create worktree (Zed location) | 2 | ✅ location policy |
| R-W2 | Remove worktree with safety check | 2, 6 | ✅ = Work pane Delete: `/rx-wrap cancelled`, with confirm |
| R-U2 | One tab per worktree, reopen/focus tab | 2, 6 | ✅ respawn / jump |
| R-U3 | Worktree init (Zed `create_worktree`) | 7 | ✅ `zed` init source |
| R-U4 | Tasks runner (Zed, pinned 1–9, filter) | 6 | ✅ Work pane |
| R-U5 | Work summary pane | 6 | ✅ event-driven |
| R-U7 | Preview rows grouped by state under headings (0.15) | 6 | ✅ dashboard `group_by` on the rexompTabs table |
| R-U8 | Work pane Wrap, Create PR and Delete buttons (0.15) | 6 | ✅ Wrap sends `/rx-wrap`, Delete `/rx-wrap cancelled` to the rexompTab's agent, each after a confirmation. **Differs on purpose**: 0.x's Delete removes the worktree directly; here the wrap writes the summary and refuses unsaved work |
| R-U9 | Removing state in worktree rows, parallel removals (0.15) | 6 | ✅ the row reads `removing…` and ignores actions; wraps take no global lock, so several run at once |
| R-U12 | Selected row tinted instead of reversed (`dba2afc`) | 6 | ✅ `[styles] selected = "bold bg:#282c38"`, `selected_inactive = "bold"`, each span keeping its color; editable by `/rx-dashboard` |
| R-U13 | First frame from cached data, no loading animation (0.16) | 6 | ✅ per-project source cache (`$STATE/cache/sources/<view or rexompTab>`), refreshed behind |
| R-U14 | Screensaver plays the Eclips Lullaby about once in ten, other scenes dropped (0.16) | 6 | ✅ Johan's screensaver code, unchanged |
| R-U10 | Existing branch reused by worktree creation (0.15) | 2 | ✅ spawn reuses a local or remote-only branch (§7.2) |
| R-U11 | Subagent panes in the right column under the Work pane (0.15) | 3 | **replaced** by the agent column right of the anchor, 25% wide, shared by subagents and the onboarding pane, left of the band and column R; the setup pane stacks in the anchor's own column (§13.2) |
| R-U6 | Agent todo progress | 5, 6 | ✅ extension push |
| R-A1 | rexompTab → director reports | 4 | ✅ inbox (replaces `rex send`) |
| R-A2 | Agent working/idle display | 5 | ✅ Rex `program_status` + extension |
| R-A3 | Subagent panes (requirement) | 5 | ✅ |
| R-A4 | Inbox / queued messages | 4 | ✅ |
| R-N1 | Notion tickets list, start/finish workflow, `ticket` CLI | — | ✅ tickets list via the built-in `issues` plugin; workflow and `ticket` CLI **deferred** to that plugin (§16.8) |
| R-N2 | Notion setup by agent, manual wizard, first start | — | **replaced** by onboarding (§19); the agent-driven Notion discovery is the rx-config skill's Issues plugin section |
| R-N3 | Slack mentions watcher | — | **deferred** to the Slack plugin |
| R-N4 | Proactive assistant (prepared, cap) | 7 | **deferred**: no policy yet; the `[assistant]` table is accepted and ignored |
| R-G1 | GitHub PR badge | 6 | ✅ |
| R-G2 | Open in editor, file, ticket, PR | 6 | ✅ `open`/`xdg-open` |
| R-X1 | omp commands and skill, embedded | 5 | ✅ `-e` package |
| R-X2 | Personas | 7 | ✅ data plus plugins |
| R-C1 | Per-project config | 1 | ✅ layered; the repo's `.rexomp/` as shared default, overridden by the user's `~/.config/rexomp/projects/<p>/` or the global file's per-project table |
| R-C2 | Config layering | 1 | ✅ new |
| R-X3 | Button themes, icons, hover pointer | 6 | ✅ |
| R-X4 | Screensaver | 6 | ✅ optional |
| R-Q1 | Dev-server port allocation | — | ⏸ **deferred** (OQ-13): not needed for the 1.0 cutover |
| R-Q2 | Pluggable sources and trackers | 7 | ✅ §16 |
| R-Q3 | Tests | all | ✅ |
| R-Q4 | Logging and diagnostics | 4 | ✅ tracing + `rexomp doctor` (§11) |

---

## 22. Risks and open questions

### Open questions

| # | Question | Evidence | Recommendation |
|---|---|---|---|
| OQ-1 | ~~`--plugin-dir` cannot load the extension~~ **closed** | Probe on omp 19.4.0 (§14.1) | Decided: `-e <embedded extension package dir>` |
| OQ-2 | ~~Relicensing LGPL-3.0 → Apache-2.0~~ **closed** | `COPYING.LESSER`, README "LGPL v3", `decisions/product/license.md` | Decided: stay LGPL v3. Apache-2.0 was tried in November 2026 and reverted at the owner's request |
| OQ-3 | ~~Default worktree location~~ **closed** | — | Decided: Zed's location if `.zed/settings.json` defines one, else sibling `../<repo>-<slug>`; always overridable in rexomp config, globally or per project (§7.3) |
| OQ-4 | ~~Single-writer core vs P1~~ **closed** | — | Decided: queue-only. Clients append intents; the core is the sole committer; reads overlay pending intents; effects run in the client (§5.1, §12.5) |
| OQ-5 | ~~Memory location~~ **closed** | Jonas: rexomp is local and never writes repo files | Private state dir only (§6.2, P10) |
| OQ-6 | Injecting the memory index into the master's context on change | Token cost unknown | Cap the index at 2 KB; measure in phase 5 |
| OQ-7 | ~~Detailed onboarding UX~~ **closed** | Jonas: "to be redesigned" | Decided: the first launch opens on defaults with a one-line notice, onboarding on demand via `rexomp onboard [--pane]`, `whats_new` panel after updates (§19) |
| OQ-8 | ~~axoupdater weight~~ **closed** | Measured in phase 8b (`--profile dist`, macOS arm64, clean build): 9.6 MB → 15.0 MB (+5.4 MB) and 12.6 s → 26.4 s wall. axoasset forces reqwest's `default-tls` (rustls on aws-lc-rs) and pulls in `image`, so no lighter TLS stack is possible without forking it. Cross-builds pass: zigbuild for x86_64 and aarch64 Linux (14.3 and 12.1 MB), cargo for x86_64-apple-darwin (16.6 MB) | Decided: keep axoupdater, the proven 0.x path with no updater code of our own. Fallback: a curl adapter behind the `Updater` port (receipt JSON, GitHub releases API, the release's installer) |
| OQ-9 | ~~Shape of the `todo` `tool_result` details~~ **closed** | Observed in phase 5 on omp 19.4.0: `details` is an object with the task lists (for example `completedTasks`) | The extension pushes `details` as is in `agent.report{todo}`; the Work pane (phase 6) reads it |
| OQ-10 | Rex integration tests in CI | GitHub runners have no Rex **[INFERENCE]** | Local opt-in for now; ask the Rex authors about a headless server |
| OQ-11 | Plugin permissions are not a sandbox | No OS sandbox planned | Document plugins as trusted code; repo plugins need user-config enablement |
| OQ-12 | ~~Service pane after exit~~ **closed** | — | Decided: stays 15 s, any key closes it |
| OQ-13 | ~~Dev-server port allocation for parallel worktrees~~ **deferred** | Open in rexomp `open-questions.md` | Deferred after 1.0, signed off by Jonas; then: a `pre_spawn` hook plus an env var `PORT` from a per-project pool |
| OQ-14 | ~~Model role names~~ **closed** | — | Decided: `@rexomp`, `@rexomp-tab`, `@rexomp-ask` |
| OQ-15 | Rex `program_status` change event name and payload | Only the method is verified | Confirm in phase 3 with `rex events -s S --json` |
| OQ-16 | ~~omp transcript contains the ping text verbatim~~ **closed** | Verified in phase 5 on omp 19.4.0: a `sendUserMessage` ping is in the session jsonl with its `REXOMP-PING <id>` marker | Recovery searches the transcript as designed (§6.4) |
| OQ-17 | ~~Session label~~ **closed** | — | Decided: `<project>` |
| OQ-18 | Write guards cover file tools, not arbitrary bash, for the ask and dashboard roles | Same limitation as eclips' ask guard | Accept: the prompts forbid it, the end-of-turn git snapshot detects repo changes, and `dashboard apply` only accepts staged, validated files |
| OQ-19 | Expression language for `when`, `filter` and `style.by` | Must stay tiny and sandboxed (P11 without a scripting runtime) | Hand-written parser in `domain`: comparisons, `&&`, `||`, `in`, field paths, `width`/`height`; extend only via gaps |

### Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Rex preview API churn (`REX_SESSION` removal precedent) | layout, events | All Rex access in `rexomp-rex` with JSON fixtures; schema-tolerant parsing (`#[serde(default)]`); integration suite run on each Rex update |
| omp extension API churn | pings, panes, status | One extension file, version-pinned launch packages, `bun build` in CI against the installed omp types; Rex `program_status` fallback |
| Codex's app-server, hook, `-c` and rollout formats are not promised stable | Codex sessions, pings, guards, panes | Minimum version 0.180.0 with a clear error when a call fails; hook hashes asked from Codex, not computed; a guard hook that fails blocks the call |
| agy's `--csrf_token` flag is hidden, and `agentapi` and the transcript format are thinly documented | agy sessions, pings, panes | Minimum version 1.6.4, checked at launch with a clear error; a ping the transcript does not show stays claimed and is recovered, never lost |
| agy's hooks fail open | write guards | Shell wrapper that denies when the hook fails, its own deadline, deny rules passed by `--settings` (§14.8) |
| pty edge cases (job control, full-screen apps, raw mode left on after a crash) | service UX | termios restore guards plus the `rexomp doctor --reset-tty` hint; real-pty tests |
| Scope: 9 phases, rewrite of both tools | delay | Core loop first (phases 1–3 need only the minimal core, which clients never wait on); `rexomp` lets Jonas dog-food from phase 2 |
| 0.x users lose Notion features at cutover | regression for Notion users | Keep 0.x installable; ship the Notion plugin before or with the cutover if the colleague needs it (the colleague decides) |
| Intent backlog grows while the core keeps crashing | state applies late | Overlay reads keep everything correct; `core offline · N pending` and `rexomp core status` make it visible; idempotent ops, applied index and journal; fault-injection tests in phases 1 and 4 |
| Memory merge conflicts confusing agents | stale memory | Conflicts are rare (per-file, small files); exit 2 with markers and a prompt rule to resolve them |
