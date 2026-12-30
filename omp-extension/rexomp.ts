// The rexomp extension (architecture §14): master and rexompTab pings, session record, rexompTab transcript,
// subagent view panes, service panes, write guards and status pushed to the core. Everything here
// is fire and forget: the core may be down, and nothing waits on it (§5.1).
import { type ChildProcess, execFile, spawn } from "node:child_process";
import {
	closeSync,
	existsSync,
	type FSWatcher,
	fstatSync,
	mkdirSync,
	openSync,
	readdirSync,
	readFileSync,
	readSync,
	statSync,
	watch,
} from "node:fs";
import { connect, type Socket } from "node:net";
import { join } from "node:path";
import { promisify } from "node:util";
import { DELIVER, Inbox, owners, type Owner, type PingSink } from "./inbox.ts";
import {
	capIndex,
	changedFiles,
	commandPrompt,
	dimRows,
	guard,
	judgeSpawn,
	judgeTask,
	launchEnv,
	parseNatives,
	pluginCommands,
	sentenceCase,
	statusSnapshot,
	termRewrite,
} from "./lib.ts";

interface AgentInfo {
	kind: "main" | "sub";
	id: string;
	name: string;
}

interface Ctx {
	agent?: AgentInfo;
	cwd?: string;
	sessionManager?: {
		getSessionId?: () => string | undefined;
		getSessionFile?: () => string | undefined;
		getBranch?: () => Entry[];
	};
	models?: { resolve?: (model: string) => unknown };
	isIdle?: () => boolean;
	hasPendingMessages?: () => boolean;
	setInterval?: (fn: () => void, ms: number) => unknown;
	setTimeout?: (fn: () => void, ms: number) => unknown;
}

interface Entry {
	type: string;
	content?: unknown;
	message?: Message;
}

interface Message {
	role?: string;
	content?: unknown;
}

/** The fields this extension reads from omp's events; omp's own types are not a dependency. */
interface Event {
	toolName?: string;
	input?: Record<string, unknown>;
	args?: Record<string, unknown>;
	agent?: string;
	patterns?: string[];
	details?: unknown;
	message?: Message;
}

type Handler = (event: Event, ctx: Ctx) => unknown;

interface Api {
	on(event: string, handler: Handler): void;
	registerCommand?(name: string, command: { description?: string; handler: (args: string) => unknown }): void;
	registerMessageRenderer?(
		customType: string,
		renderer: (message: { content: unknown }) => { render: (width: number) => string[]; isTranscriptBlockCompact?: () => boolean },
	): void;
	sendUserMessage(content: string, options?: { deliverAs?: "steer" | "followUp"; attribution?: "user" | "agent" }): void;
	sendMessage(
		message: {
			customType: string;
			content: string;
			display?: boolean;
			attribution?: "user" | "agent";
			excludeFromContext?: boolean;
		},
		options?: { deliverAs?: "steer" | "followUp" | "nextTurn"; triggerTurn?: boolean },
	): void;
}

const env = process.env;
const ROLE = env.REXOMP_ROLE ?? "";
/** Like the masters, these are reopened on their session after a restart of Rex. */
const REOPENED = ["rexomp_tab", "ask", "setup", "dashboard", "trigger"];
const STATE = env.REXOMP_STATE ?? "";
const BLOCK = env.REX_BLOCK ?? "";
const BIN = env.REXOMP_BIN || "rexomp";
const MEMORY = join(STATE, "memory");
// The live env can lose REX_BLOCK after load; panes and services get it from here.
const LAUNCH_ENV = launchEnv(env);
const SWEEP_MS = 15_000;
/** omp still restores the model and the context for a moment after it reports a change of conversation. */
const SETTLE_MS = 1000;
/** A change that another extension or the user cancelled reports nothing. */
const CHANGE_MAX_MS = 30_000;
const UNREAD_MS = 120_000;
const NOTICE = "rexomp-update";

// --- core link ------------------------------------------------------------------------------

const QUEUE_MAX = 100;
const RETRY_MS = 1000;

interface Queued {
	text: string;
	/** Records the notification through the CLI when the core turns out to be down. */
	fallback?: () => void;
}

let socket: Socket | undefined;
let connected = false;
let retryAt = 0;
const queue: Queued[] = [];
let lineHandler: ((message: { method?: string; params?: Owner }) => void) | undefined;

