// The rexomp extension (architecture §14): master pings and session record, rexompTab transcript,
// subagent view panes, service panes, write guards and status pushed to the core. Everything here
// is fire and forget: the core may be down, and nothing waits on it (§5.1).
import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import {
	existsSync,
	type FSWatcher,
	mkdirSync,
	readdirSync,
	readFileSync,
	statSync,
	watch,
} from "node:fs";
import { connect, type Socket } from "node:net";
import { join } from "node:path";
import { DELIVER, MasterInbox, type PingSink } from "./inbox.ts";
import { capIndex, commandPrompt, dimRows, guard, pluginCommands, sentenceCase, termRewrite } from "./lib.ts";

interface AgentInfo {
	kind: "main" | "sub";
	id: string;
	name: string;
}

interface Ctx {
	agent?: AgentInfo;
	cwd?: string;
	sessionManager?: { getSessionId?: () => string | undefined; getSessionFile?: () => string | undefined };
	isIdle?: () => boolean;
	setInterval?: (fn: () => void, ms: number) => unknown;
}

/** The fields this extension reads from omp's events; omp's own types are not a dependency. */
interface Event {
	toolName?: string;
	input?: Record<string, unknown>;
	args?: Record<string, unknown>;
	details?: unknown;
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
const STATE = env.REXOMP_STATE ?? "";
const BLOCK = env.REX_BLOCK ?? "";
const BIN = env.REXOMP_BIN || "rexomp";
const MEMORY = join(STATE, "memory");
const INBOX = join(STATE, "inbox");
const SWEEP_MS = 15_000;
const NOTICE = "rexomp-update";

// --- core link ------------------------------------------------------------------------------

let socket: Socket | undefined;
let connected = false;
const queue: string[] = [];
let lineHandler: ((message: { method?: string }) => void) | undefined;

function line(method: string, params: unknown, id?: number): string {
	return `${JSON.stringify({ jsonrpc: "2.0", ...(id === undefined ? {} : { id }), method, params })}\n`;
}

/** Opens the one connection of this process to the core; `false` when there is no socket. */
function link(): boolean {
	if (socket) return true;
	if (!env.REXOMP_SOCKET || !existsSync(env.REXOMP_SOCKET)) return false;
	try {
		const s = connect(env.REXOMP_SOCKET);
		socket = s;
		let buffer = "";
		s.setEncoding("utf8");
		s.on("connect", () => {
			connected = true;
			for (const queued of queue.splice(0)) s.write(queued);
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
			socket = undefined;
			connected = false;
		};
		s.on("error", drop);
		s.on("close", drop);
		const hello = { protocol: { major: 2, minor: 0 }, client: { kind: "ext", version: "1", pid: process.pid, role: ROLE, block: BLOCK } };
		queue.unshift(line("hello", hello, 1));
		return true;
	} catch {
		return false;
	}
}

function send(text: string) {
	if (connected && socket) socket.write(text);
	else queue.push(text);
}

/** A notification to the core; with `fallback`, the CLI records it when no core answers. */
function notify(method: string, params: unknown, fallback = false) {
	if (link()) {
		send(line(method, params));
		return;
	}
	if (!fallback) return;
	try {
		const child: ChildProcess = spawn(BIN, ["_ext", method, JSON.stringify(params)], { detached: true, stdio: "ignore" });
		child.on("error", () => {});
		child.unref();
	} catch {}
}

function report(fields: Record<string, unknown>, fallback = false) {
	notify("agent.report", { block: BLOCK, role: ROLE, slug: env.REXOMP_SLUG, ...fields }, fallback);
}

// --- inbox (master) -------------------------------------------------------------------------

let masterCtx: Ctx | undefined;
let inboxWatcher: FSWatcher | undefined;
const inbox = new MasterInbox(INBOX, BLOCK, MEMORY);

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
	const ctx = masterCtx;
	if (!ctx) return;
	inbox.deliver(sink(pi), ctx.isIdle?.() ?? false);
	if (inbox.deliverRequested() && inbox.held() > 0) {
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
		if (message.method === "inbox.available") deliver(pi);
		else if (message.method === "memory.changed") reinjectIndex(pi);
	};
	send(line("subscribe", { topics: ["inbox", "memory"], master: BLOCK }, 2));
}

function startMaster(pi: Api, ctx: Ctx) {
	masterCtx = ctx;
	const file = ctx.sessionManager?.getSessionFile?.();
	notify("master.register", { id: BLOCK, block: BLOCK, pid: process.pid, omp_session_file: file }, true);
	let transcript = "";
	try {
		if (file) transcript = readFileSync(file, "utf8");
	} catch {}
	inbox.recover(transcript);
	// Opening never starts a turn (inbox.on_open = "hold"): what was waiting joins the context.
	if (env.REXOMP_INBOX_ON_OPEN !== "deliver") {
		const held = inbox.hold(sink(pi));
		if (held > 0) {
			try {
				pi.sendMessage(
					{
						customType: "rexomp-notice",
						content: `rexomp: ${held} pending message${held === 1 ? "" : "s"} held for your next message (i in the dashboard hands ${held === 1 ? "it" : "them"} over now)`,
						display: true,
						excludeFromContext: true,
					},
					{},
				);
			} catch {}
		}
	}
	// What's new and update warnings (§20.3): drawn dim, never in context, never a turn.
	const notices = env.REXOMP_NOTICES;
	delete env.REXOMP_NOTICES;
	if (notices) {
		try {
			pi.sendMessage({ customType: NOTICE, content: notices, display: true, excludeFromContext: true }, {});
		} catch {}
	}
	subscribe(pi);
	deliver(pi);
	if (inboxWatcher) return;
	try {
		mkdirSync(join(INBOX, "new"), { recursive: true });
		mkdirSync(join(INBOX, "held", BLOCK), { recursive: true });
		inboxWatcher = watch(join(INBOX, "new"), () => {
			try {
				deliver(pi);
			} catch {}
		});
		watch(join(INBOX, "held", BLOCK), (_kind, name) => {
			try {
				if (name === DELIVER) deliver(pi);
			} catch {}
		});
	} catch {}
	// fs.watch can miss events, and the core can restart: sweep and resubscribe now and then.
	ctx.setInterval?.(() => {
		deliver(pi);
		if (!socket) subscribe(pi);
	}, SWEEP_MS);
}

// --- ask: end-of-turn diff of the main checkout ---------------------------------------------

function repoSnapshot(root: string): Map<string, string> {
	const snap = new Map<string, string>();
	const out = execFileSync("git", ["-C", root, "status", "--porcelain=v1", "-z", "-uall"], { encoding: "utf8", timeout: 5000 });
	const entries = out.split("\0");
	for (let i = 0; i < entries.length; i++) {
		const entry = entries[i];
		if (entry.length < 4) continue;
		const status = entry.slice(0, 2);
		const file = entry.slice(3);
		// A rename or copy is followed by its source path.
		if (status[0] === "R" || status[0] === "C") i++;
		let hash = "-";
		try {
			const abs = join(root, file);
			if (statSync(abs).isFile()) hash = createHash("sha1").update(readFileSync(abs)).digest("hex");
		} catch {}
		snap.set(file, `${status}:${hash}`);
	}
	return snap;
}

function diffWarning(pi: Api, root: string) {
	let baseline: Map<string, string> | undefined;
	let lastWarned = "";
	pi.on("session_start", (_event, ctx) => {
		if (ctx.agent?.kind !== "main") return;
		try {
			baseline = repoSnapshot(root);
		} catch {}
	});
	pi.on("agent_end", (_event, ctx) => {
		if (ctx.agent?.kind !== "main" || !baseline) return;
		let now: Map<string, string>;
		try {
			now = repoSnapshot(root);
		} catch {
			return;
		}
		const base = baseline;
		const files = [...new Set([...base.keys(), ...now.keys()])].filter(f => base.get(f) !== now.get(f)).sort();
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
	});
}

// --- plugin commands ------------------------------------------------------------------------

/** `/rx-<plugin>-<name>` (§16.3): from the cache at once, so omp never waits; the cache is then
 * refreshed in the background, and new commands register live. */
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
		const child = spawn(BIN, args, { detached: true, stdio: "ignore" });
		child.on("error", () => {});
		child.unref();
	} catch {}
}

