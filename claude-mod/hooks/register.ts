import type { Child, EngineInterface, On } from "claude-code";
import {
	applyTask,
	buildGuardArgs,
	buildPluginPrompt,
	buildServiceCommand,
	buildSubagentTranscript,
	buildTodo,
	capIndex,
	adaptCommand,
	fillArguments,
	formatDiffWarning,
	formatHeldNotice,
	formatLine,
	buildInboxDir,
	isSameOwner,
	listChangedFiles,
	listOwners,
	parseCommand,
	parsePings,
	parsePluginCommands,
	parseRepoStatus,
	toRecord,
	type Owner,
	type Ping,
	type PluginCommand,
	type RepoState,
	type Task,
} from "./lib.ts";

type Dollar = EngineInterface;

interface Scope {
	role: string;
	state: string;
	block: string;
	bin: string;
	slug?: string;
	/** A subagent's own id. */
	sub?: string;
	/** Whose inboxes this session delivers. */
	owners: readonly Owner[];
	/** The main checkout, for the roles that must not change it. */
	watchedRoot?: string;
	newDirs: readonly string[];
	heldDirs: readonly string[];
	/** The answer to a call of Claude Code's own subagent tool, when it is off. */
	nativeRefusal?: string;
	/** The subagent types rexomp gave Claude Code at launch: each has its own model and effort. */
	natives: ReadonlySet<string>;
	pid?: number;
	/** `/background` moves the session out of the block to Claude Code's daemon, with the block's environment. */
	isBackground: boolean;
	pluginRoot: string;
	onOpen?: string;
	notices?: string;
	respawnNote?: string;
}

interface Queued {
	text: string;
	fallback?: () => Promise<void>;
}

const COMMANDS = ["rx-spawn", "rx-wrap", "rx-ask", "rx-respawn", "rx-reinit", "rx-dashboard", "rx-config"] as const;
const READ_ONLY_ROLES: readonly string[] = ["ask", "trigger", "setup", "dashboard"];
const SWEEP_MS = 15_000;
const QUEUE_MAX = 100;
const RETRY_MS = 1000;
const UNREAD_MS = 120_000;
const GUARD_FAILED = "rexomp: the write guard could not run; refused.";
const HAND_OVER = "Handle the rexomp messages above (REXOMP-PING).";

let scoping: Promise<Scope | undefined> | undefined;
let link: Promise<Child | undefined> | undefined;
let connected = false;
let queue: readonly Queued[] = [];
let retryAt = 0;
let inboxStarted = false;
let sweeping = false;
let noticesShown = false;
let respawnNoted = false;
let retry: readonly Ping[] = [];
/** When each ping not yet in a turn was claimed, by id. */
const claimedAt = new Map<string, number>();
let idleSince = Date.now();
/** The transcript recorded for this session. */
let transcript = "";
let delivering: Promise<void> = Promise.resolve();
let lastIndex = "";
let tasks: readonly Task[] = [];
let baseline: Promise<RepoState | undefined> | undefined;
let checks: Promise<void> = Promise.resolve();
let checkPending = false;
let lastWarned = "";
let pluginCommands: ReadonlyMap<string, PluginCommand> = new Map();
const viewers = new Set<string>();
const viewerSteps = new Map<string, Promise<void>>();
/** Original commands of the Bash calls now running as a service, by `tool_use_id`. */
const services = new Map<string, string>();

async function readScope($: Dollar): Promise<Scope | undefined> {
	const role = (await $.env.get("REXOMP_ROLE")) ?? "";
	const state = (await $.env.get("REXOMP_STATE")) ?? "";
	const block = (await $.env.get("REX_BLOCK")) ?? "";
	if (!role || !state || !block) return undefined;
	const slug = await $.env.get("REXOMP_SLUG");
	const sub = await $.env.get("REXOMP_SUB");
	const isCaller = Boolean(await $.env.get("REXOMP_SUBAGENTS"));
	const owners = listOwners({ role, block, slug, sub, isCaller });
	const inboxes = owners.map(owner => buildInboxDir(state, owner));
	const hookEnv = await $.process.hookEnv().catch(() => undefined);
	const pid = Number(hookEnv?.CLAUDE_PID);
	return {
		role,
		state,
		block,
		bin: (await $.env.get("REXOMP_BIN")) || "rexomp",
		slug,
		sub,
		owners,
		watchedRoot: READ_ONLY_ROLES.includes(role) ? await $.env.get("REXOMP_ROOT_PATH") : undefined,
		newDirs: inboxes.map(inbox => `${inbox}/new`),
		heldDirs: inboxes.map(inbox => `${inbox}/held/${block}`),
		nativeRefusal: await $.env.get("REXOMP_NATIVE_REFUSAL"),
		natives: new Set(Object.keys(JSON.parse((await $.env.get("REXOMP_NATIVE_SUBAGENTS")) || "{}"))),
		pid: Number.isInteger(pid) ? pid : undefined,
		isBackground: (await $.env.get("CLAUDE_CODE_SESSION_KIND")) === "bg",
		pluginRoot: hookEnv?.CLAUDE_PLUGIN_ROOT || $.plugin.root,
		onOpen: await $.env.get("REXOMP_INBOX_ON_OPEN"),
		notices: await $.env.get("REXOMP_NOTICES"),
		respawnNote: await $.env.get("REXOMP_RESPAWN_NOTE"),
	};
}

