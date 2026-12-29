import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** The extension reads its environment when it loads: each launch is a process of its own. */
async function launch(env: Record<string, string>) {
	const state = mkdtempSync(join(tmpdir(), "rexomp-launch-"));
	for (const box of ["inbox", "inbox/agents/b1", "inbox/subs/s1"]) {
		const dir = join(state, box, "new");
		mkdirSync(dir, { recursive: true });
		const id = box.replaceAll("/", "-");
		writeFileSync(join(dir, `${id}.json`), JSON.stringify({ id, kind: "item", from: "x", text: "t" }));
	}
	const script = `
		const handlers = {};
		const pings = [];
		const { default: rexomp } = await import(${JSON.stringify(join(import.meta.dir, "rexomp.ts"))});
		rexomp({
			on: (event, handler) => (handlers[event] ??= []).push(handler),
			sendUserMessage: text => pings.push(text.split(" ")[1]),
			sendMessage: () => {},
		});
		const ctx = { agent: { kind: "main" }, isIdle: () => true, sessionManager: { getSessionId: () => "S", getSessionFile: () => "/none.jsonl" } };
		const call = (toolName, input) => handlers.tool_call[0]({ toolName, input }, ctx) ?? null;
		const task = call("task", {});
		const service = call("bash", { name: "dev", command: "npm run dev" });
		for (const handler of handlers.session_start) handler({}, ctx);
		console.log(JSON.stringify({ task, service: service !== null, pings }));
		process.exit(0);
	`;
	const child = Bun.spawn([process.execPath, "-e", script], {
		env: { PATH: "/usr/bin:/bin", REXOMP_BIN: "/usr/bin/true", REXOMP_STATE: state, REX_BLOCK: "b1", REXOMP_INBOX_ON_OPEN: "deliver", ...env },
		stdout: "pipe",
	});
	const out = JSON.parse(await new Response(child.stdout).text());
	return { ...out, boxes: readdirSync(join(state, "inbox")).sort() };
}

test("without subagents, omp's own ones stay on and the block's inbox is nobody's", async () => {
	expect(await launch({ REXOMP_ROLE: "master" })).toMatchObject({ task: null, service: true, pings: ["inbox"] });
	expect(await launch({ REXOMP_ROLE: "ask" })).toMatchObject({ task: null, service: true, pings: [] });
});

test("an agent told of subagents gets their answers, and its own ones are refused when they replace them", async () => {
	const told = { REXOMP_SUBAGENTS: "1", REXOMP_NATIVE_REFUSAL: "use coder" };
	expect(await launch({ REXOMP_ROLE: "master", ...told })).toMatchObject({
		task: { block: true, reason: "use coder" },
		pings: ["inbox", "inbox-agents-b1"],
	});
	expect((await launch({ REXOMP_ROLE: "ask", REXOMP_SUBAGENTS: "1" })).pings).toEqual(["inbox-agents-b1"]);
});

test("a subagent starts none, opens no service pane and reads its own inbox only", async () => {
	expect(await launch({ REXOMP_ROLE: "sub", REXOMP_SUB: "s1", REXOMP_NATIVE_REFUSAL: "no nesting" })).toMatchObject({
		task: { block: true, reason: "no nesting" },
		service: false,
		pings: ["inbox-subs-s1"],
	});
});