export default function rexomp(pi: Api) {
	if (!ROLE || !STATE || !BLOCK) return;
	const root = env.REXOMP_ROOT_PATH;

	pi.on("tool_call", (event, ctx) => {
		const input = event.input ?? {};
		const reason = guard(event.toolName ?? "", input, {
			role: ROLE,
			root,
			memory: MEMORY,
			cwd: ctx.cwd ?? process.cwd(),
			slug: env.REXOMP_SLUG,
			config: env.REXOMP_CONFIG_DIR,
			ompDir: env.HOME ? join(env.HOME, ".omp") : undefined,
		});
		if (reason) return { block: true, reason };
		if (event.toolName !== "bash") return;
		const command = termRewrite(input, BIN, env);
		return command ? { input: { ...input, command } } : undefined;
	});
	if ((ROLE === "ask" || ROLE === "setup" || ROLE === "dashboard") && root) diffWarning(pi, root);
	pluginSlashCommands(pi);
	pi.registerMessageRenderer?.(NOTICE, message => ({
		render: width => dimRows(String(message.content), width),
		isTranscriptBlockCompact: () => true,
	}));

	let respawnNote = env.REXOMP_RESPAWN_NOTE;
	pi.on("session_start", (_event, ctx) => {
		if (ctx.agent?.kind !== "main") return;
		if (ROLE === "master") startMaster(pi, ctx);
		const file = ctx.sessionManager?.getSessionFile?.();
		if (ROLE === "rexomp_tab" && file) report({ transcript: file }, true);
		// A reopened rexompTab resumes silently: the note is context for its next turn.
		if (ROLE === "rexomp_tab" && respawnNote) {
			try {
				pi.sendMessage({ customType: "rexomp-respawn", content: respawnNote, display: false, attribution: "agent" }, { deliverAs: "nextTurn" });
			} catch {}
			respawnNote = undefined;
		}
	});

	pi.on("agent_start", (_event, ctx) => {
		const agent = ctx.agent;
		if (agent?.kind === "main") {
			if (ROLE === "master") inbox.release();
			report({ state: "working" });
			return;
		}
		const sessionId = ctx.sessionManager?.getSessionId?.();
		const file = ctx.sessionManager?.getSessionFile?.();
		if (agent?.kind !== "sub" || agent.name === "advisor" || !sessionId || !file || viewers.has(sessionId)) return;
		viewers.add(sessionId);
		detached(["pane", "open", "--kind", "agent", "--label", sentenceCase(agent.id), "--key", sessionId, "--", BIN, "view", file, "--done-key", sessionId]);
	});

	const finish = (_event: unknown, ctx: Ctx) => {
		if (ctx.agent?.kind === "main") {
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
	});
}