function loadScope($: Dollar): Promise<Scope | undefined> {
	scoping ??= readScope($);
	return scoping;
}

/** The scope of the block's own session: a background one only keeps the guards. */
async function loadOwnScope($: Dollar): Promise<Scope | undefined> {
	const s = await loadScope($);
	return s?.isBackground ? undefined : s;
}

function runExt($: Dollar, s: Scope, method: string, params: unknown): Promise<void> {
	return $.process.run([s.bin, "_ext", method, JSON.stringify(params)]).then(
		() => undefined,
		() => undefined,
	);
}

async function dropLink() {
	link = undefined;
	if (connected) {
		connected = false;
		return;
	}
	retryAt = Date.now() + RETRY_MS;
	const pending = queue;
	queue = [];
	await Promise.all(pending.map(queued => queued.fallback?.()));
}

async function handleLine($: Dollar, s: Scope, text: string) {
	const message: unknown = JSON.parse(text);
	if (!message || typeof message !== "object") return;
	const method = "method" in message ? message.method : undefined;
	const params = "params" in message ? message.params : undefined;
	const named: Owner = toRecord(params);
	if (method === "inbox.available" && s.owners.some(owner => isSameOwner(owner, named))) scheduleDelivery($, s);
	else if (method === "memory.changed") await reinjectIndex($, s);
}

async function pumpLink($: Dollar, s: Scope, token: Child, buffer: string): Promise<void> {
	const piece = await $.process.read({ token }).catch(() => undefined);
	if (!piece || "exit" in piece) {
		await dropLink();
		return;
	}
	if (!("text" in piece) || piece.stream !== "stdout") {
		void pumpLink($, s, token, buffer);
		return;
	}
	const lines = `${buffer}${piece.text}`.split("\n");
	const complete = lines.slice(0, -1);
	if (complete.length > 0 && !connected) {
		connected = true;
		const pending = queue;
		queue = [];
		await Promise.all(pending.map(queued => $.process.send({ token, text: queued.text }))).catch(() => undefined);
	}
	for (const text of complete) await handleLine($, s, text).catch(() => undefined);
	void pumpLink($, s, token, lines.at(-1) ?? "");
}

async function startLink($: Dollar, s: Scope): Promise<Child | undefined> {
	try {
		const { token } = await $.process.open({ argv: [s.bin, "_link"] });
		const hello = {
			protocol: { major: 2, minor: 2 },
			client: { kind: "ext", version: "1", pid: s.pid, role: s.role, block: s.block },
		};
		await $.process.send({ token, text: formatLine("hello", hello, 1) });
		void pumpLink($, s, token, "");
		return token;
	} catch {
		await dropLink();
		return undefined;
	}
}

function openLink($: Dollar, s: Scope): Promise<Child | undefined> {
	if (link) return link;
	if (Date.now() < retryAt) return Promise.resolve(undefined);
	link = startLink($, s);
	return link;
}

function send($: Dollar, token: Child, text: string, fallback?: () => Promise<void>) {
	if (connected) {
		void $.process.send({ token, text }).catch(() => undefined);
		return;
	}
	queue = [...queue, { text, fallback }].slice(-QUEUE_MAX);
}

async function notify($: Dollar, s: Scope, method: string, params: unknown, fallback = false) {
	const recorder = fallback ? () => runExt($, s, method, params) : undefined;
	const token = await openLink($, s);
	if (token) send($, token, formatLine(method, params), recorder);
	else await recorder?.();
}

