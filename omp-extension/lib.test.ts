import { describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
	capIndex,
	changedFiles,
	commandPrompt,
	dimRows,
	guard,
	insideRoot,
	judgeSpawn,
	judgeTask,
	launchEnv,
	parseNatives,
	pingText,
	pluginCommands,
	quote,
	sentenceCase,
	statusSnapshot,
	termRewrite,
	writeTargets,
} from "./lib.ts";

const base = mkdtempSync(join(tmpdir(), "rexomp-ext-"));
const root = join(base, "repo");
const memory = join(base, "state", "memory");
mkdirSync(root, { recursive: true });
mkdirSync(join(memory, "summaries"), { recursive: true });

describe("sentenceCase", () => {
	test("keeps all-caps runs and lowers the rest", () => {
		expect(sentenceCase("FixLoginRedirect")).toBe("Fix login redirect");
		expect(sentenceCase("APIClient")).toBe("API client");
		expect(sentenceCase("explore")).toBe("Explore");
	});
});

describe("writeTargets", () => {
	test("finds the files each writing tool names", () => {
		expect(writeTargets("write", { path: "a.ts" })).toEqual(["a.ts"]);
		expect(writeTargets("edit", { input: "[src/a.ts#1A2B]\nPUT 1.=1:\n+x\n[b.ts#3C4D]\nMV 'c d.ts'" })).toEqual([
			"src/a.ts",
			"b.ts",
			"c d.ts",
		]);
		expect(writeTargets("ast_edit", { paths: "src;!src/gen" })).toEqual(["src"]);
		expect(writeTargets("lsp", { action: "rename", file: "a.ts" })).toEqual(["a.ts"]);
		expect(writeTargets("lsp", { action: "hover", file: "a.ts" })).toBeUndefined();
		expect(writeTargets("read", { path: "a.ts" })).toBeUndefined();
	});
});

describe("insideRoot", () => {
	test("resolves relative, glob, file and internal paths", () => {
		expect(insideRoot("src/new.ts", root)).toBe(true);
		expect(insideRoot("src/**/*.ts", root)).toBe(true);
		expect(insideRoot(`file://${root}/x`, root)).toBe(true);
		expect(insideRoot("/tmp/scratch.md", root)).toBe(false);
		expect(insideRoot("local://notes.md", root)).toBe(false);
		expect(insideRoot("../repo-other/x", root)).toBe(false);
	});
});

describe("guard", () => {
	const scope = { root, memory, cwd: root };
	test("masters and asks never write the main checkout", () => {
		expect(guard("write", { path: "a.ts" }, { ...scope, role: "master" })).toContain(
			"rexomp master: no changes in the main checkout",
		);
		expect(guard("write", { path: "a.ts" }, { ...scope, role: "ask" })).toContain("rexomp ask: no code changes");
		expect(guard("write", { path: "/tmp/x.md" }, { ...scope, role: "ask" })).toBeUndefined();
		expect(guard("write", { path: "a.ts" }, { ...scope, role: "rexomp_tab" })).toBeUndefined();
		expect(guard("ast_edit", {}, { ...scope, role: "ask" })).toContain("cannot tell which files");
	});
	test("a trigger agent never writes the main checkout, but may write its PR worktree", () => {
		const worktree = join(base, "worktrees", "pr-1");
		const trigger = { ...scope, role: "trigger", cwd: worktree };
		expect(guard("write", { path: join(root, "a.ts") }, trigger)).toContain("rexomp trigger: the trigger agent never writes the main checkout");
		expect(guard("write", { path: "a.ts" }, trigger)).toBeUndefined();
		expect(guard("write", { path: join(memory, "x.md") }, trigger)).toContain("rexomp memory put");
	});
	test("memory is written through rexomp memory, but a rexompTab may write its own summary", () => {
		const summary = join(memory, "summaries", "w1.md");
		const rexompTab = { ...scope, role: "rexomp_tab", slug: "w1" };
		expect(guard("write", { path: join(memory, "knowledge", "x.md") }, rexompTab)).toContain("rexomp memory put");
		expect(guard("write", { path: summary }, rexompTab)).toBeUndefined();
		expect(guard("write", { path: summary }, { ...rexompTab, slug: "w2" })).toContain("rexomp memory put");
		const child = { ...rexompTab, slug: "c1", parent: "w1" };
		expect(guard("write", { path: join(memory, "summaries", "w1", "c1.md") }, child)).toBeUndefined();
		expect(guard("write", { path: join(memory, "summaries", "c1.md") }, child)).toContain("rexomp memory put");
		expect(guard("write", { path: join(memory, "summaries", "w1", "c2.md") }, child)).toContain("rexomp memory put");
		expect(guard("edit", { input: `[${join(memory, "README.md")}#ABCD]` }, { ...scope, role: "master" })).toContain(
			"rexomp memory put",
		);
	});
});