function line(method: string, params: unknown, id?: number): string {
	return `${JSON.stringify({ jsonrpc: "2.0", ...(id === undefined ? {} : { id }), method, params })}\n`;
}

/** Opens the one connection of this process to the core; `false` when there is no socket, or a
 * connect failed less than `RETRY_MS` ago (a stale socket of a dead core). */
function link(): boolean {
	if (socket) return true;
	if (!env.REXOMP_SOCKET || Date.now() < retryAt || !existsSync(env.REXOMP_SOCKET)) return false;
	try {
		const s = connect(env.REXOMP_SOCKET);
		socket = s;
		let buffer = "";
		s.setEncoding("utf8");
		s.on("connect", () => {
			connected = true;
			const hello = { protocol: { major: 2, minor: 2 }, client: { kind: "ext", version: "1", pid: process.pid, role: ROLE, block: BLOCK } };
			s.write(line("hello", hello, 1));
			for (const queued of queue.splice(0)) s.write(queued.text);
		});
		s.on("data", chunk => {
			buffer += chunk;
			let nl = buffer.indexOf("\n");
			while (nl >= 0) {
				const text = buffer.slice(0, nl);
				buffer = buffer.slice(nl + 1);
				try {
					const message: unknown = JSON.parse(text);
					if (message && typeof message === "object") lineHandler?.(message);
				} catch {}
				nl = buffer.indexOf("\n");
			}
		});
		const drop = () => {
			if (socket !== s) return;
			socket = undefined;
			if (connected) {
				connected = false;
				return;
			}
			// The connect itself failed: the core is down until the next try.
			retryAt = Date.now() + RETRY_MS;
			for (const queued of queue.splice(0)) queued.fallback?.();
		};
		s.on("error", drop);
		s.on("close", drop);
		return true;
	} catch {
		return false;
	}
}

function send(text: string, fallback?: () => void) {
	if (connected && socket) {
		socket.write(text);
		return;
	}
	queue.push({ text, fallback });
	if (queue.length > QUEUE_MAX) queue.shift();
}

function ext(method: string, params: unknown) {
	try {
		const child: ChildProcess = spawn(BIN, ["_ext", method, JSON.stringify(params)], { detached: true, stdio: "ignore" });
		child.on("error", () => {});
		child.unref();
	} catch {}
}

/** A notification to the core; with `fallback`, the CLI records it when no core answers. */
function notify(method: string, params: unknown, fallback = false) {
	if (link()) send(line(method, params), fallback ? () => ext(method, params) : undefined);
	else if (fallback) ext(method, params);
}

function report(fields: Record<string, unknown>, fallback = false) {
	notify("agent.report", { block: BLOCK, role: ROLE, slug: env.REXOMP_SLUG, ...fields }, fallback);
}

// --- inboxes (§6.4, §7.7) ---------------------------------------------------------------------

let inboxCtx: Ctx | undefined;
/** Until when a change of conversation holds back delivery: what is sent meanwhile is lost. */
let changingUntil = 0;
let holdAgain = false;
let idleSince = Date.now();
let inboxWatcher: FSWatcher | undefined;
const OWNERS = owners(env);
const inboxes = OWNERS.map(owner => Inbox.open(STATE, BLOCK, owner));

function sink(pi: Api): PingSink {
	return {
		send: (text, start) =>
			pi.sendUserMessage(text, start ? { attribution: "agent" } : { deliverAs: "followUp", attribution: "agent" }),
		// Idle and without triggerTurn, a nextTurn message joins the context without starting a turn.
		hold: text =>
			pi.sendMessage({ customType: "rexomp-ping", content: text, display: false, attribution: "agent" }, { deliverAs: "nextTurn" }),
	};
}

/** Live pings (§6.4): sent as they arrive; when idle, the first starts a turn. */
function deliver(pi: Api) {
	const ctx = inboxCtx;
	if (!ctx || Date.now() < changingUntil) return;
	let idle = ctx.isIdle?.() ?? false;
	for (const inbox of inboxes) if (inbox.deliver(sink(pi), idle) > 0) idle = false;
	// Not `some`: each inbox's request is used up.
	if (inboxes.filter(inbox => inbox.deliverRequested() && inbox.held() > 0).length > 0) {
		// The held pings are already in the context: a turn is all they need.
		try {
			pi.sendMessage(
				{ customType: "rexomp-ping", content: "Handle the rexomp messages above (REXOMP-PING).", display: false, attribution: "agent" },
				{ deliverAs: "nextTurn", triggerTurn: true },
			);
		} catch {}
	}
}