function report($: Dollar, s: Scope, fields: Record<string, unknown>, fallback = false): Promise<void> {
	return notify($, s, "agent.report", { block: s.block, role: s.role, slug: s.slug, ...fields }, fallback).catch(
		() => undefined,
	);
}

async function subscribe($: Dollar, s: Scope) {
	const token = await openLink($, s);
	if (!token) return;
	const role = s.role === "master" ? { topics: ["inbox", "memory"], master: s.block } : { topics: ["inbox"] };
	const params = Object.assign(role, ...s.owners);
	send($, token, formatLine("subscribe", params, 2));
}

function runInbox($: Dollar, s: Scope, args: readonly string[]) {
	return $.process.run([s.bin, "_inbox", ...args]);
}

function appendNote($: Dollar, text: string): Promise<boolean> {
	return $.session.append({ message: { type: "user", content: [{ type: "text", text }] } }).then(
		appended => !appended.deny,
		() => false,
	);
}

async function claimPings($: Dollar, s: Scope): Promise<Ping[]> {
	const claimed = await runInbox($, s, ["claim"]);
	const pings = claimed.exitCode === 0 ? parsePings(claimed.stdout) : [];
	for (const ping of pings) claimedAt.set(ping.id, Date.now());
	return pings;
}

function enqueue($: Dollar, step: () => Promise<void>) {
	$.clock.after(1, () => {
		delivering = delivering.then(step).catch(() => undefined);
	});
}

function scheduleDelivery($: Dollar, s: Scope) {
	if (inboxStarted) enqueue($, () => deliverPings($, s));
}

async function submitPings($: Dollar, s: Scope, pings: readonly Ping[]) {
	for (const ping of pings) {
		const entered = await $.prompt.submit({ text: ping.text, asUser: true }).catch(() => undefined);
		if (entered && !entered.drop) {
			claimedAt.delete(ping.id);
			await runInbox($, s, ["done", ping.id]);
		} else retry = [...retry, ping];
	}
}

async function hasHeld($: Dollar, s: Scope): Promise<boolean> {
	const entries = await Promise.all(s.heldDirs.map(dir => $.fs.list(dir).catch(() => [])));
	return entries.flat().some(entry => entry.name.endsWith(".json"));
}

async function handOver($: Dollar, s: Scope) {
	const asked = await Promise.all(s.heldDirs.map(dir => $.fs.exists(`${dir}/.deliver`)));
	if (!asked.includes(true)) return;
	const requested = await runInbox($, s, ["requested"]);
	if (requested.exitCode !== 0 || !(await hasHeld($, s))) return;
	await $.prompt.submit({ text: HAND_OVER, asUser: true }).catch(() => undefined);
}

async function deliverPings($: Dollar, s: Scope) {
	await submitPings($, s, await claimPings($, s));
	await handOver($, s);
}

async function retryPings($: Dollar, s: Scope) {
	const pending = retry;
	retry = [];
	await submitPings($, s, pending);
}

async function holdPings($: Dollar, s: Scope) {
	const pings = await claimPings($, s);
	let held: readonly string[] = [];
	for (const ping of pings) {
		if (await appendNote($, ping.text)) {
			claimedAt.delete(ping.id);
			held = [...held, ping.id];
		} else retry = [...retry, ping];
	}
	if (held.length === 0) return;
	await runInbox($, s, ["hold", ...held]);
	$.ui.log(formatHeldNotice(held.length, s.role !== "master"));
}

async function reinjectIndex($: Dollar, s: Scope) {
	const readme = await $.fs.read(`${s.state}/memory/README.md`).catch(() => undefined);
	if (readme === undefined) return;
	const index = capIndex(readme);
	if (index === lastIndex) return;
	lastIndex = index;
	await appendNote($, `rexomp memory index, updated:\n\n${index}`);
}

/** A ping Claude Code took and no turn showed is logged once. */
async function logUnread($: Dollar, s: Scope) {
	const before = Date.now() - UNREAD_MS;
	if (idleSince > before) return;
	const ids = [...claimedAt].filter(([, at]) => at < before).map(([id]) => id);
	if (ids.length === 0) return;
	for (const id of ids) claimedAt.delete(id);
	await runInbox($, s, ["unread", ...ids]);
}

/** Like the masters, these are reopened on their session after a restart of Rex. */
const REOPENED = ["rexomp_tab", "ask", "setup", "dashboard", "trigger"];

