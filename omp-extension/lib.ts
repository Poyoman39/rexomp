// Pure helpers of the rexomp extension: no IO beyond resolving paths, so `bun test` covers them.
import { existsSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

export const quote = (s: string) => `'${s.replaceAll("'", `'\\''`)}'`;

// `FixLoginRedirect` -> `Fix login redirect`, `APIClient` -> `API client`: all-caps runs stay whole.
export function sentenceCase(id: string): string {
	const words = id.match(/[A-Z]+(?![a-z])|[A-Z]?[a-z]+|\d+/g);
	if (!words) return id;
	return words
		.map((word, i) => {
			if (word.length > 1 && word === word.toUpperCase()) return word;
			return i === 0 ? word[0].toUpperCase() + word.slice(1).toLowerCase() : word.toLowerCase();
		})
		.join(" ");
}

// The path with its longest existing prefix resolved through symlinks (`/tmp` is `/private/tmp` on macOS).
function realPath(path: string): string {
	let head = path;
	const tail: string[] = [];
	while (!existsSync(head) && dirname(head) !== head) {
		tail.unshift(head.slice(dirname(head).length + 1));
		head = dirname(head);
	}
	try {
		head = realpathSync(head);
	} catch {}
	return join(head, ...tail);
}

// omp internal URLs that never name a file of the working tree.
const INTERNAL_SCHEMES: Record<string, true> = {
	local: true,
	agent: true,
	history: true,
	proc: true,
	skill: true,
	omp: true,
	mcp: true,
	help: true,
	issue: true,
	pr: true,
	ssh: true,
};

/** Whether `path` (relative to `cwd`) names `root` or something under it. */
export function insideRoot(path: string, root: string, cwd = root): boolean {
	let p = path.trim();
	const scheme = /^([a-z][a-z0-9+.-]*):\/\//i.exec(p)?.[1]?.toLowerCase();
	if (scheme === "file") {
		try {
			p = fileURLToPath(p);
		} catch {
			return true;
		}
	} else if (scheme && Object.hasOwn(INTERNAL_SCHEMES, scheme)) {
		return false;
	}
	p = p.replace(/^~(?=$|\/)/, homedir());
	// A glob names the files under its static prefix.
	const glob = p.search(/[*?[{]/);
	if (glob >= 0) p = p.slice(0, glob);
	const abs = realPath(resolve(cwd, p || "."));
	const r = realPath(root);
	return abs === r || abs.startsWith(r + sep);
}

/** Files a file-writing tool call targets; undefined for tools that do not write files. */
export function writeTargets(tool: string, input: Record<string, unknown>): string[] | undefined {
	const str = (v: unknown) => (typeof v === "string" && v.trim() ? [v] : []);
	switch (tool) {
		case "write":
			return str(input.path);
		case "edit": {
			const text = typeof input.input === "string" ? input.input : "";
			const headers = [...text.matchAll(/^\[(.+)#[0-9A-Za-z]{4}\]\s*$/gm)].map(m => m[1]);
			const moves = [...text.matchAll(/^MV\s+(.+?)\s*$/gm)].map(m => m[1].replace(/^(["'])(.*)\1$/, "$2"));
			return [...str(input.path), ...headers, ...moves];
		}
		case "ast_edit": {
			const paths = Array.isArray(input.paths) ? input.paths : [input.paths ?? input.path];
			return paths
				.flatMap(p => (typeof p === "string" ? p.split(";") : []))
				.filter(p => p.trim() && !p.trim().startsWith("!"));
		}
		case "generate_image":
			return [...str(input.path), ...str(input.output), ...str(input.outputPath)];
		case "lsp": {
			// A rename or an applied code action rewrites files across the file's workspace (the cwd if none).
			const action = String(input.action ?? "");
			const query = String(input.query ?? "");
			const writes =
				((action === "rename" || action === "rename_file") && input.apply !== false) ||
				(action === "code_actions" && input.apply === true) ||
				(action === "request" && /applyEdit|executeCommand|rename/i.test(query));
			if (!writes) return undefined;
			const file = str(input.file).filter(f => f !== "*");
			return file.length ? file : ["."];
		}
		default:
			return undefined;
	}
}

interface GuardScope {
	role: string;
	/** The main checkout (§14.4, P10). */
	root?: string;
	/** `$REXOMP_STATE/memory`: written only through `rexomp memory`. */
	memory: string;
	cwd: string;
	slug?: string;
	/** A child rexompTab's parent: its summary is `summaries/<parent>/<slug>.md` (§7.7). */
	parent?: string;
	/** `$XDG_CONFIG_HOME/rexomp`: changed only through `rexomp config set` and `project script set`. */
	config?: string;
	/** omp's own config dir, which the setup agent never edits. */
	ompDir?: string;
}

/** Why a write tool call is refused, or undefined when it may run. */
export function guard(tool: string, input: Record<string, unknown>, scope: GuardScope): string | undefined {
	if (tool === "bash" && /(^|[\s;&|(])rex\s+split\b/.test(String(input.command ?? ""))) {
		return "rexomp: never open panes with rex split; run the command with a named bash call (the bash tool's name parameter) and rexomp opens it in its command column.";
	}
	const targets = writeTargets(tool, input);
	if (!targets) return undefined;
	const repoGuarded =
		(scope.role === "master" || scope.role === "ask" || scope.role === "trigger" || scope.role === "setup") && scope.root;
	if (!targets.length && tool !== "generate_image" && (repoGuarded || scope.role === "dashboard")) {
		return `rexomp ${scope.role}: cannot tell which files this ${tool} writes; refused.`;
	}
	const own =
		scope.role === "rexomp_tab" && scope.slug
			? join(scope.memory, "summaries", ...(scope.parent ? [scope.parent] : []), `${scope.slug}.md`)
			: undefined;
	const memory = targets.filter(t => insideRoot(t, scope.memory, scope.cwd) && !(own && insideRoot(t, own, scope.cwd)));
	if (memory.length) {
		return `rexomp: memory is written with rexomp memory put (keeps concurrent masters consistent): ${memory.join(", ")}`;
	}
	if (scope.role === "dashboard") {
		// The dashboard agent writes its staged definition and source scripts, and nothing else.
		const allowed = scope.config ? [join(scope.config, "dashboard", ".staging"), join(scope.config, "sources")] : [];
		const outside = targets.filter(t => !allowed.some(dir => insideRoot(t, dir, scope.cwd)));
		return outside.length
			? `rexomp dashboard: only the staged definition (${allowed[0] ?? "dashboard/.staging"}) and source scripts (${allowed[1] ?? "sources/"}) may be written; refused: ${outside.join(", ")}. Run rexomp dashboard check, then apply.`
			: undefined;
	}
	const config = scope.config ? targets.filter(t => insideRoot(t, scope.config!, scope.cwd)) : [];
	if (config.length) {
		return `rexomp: rexomp's config and project scripts change only through rexomp config set|unset|add|remove|undo and project script set|rm (validated, with history; /rx-config does it): ${config.join(", ")}`;
	}
	if (scope.role === "setup" && scope.ompDir) {
		const omp = targets.filter(t => insideRoot(t, scope.ompDir!, scope.cwd));
		if (omp.length) {
			return `rexomp setup: never edit omp's own config (${omp.join(", ")}); print the exact lines for the user to add instead.`;
		}
	}
	if (!repoGuarded) return undefined;
	const inside = targets.filter(t => insideRoot(t, scope.root!, scope.cwd));
	if (!inside.length) return undefined;
	switch (scope.role) {
		case "master":
			return `rexomp master: no changes in the main checkout (${inside.join(", ")}); code changes go to a rexompTab (/rx-spawn).`;
		case "setup":
			return `rexomp setup: never write the repository (${inside.join(", ")}); rexomp's settings live in its config dir, changed with rexomp config set and project script set.`;
		case "trigger":
			return `rexomp trigger: the trigger agent never writes the main checkout (${inside.join(", ")}). It edits only its PR's worktree; without one it is read-only (scratch files under /tmp).`;
		default:
			return `rexomp ask: no code changes in the main checkout (${inside.join(", ")}). Write scratch files under /tmp; a code change needs a rexompTab (/rx-spawn).`;
	}
}

