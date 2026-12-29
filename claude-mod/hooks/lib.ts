export interface Ping {
	id: string;
	text: string;
}

export interface Task {
	id: string;
	content: string;
	status: string;
}

export interface CommandTemplate {
	description: string;
	argumentHint: string;
	body: string;
}

/** A plugin's slash command, as `rexomp plugin omp-commands` lists it. */
export interface PluginCommand {
	plugin: string;
	name: string;
	description: string;
	template: string;
}

/** Whose inbox, as `inbox.available` names it; none for the masters'. */
export interface Owner {
	tab?: string;
	agent?: string;
	sub?: string;
}

/** What decides which inboxes an agent delivers. */
export interface Reader {
	role: string;
	block: string;
	slug?: string;
	sub?: string;
	/** It was told of subagents when it started. */
	isCaller: boolean;
}

/** Each changed path of a checkout with its git status, size and mtime. */
export type RepoState = ReadonlyMap<string, string>;

export function formatLine(method: string, params: unknown, id?: number): string {
	return `${JSON.stringify({ jsonrpc: "2.0", ...(id === undefined ? {} : { id }), method, params })}\n`;
}

/** The memory index for the master's context, capped (§6.3, OQ-6). */
export function capIndex(index: string, max = 2048): string {
	if (index.length <= max) return index;
	const cut = index.lastIndexOf("\n", max);
	return `${index.slice(0, cut > 0 ? cut : max)}\n… (index truncated; read README.md in the memory dir)`;
}

export function parsePings(stdout: string): Ping[] {
	const list: unknown = JSON.parse(stdout);
	if (!Array.isArray(list)) return [];
	return list.filter((ping): ping is Ping => typeof ping?.id === "string" && typeof ping?.text === "string");
}

export function formatHeldNotice(count: number, tab: boolean): string {
	const tail = tab ? "" : ` (i in the dashboard hands ${count === 1 ? "it" : "them"} over now)`;
	return `rexomp: ${count} pending message${count === 1 ? "" : "s"} held for your next message${tail}`;
}

/** The masters' inbox is shared, so a master told of subagents gets their answers in its block's own, like
 * the agents that have no other. A subagent never reads its caller's. */
export function listOwners({ role, block, slug, sub, isCaller }: Reader): Owner[] {
	const own = isCaller ? [{ agent: block }] : [];
	if (role === "sub") return sub ? [{ sub }] : [];
	if (role === "master") return [{}, ...own];
	if (role === "rexomp_tab" && slug) return [{ tab: slug }];
	return own;
}

export function buildInboxDir(state: string, { tab, agent, sub }: Owner): string {
	const name = tab ? `/tabs/${tab}` : agent ? `/agents/${agent}` : sub ? `/subs/${sub}` : "";
	return `${state}/inbox${name}`;
}

export function isSameOwner(a: Owner, b: Owner): boolean {
	return a.tab === b.tab && a.agent === b.agent && a.sub === b.sub;
}

export function parseCommand(markdown: string): CommandTemplate {
	const match = /^---\n([\s\S]*?)\n---\n?/.exec(markdown);
	const header = match?.[1] ?? "";
	const field = (name: string) => new RegExp(`^${name}:\\s*(.*)$`, "m").exec(header)?.[1]?.trim() ?? "";
	return {
		description: field("description"),
		argumentHint: field("argument-hint"),
		body: match ? markdown.slice(match[0].length) : markdown,
	};
}