let lastIndex = "";

/** Keeps the master's view of memory current after a write (§6.3). */
function reinjectIndex(pi: Api) {
	let index: string;
	try {
		index = capIndex(readFileSync(join(MEMORY, "README.md"), "utf8"));
	} catch {
		return;
	}
	if (index === lastIndex) return;
	lastIndex = index;
	try {
		pi.sendMessage(
			{ customType: "rexomp-memory", content: `rexomp memory index, updated:\n\n${index}`, display: false, attribution: "agent" },
			{ deliverAs: "nextTurn" },
		);
	} catch {}
}

function subscribe(pi: Api) {
	if (!link()) return;
	lineHandler = message => {
		if (message.method === "inbox.available" && inboxes.some(inbox => inbox.is(message.params ?? {}))) deliver(pi);
		else if (message.method === "memory.changed") reinjectIndex(pi);
	};
	const role = ROLE === "master" ? { topics: ["inbox", "memory"], master: BLOCK } : { topics: ["inbox"] };
	const params = Object.assign(role, ...OWNERS);
	send(line("subscribe", params, 2));
}

/** Records the conversation's transcript, for resume and the dashboard. */
function recordSession(ctx: Ctx) {
	const file = ctx.sessionManager?.getSessionFile?.();
	if (ROLE === "master") notify("master.register", { id: BLOCK, block: BLOCK, pid: process.pid, session_file: file }, true);
	else if (REOPENED.includes(ROLE) && file) report({ transcript: file }, true);
	else if (ROLE === "sub" && file) report({ transcript: file, session: ctx.sessionManager?.getSessionId?.(), sub: env.REXOMP_SUB }, true);
}

/** The user messages and held pings in the model's context. */
function contextText(ctx: Ctx): string {
	const entries = ctx.sessionManager?.getBranch?.() ?? [];
	return entries
		.slice(entries.findLastIndex(entry => entry.type === "reset_boundary") + 1)
		.filter(entry => entry.type === "custom_message" || entry.message?.role === "user")
		.map(entry => JSON.stringify(entry.message?.content ?? entry.content))
		.join("\n");
}

/** `/new`, `/resume`, `/fork`, `/branch`, `/tree` and `/clear` send no `session_start`. */
function followSession(pi: Api, ctx: Ctx) {
	recordSession(ctx);
	if (!inboxCtx) return;
	inboxCtx = ctx;
	const queued = ctx.hasPendingMessages?.() ?? false;
	for (const inbox of inboxes) {
		const held = inbox.held();
		inbox.follow(() => contextText(ctx), queued);
		holdAgain ||= inbox.held() < held;
	}
	const until = Date.now() + SETTLE_MS;
	changingUntil = until;
	ctx.setTimeout?.(() => {
		if (changingUntil !== until) return;
		changingUntil = 0;
		if (holdAgain && ctx.isIdle?.()) holdPings(pi);
		holdAgain = false;
		if (lastIndex) {
			lastIndex = "";
			reinjectIndex(pi);
		}
		deliver(pi);
	}, SETTLE_MS);
}

/** A ping omp took and no turn showed is logged once. */
function logUnread() {
	const before = Date.now() - UNREAD_MS;
	if (!inboxCtx?.isIdle?.() || idleSince > before) return;
	const ids = inboxes.flatMap(inbox => inbox.unread(before));
	if (ids.length > 0) detached(["_inbox", "unread", ...ids]);
}

function startMaster(pi: Api, ctx: Ctx) {
	startInbox(pi, ctx);
	// What's new and update warnings (§20.3): drawn dim, never in context, never a turn.
	const notices = env.REXOMP_NOTICES;
	delete env.REXOMP_NOTICES;
	if (notices) {
		try {
			pi.sendMessage({ customType: NOTICE, content: notices, display: true, excludeFromContext: true }, {});
		} catch {}
	}
}