/** Variables a service pane needs: omp's launch broker does not pass this process's environment. */
export function forwarded(env: Record<string, string | undefined>): string[] {
	return Object.keys(env)
		.filter(k => (k === "PATH" || k === "REX_BLOCK" || k.startsWith("REXOMP_")) && env[k])
		.sort();
}

const SHOWN_HERE = ["REXOMP_NOTICES", "REXOMP_NATIVE_REFUSAL", "REXOMP_NATIVE_SUBAGENTS"];

/** The forwarded variables as omp launched this process, minus the texts only this process shows. */
export function launchEnv(env: Record<string, string | undefined>): Record<string, string> {
	return Object.fromEntries(forwarded(env).filter(k => !SHOWN_HERE.includes(k)).map(k => [k, env[k]!]));
}

/** A named bash call becomes a service pane: `term` runs the command under the pty runner (§14.3). */
export function termRewrite(
	input: Record<string, unknown>,
	bin: string,
	env: Record<string, string | undefined>,
): string | undefined {
	if (typeof input.name !== "string" || !input.name) return undefined;
	if (typeof input.command !== "string" || input.command.includes(`${quote(bin)} term `)) return undefined;
	const assignments = forwarded(env).map(k => `${k}=${quote(env[k]!)}`);
	return `env ${assignments.join(" ")} ${quote(bin)} term --label ${quote(input.name)} -- ${quote(input.command)}`;
}