/** Records the conversation's transcript, for resume and the dashboard. */
async function recordSession($: Dollar, s: Scope) {
	if (s.role === "master") {
		await notify($, s, "master.register", { id: s.block, block: s.block, pid: s.pid, session_file: transcript || undefined }, true);
	}
	if (!transcript) return;
	if (REOPENED.includes(s.role)) await report($, s, { transcript }, true);
	if (s.role === "sub") {
		const session = transcript.split("/").at(-1)?.replace(/\.jsonl$/, "");
		await report($, s, { transcript, session, sub: s.sub }, true);
	}
}

/** The pings the new conversation lacks reach it: those held are held again, the others are delivered. */
async function movePings($: Dollar, s: Scope) {
	const held = await hasHeld($, s);
	retry = [];
	await runInbox($, s, ["recover", "--transcript", transcript]);
	if (held) await holdPings($, s);
	if (lastIndex) {
		lastIndex = "";
		await reinjectIndex($, s);
	}
	await deliverPings($, s);
}

/** `/clear`, `/resume` and `/branch` change the conversation without a `session.start`, and only
 * `session.info` tells when it is done. Returns whether it changed. */
async function followSession($: Dollar, s: Scope): Promise<boolean> {
	if (!transcript) return false;
	const { transcriptPath } = await $.session.info();
	if (!transcriptPath || transcriptPath === transcript) return false;
	transcript = transcriptPath;
	tasks = [];
	if (inboxStarted) enqueue($, () => movePings($, s));
	await recordSession($, s);
	return true;
}

function scheduleFollow($: Dollar, s: Scope) {
	$.clock.after(1, () => {
		void followSession($, s).catch(() => undefined);
	});
}

async function startInbox($: Dollar, s: Scope) {
	if (transcript) await runInbox($, s, ["recover", "--transcript", transcript]);
	if (s.onOpen !== "deliver") await holdPings($, s);
	inboxStarted = true;
	await subscribe($, s);
	scheduleDelivery($, s);
	if (sweeping) return;
	sweeping = true;
	$.clock.every(SWEEP_MS, () => {
		scheduleFollow($, s);
		scheduleDelivery($, s);
		void logUnread($, s).catch(() => undefined);
		if (!link) void subscribe($, s).catch(() => undefined);
	});
}

async function startSession($: Dollar, s: Scope) {
	transcript = (await $.session.info()).transcriptPath ?? "";
	await recordSession($, s);
	if (s.role === "master") {
		await startInbox($, s);
		if (s.notices && !noticesShown) {
			noticesShown = true;
			$.ui.log(s.notices);
		}
	}
	if (s.role === "rexomp_tab" && s.respawnNote && !respawnNoted) {
		respawnNoted = true;
		await appendNote($, s.respawnNote);
	}
	if (s.role !== "master" && s.owners.length > 0) await startInbox($, s);
}

function readCommand($: Dollar, name: string) {
	return $.fs.read(`${$.plugin.root}/rx-commands/${name}.md`).then(parseCommand);
}

async function registerCommands($: Dollar) {
	await Promise.all(
		COMMANDS.map(async name => {
			const template = await readCommand($, name);
			await $.command.register({ name, description: template.description, argumentHint: template.argumentHint });
		}),
	);
}

async function registerPluginCommands($: Dollar, s: Scope) {
	const listed = await $.process.run([s.bin, "plugin", "omp-commands"], { timeoutMs: 10_000 });
	if (listed.exitCode !== 0) return;
	const commands = parsePluginCommands(listed.stdout);
	pluginCommands = new Map(commands.map(command => [command.name, command]));
	await Promise.all(
		commands.map(({ name, description, plugin }) =>
			$.command.register({ name, description: description || `${plugin} plugin` }).catch(() => undefined),
		),
	);
}

/** Runs one agent's pane commands in order: a `done` that overtook its `open` would be lost. */
function queueViewer(agentId: string, step: () => Promise<unknown>): Promise<void> {
	const queued = (viewerSteps.get(agentId) ?? Promise.resolve()).then(step).then(
		() => undefined,
		() => undefined,
	);
	viewerSteps.set(agentId, queued);
	return queued;
}

async function openViewer($: Dollar, s: Scope, agentId: string) {
	const [{ transcriptPath }, agents] = await Promise.all([$.session.info(), $.agent.list().catch(() => [])]);
	if (!transcriptPath) return;
	const agent = agents.find(({ id }) => id === agentId);
	const name = agent?.description || agent?.name || agent?.type || agentId;
	const type = agent?.type ? ["--type", agent.type] : [];
	const view = [s.bin, "view", buildSubagentTranscript(transcriptPath, agentId), "--done-key", agentId];
	await $.process.run([s.bin, "pane", "open", "--kind", "agent", "--label", `Subagent: ${name}`, "--key", agentId, "--harness", "claude", ...type, "--", ...view]);
}

