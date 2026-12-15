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

function toRecord(value: unknown): Readonly<Record<string, unknown>> {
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