/** A plugin's omp command (`[[omp_commands]]`), as `rexomp plugin omp-commands` lists it. */
interface PluginCommand {
	plugin: string;
	name: string;
	description: string;
	template: string;
}

/** The plugin commands in `text` (JSON); only `rx-` names, since every rexomp command has it. */
export function pluginCommands(text: string): PluginCommand[] {
	let list: unknown;
	try {
		list = JSON.parse(text);
	} catch {
		return [];
	}
	if (!Array.isArray(list)) return [];
	return list.filter(
		(c): c is PluginCommand =>
			typeof c?.name === "string" && /^rx-[a-z0-9-]+$/.test(c.name) && typeof c.template === "string",
	);
}

/** What a plugin command sends: its template, then what the user typed after it. */
export function commandPrompt(template: string, args: string): string {
	const extra = args.trim();
	return extra ? `${template}\n\n${extra}` : template;
}

export interface InboxMessage {
	id: string;
	kind: string;
	from: string;
	text: string;
	ref?: string;
}

/** The text an agent receives; recovery finds `REXOMP-PING <id>` in its transcript (§6.4). In a
 * rexompTab's inbox (`tab`), the sender is named: its parent (`from = parent:<slug>`), the master (`from = master`), a trigger
 * (`from = trigger:<id>`) or a child. In the masters', an ask agent (`from = ask` or `ask:<id>`) is
 * named with its request file, and a trigger agent's report (`from = trigger` or `trigger:<id>`) with its trigger.
 * A subagent's answer (`kind = sub`) and its caller's follow-up (`from = caller`) are named in every inbox. */