function startViewer($: Dollar, s: Scope, agentId: string) {
	if (viewers.has(agentId)) return;
	viewers.add(agentId);
	void queueViewer(agentId, () => openViewer($, s, agentId));
}

async function endViewer($: Dollar, s: Scope, agentId: string) {
	if (!viewers.delete(agentId)) return;
	await queueViewer(agentId, () => $.process.run([s.bin, "pane", "done", agentId]));
}

async function readRepoState($: Dollar, root: string): Promise<RepoState> {
	const status = await $.process.run(["git", "-C", root, "status", "--porcelain=v1", "-z"]);
	if (status.exitCode !== 0 || status.isStdoutTruncated) throw new Error("git status failed");
	const entries = await Promise.all(
		parseRepoStatus(status.stdout).map(async ({ code, file }) => {
			const stat = await $.fs.stat(`${root}/${file}`).catch(() => undefined);
			return [file, stat ? `${code}:${stat.size}:${stat.mtimeMs}` : `${code}:-`] as const;
		}),
	);
	return new Map(entries);
}

async function warnDiff($: Dollar, role: string, root: string) {
	const base = await baseline;
	if (!base) return;
	const now = await readRepoState($, root);
	const files = listChangedFiles(base, now);
	const state = files.map(file => `${file}=${now.get(file) ?? ""}`).join("\n");
	if (state === lastWarned) return;
	lastWarned = state;
	if (files.length === 0) return;
	const entered = await $.prompt.submit({ text: formatDiffWarning(role, files, base), asUser: true }).catch(() => undefined);
	if (!entered || entered.drop) lastWarned = "";
}

/** Off the turn: git runs in the background and the warning follows when it is done. */
function scheduleDiffCheck($: Dollar, s: Scope) {
	const root = s.watchedRoot;
	if (!root || !baseline || checkPending) return;
	checkPending = true;
	$.clock.after(1, () => {
		checks = checks
			.then(() => {
				checkPending = false;
				return warnDiff($, s.role, root);
			})
			.catch(() => undefined);
	});
}