/** The waiting pings join the context without a turn, with a notice. */
function holdPings(pi: Api) {
	const held = inboxes.reduce((count, inbox) => count + inbox.hold(sink(pi)), 0);
	if (held === 0) return;
	try {
		pi.sendMessage(
			{
				customType: "rexomp-notice",
				content: `rexomp: ${held} pending message${held === 1 ? "" : "s"} held for your next message${ROLE !== "master" ? "" : ` (i in the dashboard hands ${held === 1 ? "it" : "them"} over now)`}`,
				display: true,
				excludeFromContext: true,
			},
			{},
		);
	} catch {}
}

/** The agent's inboxes: recovered, held at open, then delivered live (§6.4, §7.7). */
function startInbox(pi: Api, ctx: Ctx) {
	inboxCtx = ctx;
	const file = ctx.sessionManager?.getSessionFile?.();
	for (const inbox of inboxes) inbox.recover(full => transcriptText(file, full));
	// Opening never starts a turn (inbox.on_open = "hold"): what was waiting joins the context.
	if (env.REXOMP_INBOX_ON_OPEN !== "deliver") holdPings(pi);
	subscribe(pi);
	deliver(pi);
	if (inboxWatcher) return;
	try {
		for (const inbox of inboxes) {
			mkdirSync(inbox.dir("new"), { recursive: true });
			mkdirSync(inbox.dir("held"), { recursive: true });
			inboxWatcher = watch(inbox.dir("new"), () => {
				try {
					deliver(pi);
				} catch {}
			});
			watch(inbox.dir("held"), (_kind, name) => {
				try {
					if (name === DELIVER) deliver(pi);
				} catch {}
			});
		}
	} catch {}
	// fs.watch can miss events, and the core can restart: sweep and resubscribe now and then.
	ctx.setInterval?.(() => {
		deliver(pi);
		logUnread();
		if (!socket) subscribe(pi);
	}, SWEEP_MS);
}

const TAIL_BYTES = 1 << 20;

/** The agent's transcript: its last `TAIL_BYTES`, or all of it when `full`. */
function transcriptText(file: string | undefined, full: boolean): string {
	if (!file) return "";
	try {
		if (full) return readFileSync(file, "utf8");
		const fd = openSync(file, "r");
		try {
			const size = fstatSync(fd).size;
			const tail = Buffer.alloc(Math.min(size, TAIL_BYTES));
			readSync(fd, tail, 0, tail.length, size - tail.length);
			return tail.toString("utf8");
		} finally {
			closeSync(fd);
		}
	} catch {
		return "";
	}
}

// --- end-of-turn diff of the main checkout ---------------------------------------------

const execFileAsync = promisify(execFile);

/** Status, size and mtime of each changed entry: no content is read. */
async function repoSnapshot(root: string): Promise<Map<string, string>> {
	const { stdout } = await execFileAsync("git", ["-C", root, "status", "--porcelain=v1", "-z"], { encoding: "utf8", timeout: 30_000 });
	return statusSnapshot(stdout, file => statSync(join(root, file), { throwIfNoEntry: false }));
}

/** Off omp's event loop: git runs in the background and the warning follows when it is done. */
function diffWarning(pi: Api, root: string) {
	let baseline: Promise<Map<string, string> | undefined> | undefined;
	let checks = Promise.resolve();
	let pending = false;
	let lastWarned = "";
	pi.on("session_start", (_event, ctx) => {
		if (ctx.agent?.kind !== "main") return;
		baseline = repoSnapshot(root).catch(() => undefined);
	});
	pi.on("agent_end", (_event, ctx) => {
		if (ctx.agent?.kind !== "main" || !baseline || pending) return;
		const started = baseline;
		pending = true;
		checks = checks
			.then(async () => {
				pending = false;
				const base = await started;
				if (!base) return;
				const now = await repoSnapshot(root);
				const files = changedFiles(base, now);
				const key = files.map(f => `${f}=${now.get(f) ?? ""}`).join("\n");
				if (key === lastWarned) return;
				lastWarned = key;
				if (!files.length) return;
				const lines = files.map(f => `- ${f}${base.has(f) ? " (already modified before this session started)" : ""}`);
				pi.sendMessage(
					{
						customType: "rexomp-ask-guard",
						display: true,
						attribution: "agent",
						content: [
							`rexomp: this ${ROLE} session changed files of the main checkout, which it must not do:`,
							...lines,
							"Undo only your own changes to these files now. For a file already modified before this session, undo only your edit and keep the rest. Never touch other files, and never use git checkout, reset, stash or clean here.",
						].join("\n"),
					},
					{ deliverAs: "followUp", triggerTurn: true },
				);
			})
			.catch(() => {});
	});
}