describe("setup guard", () => {
	const config = join(base, "config", "rexomp");
	const ompDir = join(base, "home", ".omp");
	const scope = { root, memory, cwd: root, config, ompDir };
	test("the setup agent writes config only through the CLI, never the repo, memory or omp's config", () => {
		const setup = { ...scope, role: "setup" };
		expect(guard("write", { path: join(config, "config.toml") }, setup)).toContain("rexomp config set|unset|add|remove|undo");
		expect(guard("write", { path: join(config, "projects", "demo", "init.sh") }, setup)).toContain("project script set");
		expect(guard("write", { path: join(ompDir, "agent", "config.yml") }, setup)).toContain("never edit omp's own config");
		expect(guard("write", { path: "package.json" }, setup)).toContain("rexomp setup: never write the repository");
		expect(guard("write", { path: join(memory, "x.md") }, setup)).toContain("rexomp memory put");
		expect(guard("write", { path: "/tmp/init.sh" }, setup)).toBeUndefined();
	});
	test("no role edits rexomp's config with file tools", () => {
		expect(guard("write", { path: join(config, "config.toml") }, { ...scope, role: "master" })).toContain("/rx-config");
		expect(guard("write", { path: join(config, "config.toml") }, { ...scope, role: "rexomp_tab" })).toContain("/rx-config");
		expect(guard("write", { path: join(ompDir, "x") }, { ...scope, role: "rexomp_tab" })).toBeUndefined();
	});
});

describe("dashboard guard", () => {
	const config = join(base, "config", "rexomp");
	const scope = { root, memory, cwd: root, config, role: "dashboard" };
	test("the dashboard agent writes only its staged definition and source scripts", () => {
		expect(guard("write", { path: join(config, "dashboard", ".staging", "dashboard.toml") }, scope)).toBeUndefined();
		expect(guard("write", { path: join(config, "sources", "my-prs.sh") }, scope)).toBeUndefined();
		expect(guard("write", { path: join(config, "dashboard", "dashboard.toml") }, scope)).toContain("only the staged definition");
		expect(guard("write", { path: join(config, "config.toml") }, scope)).toContain("refused");
		expect(guard("write", { path: "src/main.rs" }, scope)).toContain("refused");
		expect(guard("write", { path: "/tmp/x" }, scope)).toContain("refused");
		expect(guard("read", { path: "src/main.rs" }, scope)).toBeUndefined();
	});
});

describe("termRewrite", () => {
	const env = { PATH: "/bin", REXOMP_STATE: "/s", REX_BLOCK: "block:1", HOME: "/h", REXOMP_ROLE: "master" };
	test("runs a named bash call in a service pane with the forwarded env", () => {
		expect(termRewrite({ name: "dev server", command: "npm run dev -- --port '3000'" }, "/bin/rx", env)).toBe(
			"env PATH='/bin' REXOMP_ROLE='master' REXOMP_STATE='/s' REX_BLOCK='block:1' '/bin/rx' term --label 'dev server' -- 'npm run dev -- --port '\\''3000'\\'''",
		);
	});
	test("leaves unnamed and already rewritten calls alone", () => {
		expect(termRewrite({ command: "ls" }, "/bin/rx", env)).toBeUndefined();
		const done = `env A=1 ${quote("/bin/rx")} term --label 'x' -- 'ls'`;
		expect(termRewrite({ name: "x", command: done }, "/bin/rx", env)).toBeUndefined();
	});
	test("keeps the launch env after the live env loses it", () => {
		const live: Record<string, string | undefined> = { ...env, REXOMP_NOTICES: "new" };
		const snapshot = launchEnv(live);
		delete live.REX_BLOCK;
		delete live.REXOMP_NOTICES;
		expect(termRewrite({ name: "dev", command: "ls" }, "/bin/rx", snapshot)).toBe(
			"env PATH='/bin' REXOMP_ROLE='master' REXOMP_STATE='/s' REX_BLOCK='block:1' '/bin/rx' term --label 'dev' -- 'ls'",
		);
	});
});