export function pingText(message: InboxMessage, memory: string, tab = false): string {
	const target = message.ref && (/^[a-z]+:\/\//.test(message.ref) ? message.ref : join(memory, message.ref));
	const ref = target ? ` (${target})` : "";
	const parent = message.from.startsWith("parent:") ? message.from.slice("parent:".length) : undefined;
	const trigger = message.from.startsWith("trigger:") ? message.from.slice("trigger:".length) : undefined;
	const triggerAgent = message.kind !== "report" ? undefined : message.from === "trigger" ? "" : trigger;
	const ask = message.from === "ask" ? "" : message.from.startsWith("ask:") ? message.from.slice("ask:".length) : undefined;
	const request = ask ? ` ${ask} (its request: ${join(dirname(memory), "asks", `${ask}.md`)})` : "";
	const own = message.kind === "sub" ? ` from your subagent ${message.from}` : message.from === "caller" ? " from your caller" : undefined;
	const sender = own ?? (tab
		? parent
			? ` from your parent tab ${parent}`
			: message.from === "master"
				? " from the master"
				: trigger !== undefined
					? ` from trigger ${trigger}`
					: ` from your child tab ${message.from}`
		: triggerAgent !== undefined
			? ` from trigger agent${triggerAgent ? ` ${triggerAgent}` : ""}`
			: ask === undefined
				? ""
				: ` from ask${request}`);
	return `REXOMP-PING ${message.id} ${message.kind}${sender}: ${message.text}${ref}`;
}

/** The memory index for the master's context, capped (§6.3, OQ-6). */
export function capIndex(index: string, max = 2048): string {
	if (index.length <= max) return index;
	const cut = index.lastIndexOf("\n", max);
	return `${index.slice(0, cut > 0 ? cut : max)}\n… (index truncated; read README.md in the memory dir)`;
}

/** File metadata the end-of-turn diff compares: a change of either marks the file changed. */
interface FileStamp {
	size: number;
	mtimeMs: number;
}

/** `git status --porcelain=v1 -z` as `path -> status:size:mtime`; `stat` is undefined for a gone path. */
export function statusSnapshot(porcelain: string, stat: (file: string) => FileStamp | undefined): Map<string, string> {
	const snap = new Map<string, string>();
	const entries = porcelain.split("\0");
	for (let i = 0; i < entries.length; i++) {
		const entry = entries[i];
		if (entry.length < 4) continue;
		const status = entry.slice(0, 2);
		const file = entry.slice(3);
		// A rename or copy is followed by its source path.
		if (status[0] === "R" || status[0] === "C") i++;
		const stamp = stat(file);
		snap.set(file, stamp ? `${status}:${stamp.size}:${stamp.mtimeMs}` : `${status}:-`);
	}
	return snap;
}

/** The files whose entry differs between two snapshots, sorted. */
export function changedFiles(base: Map<string, string>, now: Map<string, string>): string[] {
	return [...new Set([...base.keys(), ...now.keys()])].filter(f => base.get(f) !== now.get(f)).sort();
}

/** A display-only notice (§20.3): word-wrapped to `width` columns, each row dim. */
export function dimRows(text: string, width: number): string[] {
	const max = Math.max(width, 1);
	const rows: string[] = [];
	for (const line of text.split("\n")) {
		let row = "";
		for (const word of line.split(" ")) {
			if (row && row.length + 1 + word.length > max) {
				rows.push(row);
				row = "";
			}
			row = row ? `${row} ${word}` : word;
			while (row.length > max) {
				rows.push(row.slice(0, max));
				row = row.slice(max);
			}
		}
		rows.push(row);
	}
	return rows.map(row => `\x1b[2m${row}\x1b[22m`);
}

/** The subagent types rexomp gave omp at launch, by name. */
export type Natives = ReadonlyMap<string, { model?: string }>;

export function parseNatives(text: string | undefined): Natives {
	return new Map(Object.entries(text ? JSON.parse(text) : {}));
}

/** What to answer a `task` call: `refusal` when it starts a type that is off, and no model or effort of the
 * call's own for a type that has its own. */
export function judgeTask(input: Record<string, unknown>, natives: Natives, refusal: string | undefined) {
	const isOurs = (item: Record<string, unknown>) => natives.has(typeof item.agent === "string" ? item.agent : "task");
	const items: Record<string, unknown>[] = Array.isArray(input.tasks) ? input.tasks : [input];
	if (refusal && !items.every(isOurs)) return { block: true, reason: refusal };
	if (!items.some(item => isOurs(item) && ("model" in item || "effort" in item))) return undefined;
	const kept = items.map(item => {
		if (!isOurs(item)) return item;
		const { model: _model, effort: _effort, ...own } = item;
		return own;
	});
	return { input: Array.isArray(input.tasks) ? { ...input, tasks: kept } : kept[0] };
}

/** Why a subagent may not start, whatever starts it. omp would run one whose model it does not find on the
 * caller's. */
export function judgeSpawn(
	agent: string,
	patterns: readonly string[],
	natives: Natives,
	refusal: string | undefined,
	resolve: ((model: string) => unknown) | undefined,
): string | undefined {
	const ours = natives.get(agent);
	if (!ours) return refusal;
	if (!ours.model || !resolve || patterns.some(resolve)) return undefined;
	return `rexomp: omp has no model ${ours.model}, which subagents.${agent}.model names, or is not signed in to it. The subagent did not start. Tell the user, and do not start another one in its place.`;
}