// --- plugin commands ------------------------------------------------------------------------

/** Whether the cache predates a file `rexomp plugin omp-commands` reads: the binary (built-in
 * manifests), the config layers and the user plugins' manifests. ctime, so a file moved into
 * place with an old mtime still counts. */
function commandsStale(cache: string): boolean {
	const config = env.REXOMP_CONFIG_DIR;
	if (!config) return true;
	try {
		const cached = statSync(cache).mtimeMs;
		const plugins = join(config, "plugins");
		const inputs = [join(config, "config.toml"), plugins];
		if (env.REXOMP_PROJECT) inputs.push(join(config, "projects", env.REXOMP_PROJECT, "config.toml"));
		if (env.REXOMP_ROOT_PATH) inputs.push(join(env.REXOMP_ROOT_PATH, ".rexomp", "config.toml"));
		try {
			for (const name of readdirSync(plugins)) inputs.push(join(plugins, name, "plugin.toml"));
		} catch {}
		if (statSync(BIN).ctimeMs > cached) return true;
		return inputs.some(file => (statSync(file, { throwIfNoEntry: false })?.ctimeMs ?? 0) > cached);
	} catch {
		return true;
	}
}

/** `/rx-<plugin>-<name>` (§16.3): from the cache at once, so omp never waits; a stale cache is
 * then refreshed in the background, and new commands register live. */
function pluginSlashCommands(pi: Api) {
	const register = pi.registerCommand?.bind(pi);
	if (!register) return;
	const cache = join(STATE, "plugins", "omp-commands.json");
	const seen = new Set<string>();
	const add = (text: string) => {
		for (const command of pluginCommands(text)) {
			if (seen.has(command.name)) continue;
			seen.add(command.name);
			try {
				register(command.name, {
					description: command.description || `${command.plugin} plugin`,
					handler: async args => pi.sendUserMessage(commandPrompt(command.template, args ?? "")),
				});
			} catch {}
		}
	};
	try {
		add(readFileSync(cache, "utf8"));
	} catch {}
	if (!commandsStale(cache)) return;
	try {
		const child = spawn(BIN, ["plugin", "omp-commands"], { stdio: ["ignore", "pipe", "ignore"] });
		let out = "";
		child.stdout?.on("data", chunk => {
			out += chunk;
		});
		child.on("error", () => {});
		child.on("close", () => add(out));
		setTimeout(() => child.kill(), 10_000).unref?.();
	} catch {}
}

// --- subagent view panes --------------------------------------------------------------------

const viewers = new Set<string>();

function detached(args: string[]) {
	try {
		const child = spawn(BIN, args, { detached: true, stdio: "ignore", env: { ...env, ...LAUNCH_ENV } });
		child.on("error", () => {});
		child.unref();
	} catch {}
}