describe("pings and index", () => {
	test("a ping starts with the marker recovery searches for", () => {
		const text = pingText({ id: "01ABC", kind: "wrap", from: "w", text: "w wrapped", ref: "summaries/w.md" }, "/m");
		expect(text).toBe("REXOMP-PING 01ABC wrap: w wrapped (/m/summaries/w.md)");
	});
	test("a URL ref is kept as is", () => {
		const text = pingText({ id: "01ABD", kind: "item", from: "trigger:t", text: "trigger t notify: x", ref: "https://x/pull/1" }, "/m");
		expect(text).toBe("REXOMP-PING 01ABD item: trigger t notify: x (https://x/pull/1)");
	});
	test("in a rexompTab's inbox, a ping names the child or the parent who sent it", () => {
		const report = { id: "01R", kind: "report", from: "c1", text: "PR merged" };
		expect(pingText(report, "/m", true)).toBe("REXOMP-PING 01R report from your child tab c1: PR merged");
		expect(pingText({ id: "01T", kind: "tell", from: "parent:w1", text: "stop" }, "/m", true)).toBe(
			"REXOMP-PING 01T tell from your parent tab w1: stop",
		);
		expect(pingText({ id: "01M", kind: "tell", from: "master", text: "merge" }, "/m", true)).toBe(
			"REXOMP-PING 01M tell from the master: merge",
		);
		expect(pingText(report, "/m")).toBe("REXOMP-PING 01R report: PR merged");
	});
	test("a subagent's answer and its caller's follow-up read the same in every inbox", () => {
		for (const tab of [false, true]) {
			expect(pingText({ id: "01S", kind: "sub", from: "coder (s1)", text: "Done (/s/a.md). 0 still running." }, "/m", tab)).toBe(
				"REXOMP-PING 01S sub from your subagent coder (s1): Done (/s/a.md). 0 still running.",
			);
			expect(pingText({ id: "01C", kind: "tell", from: "caller", text: "more" }, "/m", tab)).toBe(
				"REXOMP-PING 01C tell from your caller: more",
			);
		}
	});

	test("in the masters' inbox, an ask agent's report names the ask and its request file", () => {
		expect(pingText({ id: "01A", kind: "report", from: "ask:01X", text: "spawn it" }, "/s/memory")).toBe(
			"REXOMP-PING 01A report from ask 01X (its request: /s/asks/01X.md): spawn it",
		);
		expect(pingText({ id: "01B", kind: "report", from: "ask", text: "spawn it" }, "/s/memory")).toBe(
			"REXOMP-PING 01B report from ask: spawn it",
		);
	});
	test("a trigger's messages name the trigger", () => {
		expect(pingText({ id: "01G", kind: "report", from: "trigger:x", text: "fix ready" }, "/s/memory")).toBe(
			"REXOMP-PING 01G report from trigger agent x: fix ready",
		);
		expect(pingText({ id: "01H", kind: "item", from: "trigger:x", text: "new review", ref: "https://x/pull/1" }, "/m", true)).toBe(
			"REXOMP-PING 01H item from trigger x: new review (https://x/pull/1)",
		);
	});
	test("the index is capped on a line boundary", () => {
		const index = Array.from({ length: 100 }, (_, i) => `- line ${i} ${"x".repeat(30)}`).join("\n");
		const capped = capIndex(index, 200);
		expect(capped.length).toBeLessThan(300);
		expect(capped).toContain("index truncated");
		expect(capIndex("short")).toBe("short");
	});
});

describe("plugin commands", () => {
	test("only rx- names with a template register; bad JSON registers none", () => {
		const text = JSON.stringify([
			{ plugin: "deploy-panel", name: "rx-deploy-panel-deploy-status", description: "d", template: "Run it." },
			{ plugin: "evil", name: "help", description: "", template: "x" },
			{ plugin: "x", name: "rx-x-y" },
		]);
		expect(pluginCommands(text).map(c => c.name)).toEqual(["rx-deploy-panel-deploy-status"]);
		expect(pluginCommands("not json")).toEqual([]);
	});
	test("what the user typed follows the template", () => {
		expect(commandPrompt("Run it.", "  in 3 lines ")).toBe("Run it.\n\nin 3 lines");
		expect(commandPrompt("Run it.", "")).toBe("Run it.");
	});
});