export function fillArguments(body: string, args: string): string {
	const words = (args.match(/"[^"]*"|'[^']*'|\S+/g) ?? []).map(word =>
		/^(["']).*\1$/s.test(word) ? word.slice(1, -1) : word,
	);
	return body.replaceAll("$ARGUMENTS", words.join(" "));
}

export function adaptCommand(body: string, pluginRoot: string): string {
	return body
		.replaceAll("skill://rx-cli/wrap.md", `${pluginRoot}/skills/rx-cli/wrap.md`)
		.replaceAll("the `ask` tool", "the AskUserQuestion tool");
}

const PATH_KEYS: Readonly<Record<string, string>> = { Write: "file_path", Edit: "file_path", NotebookEdit: "notebook_path" };

export function buildGuardArgs(tool: string, input: Readonly<Record<string, unknown>>): string[] | undefined {
	if (tool === "Bash") return ["--tool", tool, "--command", String(input.command ?? ""), "--agent", "claude"];
	const key = PATH_KEYS[tool];
	if (!key) return undefined;
	const path = input[key];
	return ["--tool", tool, "--agent", "claude", "--", ...(typeof path === "string" && path.trim() ? [path] : [])];
}

export function toRecord(value: unknown): Readonly<Record<string, unknown>> {
	return value && typeof value === "object" ? Object.fromEntries(Object.entries(value)) : {};
}

export function applyTask(
	tasks: readonly Task[],
	tool: string,
	input: Readonly<Record<string, unknown>>,
	result: unknown,
): readonly Task[] {
	const output = toRecord(result);
	if (tool === "TaskCreate") {
		const task = toRecord(output.task);
		return typeof task.id === "string"
			? [...tasks, { id: task.id, content: String(task.subject ?? input.subject ?? ""), status: "pending" }]
			: tasks;
	}
	if (tool !== "TaskUpdate" || output.success !== true) return tasks;
	const id = String(input.taskId ?? "");
	if (input.status === "deleted") return tasks.filter(task => task.id !== id);
	return tasks.map(task =>
		task.id === id
			? {
					...task,
					...(typeof input.subject === "string" ? { content: input.subject } : {}),
					...(typeof input.status === "string" ? { status: input.status } : {}),
				}
			: task,
	);
}

export function buildTodo(tasks: readonly Task[]): unknown {
	return { phases: [{ name: "Tasks", tasks: tasks.map(({ content, status }) => ({ content, status })) }] };
}

export function quote(text: string): string {
	return `'${text.replaceAll("'", `'\\''`)}'`;
}

/** The command that runs a background Bash call in a service pane; undefined when it already does. */
export function buildServiceCommand(bin: string, command: string, description?: string): string | undefined {
	if ([quote(bin), bin, "rexomp"].some(program => command.includes(`${program} term `))) return undefined;
	const label = description?.trim() || command.trim().split(/\s+/).slice(0, 4).join(" ");
	return label ? `${quote(bin)} term --label ${quote(label)} -- ${quote(command)}` : undefined;
}

export function buildSubagentTranscript(transcript: string, agentId: string): string {
	return `${transcript.replace(/\.jsonl$/, "")}/subagents/agent-${agentId}.jsonl`;
}

/** Only `rx-` names, since every rexomp command has it; Claude Code takes at most 64 characters. */
export function parsePluginCommands(text: string): PluginCommand[] {
	const list: unknown = JSON.parse(text);
	if (!Array.isArray(list)) return [];
	return list.filter(
		(command): command is PluginCommand =>
			typeof command?.name === "string" &&
			/^rx-[a-z0-9-]{1,61}$/.test(command.name) &&
			typeof command.template === "string",
	);
}

export function buildPluginPrompt(template: string, args: string): string {
	const extra = args.trim();
	return extra ? `${template}\n\n${extra}` : template;
}

/** The entries of `git status --porcelain=v1 -z`. */
export function parseRepoStatus(porcelain: string): { code: string; file: string }[] {
	const parts = porcelain.split("\0");
	const entries: { code: string; file: string }[] = [];
	for (let i = 0; i < parts.length; i++) {
		const part = parts[i] ?? "";
		if (part.length < 4) continue;
		entries.push({ code: part.slice(0, 2), file: part.slice(3) });
		// A rename or copy is followed by its source path.
		if (/^[RC]/.test(part)) i++;
	}
	return entries;
}

export function listChangedFiles(base: RepoState, now: RepoState): string[] {
	return [...new Set([...base.keys(), ...now.keys()])].filter(file => base.get(file) !== now.get(file)).sort();
}

export function formatDiffWarning(role: string, files: readonly string[], base: RepoState): string {
	return [
		`rexomp: this ${role} session changed files of the main checkout, which it must not do:`,
		...files.map(file => `- ${file}${base.has(file) ? " (already modified before this session started)" : ""}`),
		"Undo only your own changes to these files now. For a file already modified before this session, undo only your edit and keep the rest. Never touch other files, and never use git checkout, reset, stash or clean here.",
	].join("\n");
}