export default function rexomp(pi: Api) {
	if (!ROLE || !STATE || !BLOCK) return;
	const root = env.REXOMP_ROOT_PATH;

	const refusal = env.REXOMP_NATIVE_REFUSAL;
	const natives = parseNatives(env.REXOMP_NATIVE_SUBAGENTS);
	if (refusal || natives.size > 0) {
		pi.on("before_subagent_spawn", (event, ctx) => {
			const reason = judgeSpawn(event.agent ?? "", event.patterns ?? [], natives, refusal, ctx.models?.resolve?.bind(ctx.models));
			return reason ? { block: true, reason } : undefined;
		});
	}
	pi.on("tool_call", (event, ctx) => {
		const input = event.input ?? {};
		if (event.toolName === "task") return judgeTask(input, natives, refusal);
		const reason = guard(event.toolName ?? "", input, {
			role: ROLE,
			root,
			memory: MEMORY,
			cwd: ctx.cwd ?? process.cwd(),
			slug: env.REXOMP_SLUG,
			parent: env.REXOMP_PARENT,
			config: env.REXOMP_CONFIG_DIR,
			ompDir: env.HOME ? join(env.HOME, ".omp") : undefined,
		});
		if (reason) return { block: true, reason };
		// No pane opens beside a subagent's hidden one.
		if (event.toolName !== "bash" || ROLE === "sub") return;
		const command = termRewrite(input, BIN, LAUNCH_ENV);
		return command ? { input: { ...input, command } } : undefined;
	});
	if ((ROLE === "ask" || ROLE === "trigger" || ROLE === "setup" || ROLE === "dashboard") && root) diffWarning(pi, root);
	pluginSlashCommands(pi);
	pi.registerMessageRenderer?.(NOTICE, message => ({
		render: width => dimRows(String(message.content), width),
		isTranscriptBlockCompact: () => true,
	}));

	let respawnNote = env.REXOMP_RESPAWN_NOTE;
	pi.on("session_start", (_event, ctx) => {
		if (ctx.agent?.kind !== "main") return;
		recordSession(ctx);
		if (ROLE === "master") startMaster(pi, ctx);
		// A reopened rexompTab resumes silently: the note is context for its next turn.
		if (ROLE === "rexomp_tab" && respawnNote) {
			try {
				pi.sendMessage({ customType: "rexomp-respawn", content: respawnNote, display: false, attribution: "agent" }, { deliverAs: "nextTurn" });
			} catch {}
			respawnNote = undefined;
		}
		if (ROLE !== "master" && inboxes.length) startInbox(pi, ctx);
	});

	for (const event of ["session_before_switch", "session_before_branch"]) {
		pi.on(event, (_event, ctx) => {
			if (ctx.agent?.kind === "main") changingUntil = Date.now() + CHANGE_MAX_MS;
		});
	}
	for (const event of ["session_switch", "session_branch", "session_tree", "session_clear"]) {
		pi.on(event, (_event, ctx) => {
			if (ctx.agent?.kind === "main") followSession(pi, ctx);
		});
	}
	pi.on("message_start", (event, ctx) => {
		if (ctx.agent?.kind !== "main" || event.message?.role !== "user") return;
		const text = JSON.stringify(event.message.content);
		if (text.includes("REXOMP-PING ")) for (const inbox of inboxes) inbox.shown(text);
	});

	pi.on("agent_start", (_event, ctx) => {
		const agent = ctx.agent;
		if (agent?.kind === "main") {
			idleSince = Number.POSITIVE_INFINITY;
			if (inboxCtx) for (const inbox of inboxes) inbox.release();
			report({ state: "working" });
			return;
		}
		const sessionId = ctx.sessionManager?.getSessionId?.();
		const file = ctx.sessionManager?.getSessionFile?.();
		if (agent?.kind !== "sub" || agent.name === "advisor" || !sessionId || !file || viewers.has(sessionId)) return;
		viewers.add(sessionId);
		detached(["pane", "open", "--kind", "agent", "--label", `Subagent: ${sentenceCase(agent.id)}`, "--key", sessionId, "--harness", "omp", "--type", agent.name, "--", BIN, "view", file, "--done-key", sessionId]);
	});

	const finish = (_event: unknown, ctx: Ctx) => {
		if (ctx.agent?.kind === "main") {
			idleSince = Date.now();
			report({ state: "idle", activity: "" });
			return;
		}
		const sessionId = ctx.sessionManager?.getSessionId?.();
		if (ctx.agent?.kind === "sub" && sessionId && viewers.delete(sessionId)) detached(["pane", "done", sessionId]);
	};
	pi.on("agent_end", finish);
	pi.on("session_shutdown", finish);

	pi.on("tool_execution_start", (event, ctx) => {
		if (ctx.agent?.kind !== "main") return;
		const args = event.args ?? event.input ?? {};
		const activity = String(args.i ?? args.intent ?? event.toolName ?? "");
		report({ activity });
	});
	pi.on("tool_approval_requested", (_event, ctx) => {
		if (ctx.agent?.kind === "main") report({ state: "waiting" });
	});
	pi.on("tool_approval_resolved", (_event, ctx) => {
		if (ctx.agent?.kind === "main") report({ state: "working" });
	});
	pi.on("tool_result", (event, ctx) => {
		if (ctx.agent?.kind === "main" && event.toolName === "todo" && event.details) report({ todo: event.details });
		if (event.toolName === "bash" && String(event.input?.command ?? "").includes("gh pr create")) detached(["_pr-refresh"]);
	});
}