export function register(on: On) {
	on("tool.call", { tool: ["Agent", "Task"] }, async ($, e, next) => {
		const s = await loadScope($);
		if (s?.natives.has(e.subagent_type ?? "")) {
			const { model: _model, effort: _effort, ...kept } = e;
			return next(kept);
		}
		return s?.nativeRefusal ? { deny: s.nativeRefusal } : next(e);
	});

	on("tool.call", { tool: ["Bash", "Write", "Edit", "NotebookEdit"] }, async ($, e, next) => {
		const s = await loadScope($);
		const args = s && buildGuardArgs(e.tool, e);
		if (!s || !args) return next(e);
		const judged = await $.process.run([s.bin, "_guard", ...args]);
		if (judged.exitCode === 0) return next(e);
		// A usage error exits with 2 as well, but prints no reason on stdout.
		return { deny: (judged.exitCode === 2 && judged.stdout.trim()) || GUARD_FAILED };
	}).catch(($, e, next) => (next.called ? next(e) : { deny: GUARD_FAILED }));

	on("tool.call", async ($, e, next) => {
		const s = await loadOwnScope($);
		if (!s) return next(e);
		if (e.agentId === undefined) {
			void report($, s, { activity: e.tool === "Bash" && e.description ? e.description : e.tool });
		}
		// No pane opens beside a subagent's hidden one.
		const service =
			s.role !== "sub" && e.tool === "Bash" && e.run_in_background === true ? buildServiceCommand(s.bin, e.command, e.description) : undefined;
		if (e.tool === "Bash" && service) services.set(e.tool_use_id, e.command);
		const result = await next(e.tool === "Bash" && service ? { ...e, command: service } : e).finally(() =>
			services.delete(e.tool_use_id),
		);
		if (e.tool === "TaskCreate" || e.tool === "TaskUpdate") {
			const updated = applyTask(tasks, e.tool, e, "result" in result ? result.result : undefined);
			if (updated !== tasks) {
				tasks = updated;
				void report($, s, { todo: buildTodo(tasks) });
			}
		}
		if (e.tool === "Bash" && e.command.includes("gh pr create")) {
			void $.process.run([s.bin, "_pr-refresh"], { timeoutMs: 600_000 }).catch(() => undefined);
		}
		return result;
	});

	// Claude Code judges the rewritten command, which the user's rules do not match: its own verdict on
	// the original stands instead, unless the rewrite was denied or explicitly asked about.
	on("tool.check", { tool: "Bash" }, async ($, e, next) => {
		const rewritten = await next(e);
		const command = e.tool_use_id === undefined ? undefined : services.get(e.tool_use_id);
		if (command === undefined || rewritten.decision === "deny") return rewritten;
		const original = await $.tool.check({ tool: e.tool, input: { ...toRecord(e.input), command } }).catch(() => undefined);
		if (!original) return rewritten;
		if (rewritten.decision !== "ask") return original;
		const explicit = rewritten.rule !== undefined || rewritten.hook !== undefined;
		// An ask this hook makes goes to a person even in auto mode: two plain asks stay Claude Code's.
		const plain = original.decision === "ask" && original.rule === undefined;
		return original.decision !== "deny" && (explicit || plain) ? rewritten : original;
	});

	on("classic.SessionStart", async ($, e, next) => {
		const started = await next(e);
		const s = await loadOwnScope($);
		if (!s) return started;
		if (e.source !== "startup") scheduleFollow($, s);
		if (s.owners.length === 0) return started;
		const dirs = [...s.newDirs, ...s.heldDirs];
		await $.process.run(["mkdir", "-p", ...dirs]).catch(() => undefined);
		return { ...(started ?? {}), watchPaths: [...(started?.watchPaths ?? []), ...dirs] };
	});

	on("classic.FileChanged", async ($, e, next) => {
		const s = await loadOwnScope($);
		const inbox =
			s?.newDirs.some(dir => e.file_path.startsWith(`${dir}/`)) ||
			s?.heldDirs.some(dir => e.file_path === `${dir}/.deliver`);
		if (s && inbox && e.event !== "unlink") scheduleDelivery($, s);
		return next(e);
	});

	on("session.start", async ($, e, next) => {
		const started = await next(e);
		const s = await loadOwnScope($);
		if (!s) return started;
		if (s.watchedRoot) baseline = readRepoState($, s.watchedRoot).catch(() => undefined);
		await registerCommands($).catch(() => undefined);
		$.clock.after(1, () => {
			void registerPluginCommands($, s).catch(() => undefined);
			void startSession($, s).catch(() => undefined);
		});
		return started;
	});

	on("session.end", async ($, e, next) => {
		const s = await loadOwnScope($);
		if (s) await Promise.all([...viewers].map(agentId => endViewer($, s, agentId)));
		return next(e);
	});

	on("command.run", async ($, e, next) => {
		const name = COMMANDS.find(command => command === e.command);
		const plugin = name ? undefined : pluginCommands.get(e.command);
		const s = await loadOwnScope($);
		if (!s) return next(e);
		if (!name && !plugin) {
			const ran = await next(e);
			scheduleFollow($, s);
			return ran;
		}
		const text = plugin
			? buildPluginPrompt(plugin.template, e.args)
			: fillArguments(adaptCommand((await readCommand($, e.command)).body, s.pluginRoot), e.args);
		$.clock.after(1, () => {
			void $.prompt.submit({ text, asUser: true }).catch(() => undefined);
		});
		return {};
	});

	on("turn.start", async ($, e, next) => {
		const s = await loadOwnScope($);
		if (s && e.agentId === undefined) {
			idleSince = Number.POSITIVE_INFINITY;
			if (inboxStarted) {
				// The turn of a new conversation has none of the pings held in the old one.
				void followSession($, s)
					.then(moved => (moved ? undefined : runInbox($, s, ["release"])))
					.catch(() => undefined);
			}
			void report($, s, { state: "working" });
		}
		if (s && e.agentId !== undefined) startViewer($, s, e.agentId);
		return next(e);
	});

	on("turn.complete", async ($, e, next) => {
		const s = await loadOwnScope($);
		if (s && e.agentId === undefined) {
			idleSince = Date.now();
			void report($, s, { state: "idle", activity: "" });
			if (retry.length > 0) enqueue($, () => retryPings($, s));
			scheduleDiffCheck($, s);
		}
		if (s && e.agentId !== undefined) void endViewer($, s, e.agentId);
		return next(e);
	});
}
