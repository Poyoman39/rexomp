import type { AgentInfo, On } from "claude-code";
import { mock } from "claude-code/testing";

export const ROOT = "/repo";
export const TRANSCRIPT = "/sessions/main.jsonl";
export const ENV = { REXOMP_STATE: "/state", REX_BLOCK: "block", REXOMP_BIN: "/bin/rexomp", REXOMP_ROOT_PATH: ROOT };

/** `deny` makes the run reject, as a binary that cannot start does. */
interface Answer {
	exitCode?: number;
	stdout?: string;
	deny?: string;
}

interface World {
	role?: string;
	env?: Record<string, string>;
	agents?: readonly Pick<AgentInfo, "id" | "description" | "type">[];
	/** Answers a run of the rexomp binary; undefined is an empty success. */
	run?: (args: readonly string[]) => Answer | Promise<Answer> | undefined;
	/** The files of a directory. */
	list?: (path: string) => readonly string[];
	/** Whether Claude Code takes a submitted prompt. */
	accepts?: () => boolean;
}

/** Stubs everything beneath the mod and records what reaches it. */
export function stubWorld(on: On, world: World = {}) {
	const runs: string[][] = [];
	const calls: Record<string, unknown>[] = [];
	const prompts: string[] = [];
	const commands: string[] = [];
	const notes: string[] = [];
	const session = { transcript: TRANSCRIPT };
	const files = new Map<string, { status: string; mtimeMs: number }>();
	const clock = mock.clock(on);
	mock.env(on, world.env ?? { ...ENV, REXOMP_ROLE: world.role ?? "rexomp_tab" });

	on("process.hookEnv", () => ({ value: {} }));
	on("process.open", () => ({ deny: "no core" }));
	on("process.run", async ($, e) => {
		const args = e.argv.slice(1);
		if (e.argv[0] === "git") {
			const stdout = [...files].map(([file, { status }]) => `${status} ${file}\0`).join("");
			return { value: { exitCode: 0, stdout, stderr: "", isStdoutTruncated: false, isStderrTruncated: false } };
		}
		runs.push(args);
		const answer = await world.run?.(args);
		if (answer?.deny) return { deny: answer.deny };
		return {
			value: { exitCode: 0, stdout: "", stderr: "", isStdoutTruncated: false, isStderrTruncated: false, ...answer },
		};
	});
	on("fs.read", ($, e) =>
		e.path.includes("/rx-commands/") ? { value: "---\ndescription: d\n---\nBuilt-in $ARGUMENTS" } : { deny: "ENOENT" },
	);
	on("fs.stat", ($, e) => {
		const file = files.get(e.path.slice(ROOT.length + 1));
		return file ? { value: { kind: "file", size: 1, mtimeMs: file.mtimeMs, isLink: false } } : { deny: "ENOENT" };
	});
	on("session.info", () => ({ value: { transcriptPath: session.transcript } as never }));
	on("fs.exists", () => ({ value: false }));
	on("fs.list", ($, e) => ({ value: (world.list?.(e.path) ?? []).map(name => ({ name })) as never }));
	on("session.append", ($, e, next) => {
		notes.push(JSON.stringify(e.message));
		return next(e);
	});
	on("ui.log", () => ({ value: undefined }));
	on("agent.list", () => ({ value: (world.agents ?? []) as never }));
	on("command.register", ($, e) => {
		commands.push(e.name);
		return { value: { command: e.name } };
	});
	on("command.run", () => ({ text: "not ours" }));
	on("prompt.submit", ($, e) => {
		if (world.accepts?.() === false) return { drop: "stopped" };
		prompts.push(e.text);
		return { text: e.text };
	});
	on("session.start", () => ({ cwd: ROOT }));
	on("session.end", ($, e) => ({ sessionId: e.sessionId }));
	on("turn.start", ($, e) => ({ turnId: e.turnId }));
	on("turn.complete", () => ({ text: "" }));
	on("tool.call", ($, e) => {
		calls.push({ ...e });
		return { result: "ok" } as never;
	});

	return {
		clock,
		runs,
		calls,
		prompts,
		notes,
		session,
		commands,
		files,
		panes: () => runs.filter(([command]) => command === "pane"),
	};
}

export const typed = (name: string, args = "") =>
	({ command: name, args, origin: { kind: "composer" }, presentation: { isFullscreen: false, columns: 80 } }) as const;

export const SESSION = { surface: "terminal", isInteractive: true, cwd: ROOT } as const;

export function endTurn(turnId: string, agentId?: string) {
	return { turnId, reason: "answer", answer: "", durationMs: 0, isAborted: false, ...(agentId ? { agentId } : {}) } as const;
}