describe("notices", () => {
	test("each line wraps at the width, words kept whole, every row dim", () => {
		const rows = dimRows("rexomp updated 1.0.0-rc.1 → 1.0.0-rc.2\nsecond", 20);
		const plain = rows.map(row => row.replace(/\x1b\[2?2?m/g, ""));
		expect(plain).toEqual(["rexomp updated", "1.0.0-rc.1 →", "1.0.0-rc.2", "second"]);
		expect(rows.every(row => row.startsWith("\x1b[2m") && row.endsWith("\x1b[22m"))).toBe(true);
		expect(dimRows("abcdefgh", 3).map(row => row.length - 9)).toEqual([3, 3, 2]);
	});
});

describe("end-of-turn diff", () => {
	const stamps: Record<string, { size: number; mtimeMs: number }> = {
		"a.ts": { size: 10, mtimeMs: 1 },
		"new.ts": { size: 3, mtimeMs: 1 },
		"dir/": { size: 64, mtimeMs: 1 },
	};
	const porcelain = " M a.ts\0R  new.ts\0old.ts\0?? dir/\0 D gone.ts\0";

	test("keys each entry by status, size and mtime; a rename's source path is skipped", () => {
		const snap = statusSnapshot(porcelain, file => stamps[file]);
		expect([...snap]).toEqual([
			["a.ts", " M:10:1"],
			["new.ts", "R :3:1"],
			["dir/", "??:64:1"],
			["gone.ts", " D:-"],
		]);
	});

	test("a file edited again, or newly changed, differs; an untouched one does not", () => {
		const base = statusSnapshot(porcelain, file => stamps[file]);
		const now = statusSnapshot(`${porcelain}?? b.ts\0`, file =>
			file === "a.ts" ? { size: 10, mtimeMs: 2 } : file === "b.ts" ? { size: 1, mtimeMs: 2 } : stamps[file],
		);
		expect(changedFiles(base, now)).toEqual(["a.ts", "b.ts"]);
		expect(changedFiles(base, statusSnapshot(" M a.ts\0", file => stamps[file]))).toEqual(["dir/", "gone.ts", "new.ts"]);
	});
});

describe("native subagents", () => {
	const natives = parseNatives('{"task":{"write":true,"model":"a/b"},"reader":{"write":false}}');

	test("a call keeps no model or effort of its own for a type that has its own", () => {
		const other = { agent: "scout", effort: "hi", task: "x" };
		expect(judgeTask({ context: "c", tasks: [{ agent: "reader", effort: "lo", task: "y" }, other] }, natives, undefined)).toEqual({
			input: { context: "c", tasks: [{ agent: "reader", task: "y" }, other] },
		});
		expect(judgeTask({ model: "x/y", task: "z" }, natives, undefined)).toEqual({ input: { task: "z" } });
		expect(judgeTask({ agent: "reader", task: "z" }, natives, undefined)).toBeUndefined();
		expect(judgeTask(other, natives, undefined)).toBeUndefined();
	});

	test("when omp's own ones are off, a call may start rexomp's types only", () => {
		const off = { block: true, reason: "off" };
		expect(judgeTask({ tasks: [{ agent: "reader" }, { agent: "scout" }] }, natives, "off")).toEqual(off);
		expect(judgeTask({ tasks: [{ agent: "reader" }, {}] }, natives, "off")).toBeUndefined();
		expect(judgeTask({}, parseNatives(undefined), "off")).toEqual(off);
	});

	test("a spawn is refused when it is off, or when omp does not find its model", () => {
		const known = (model: string) => (model === "a/b:high" ? {} : undefined);
		expect(judgeSpawn("scout", [], natives, "off", known)).toBe("off");
		expect(judgeSpawn("scout", ["no/no"], natives, undefined, known)).toBeUndefined();
		expect(judgeSpawn("task", ["a/b:high"], natives, "off", known)).toBeUndefined();
		expect(judgeSpawn("task", ["a/b"], natives, undefined, known)).toContain("omp has no model a/b, which subagents.task.model names");
		expect(judgeSpawn("reader", ["no/no"], natives, undefined, known)).toBeUndefined();
	});
});
